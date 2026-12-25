//! One address of a plugin's own while it is open, with its own limits.

use std::net::{IpAddr, Ipv4Addr};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError, RwLock};
use std::time::Instant;

use tokio::sync::Semaphore;

use crate::logic::apps::Wanted;
use crate::logic::net::is_local;
use crate::logic::places::{Place, Places};
use crate::logic::rate::{APP_BURST_SECONDS, Rates};

/// Files read at once for one address.
const READS: usize = 32;

struct Buckets {
    all: Rates,
    each: Rates,
}

fn buckets(wanted: &Wanted) -> Buckets {
    let limits = &wanted.limits;
    Buckets {
        all: Rates::with_burst(limits.requests_per_second, APP_BURST_SECONDS),
        each: Rates::with_burst(limits.requests_per_second_per_address, APP_BURST_SECONDS),
    }
}

pub struct Site {
    pub plugin: String,
    rules: RwLock<Arc<Wanted>>,
    /// Goes up when what a visitor may do changes: what was open before has to end.
    revision: AtomicU64,
    rates: Mutex<Buckets>,
    pub connections: Arc<Places>,
    uploads: Arc<Places>,
    pub reads: Arc<Semaphore>,
}

impl Site {
    pub fn new(plugin: &str, wanted: Wanted) -> Site {
        Site {
            plugin: plugin.to_owned(),
            rates: Mutex::new(buckets(&wanted)),
            rules: RwLock::new(Arc::new(wanted)),
            revision: AtomicU64::new(0),
            connections: Arc::default(),
            uploads: Arc::default(),
            reads: Arc::new(Semaphore::new(READS)),
        }
    }

    pub fn rules(&self) -> Arc<Wanted> {
        Arc::clone(&self.rules.read().unwrap_or_else(PoisonError::into_inner))
    }

    /// Takes over new rules for the same address. `true`: live connections opened under the old
    /// ones have to end, as they may no longer be allowed.
    pub fn update(&self, wanted: Wanted) -> bool {
        let old = self.rules();
        if *old == wanted {
            return false;
        }
        if old.limits != wanted.limits {
            *self.rates.lock().unwrap_or_else(PoisonError::into_inner) = buckets(&wanted);
        }
        let ends = (old.interactive && !wanted.interactive) || old.only != wanted.only;
        *self.rules.write().unwrap_or_else(PoisonError::into_inner) = Arc::new(wanted);
        // After the rules: who reads the new number reads the new rules too.
        if ends {
            self.revision.fetch_add(1, Ordering::SeqCst);
        }
        ends
    }

    /// To be read before the rules a request is let in by.
    pub fn revision(&self) -> u64 {
        self.revision.load(Ordering::SeqCst)
    }

    /// How many an address may hold of one kind; `trusted`: a proxy that stands for many.
    fn per_address(&self, address: IpAddr, trusted: bool) -> usize {
        let limits = self.rules().limits;
        let free = trusted
            || limits.connections_per_address == 0
            || (!limits.limit_local && is_local(address));
        if free {
            usize::MAX
        } else {
            limits.connections_per_address as usize
        }
    }

    pub fn connection_place(&self, address: IpAddr, trusted: bool) -> Option<Place> {
        let all = self.rules().limits.connections as usize;
        let each = self.per_address(address, trusted);
        Places::take(&self.connections, address, all, each)
    }

    pub fn upload_place(&self, client: IpAddr) -> Option<Place> {
        let all = self.rules().limits.connections as usize;
        let each = self.per_address(client, false);
        Places::take(&self.uploads, client, all, each)
    }

    /// Whether one more request of this client is answered.
    pub fn allow(&self, client: IpAddr) -> bool {
        let limits = self.rules().limits;
        let now = Instant::now();
        let mut rates = self.rates.lock().unwrap_or_else(PoisonError::into_inner);
        // One who asks too much is refused first and takes nothing from the others.
        if (limits.limit_local || !is_local(client)) && !rates.each.allow(client, now) {
            return false;
        }
        rates.all.allow(Ipv4Addr::UNSPECIFIED.into(), now)
    }
}

#[cfg(test)]
mod tests {
    use soul2web_api::protocol::{Address, AddressLimits};

    use super::*;
    use crate::logic::apps::wanted;

    fn site(limits: AddressLimits) -> Site {
        let address = Address::new("0.0.0.0", 80).limits(limits);
        Site::new("a", wanted(&address, None).unwrap().unwrap())
    }

    #[test]
    fn local_networks_are_not_limited_per_address() {
        let limits = AddressLimits {
            connections: 4,
            connections_per_address: 1,
            requests_per_second: 0,
            requests_per_second_per_address: 1,
            ..AddressLimits::default()
        };
        let site = site(limits);
        let local: IpAddr = [127, 0, 0, 1].into();
        let far: IpAddr = [203, 0, 113, 5].into();
        let _held: Vec<_> = (0..2)
            .map(|_| site.connection_place(local, false))
            .collect();
        let first = site.connection_place(far, false);
        assert!(first.is_some() && site.connection_place(far, false).is_none());
        let _fourth = site.connection_place(local, false);
        // All are taken: nobody gets in.
        assert!(site.connection_place(local, false).is_none());
        assert_eq!((0..20).filter(|_| site.allow(far)).count(), 5);
        assert_eq!((0..20).filter(|_| site.allow(local)).count(), 20);
    }

    #[test]
    fn stricter_rules_end_what_is_open() {
        let rules = |address: &Address| wanted(address, None).unwrap().unwrap();
        let open = Address::new("0.0.0.0", 80).interactive().only("/a/");
        let site = Site::new("a", rules(&open));
        assert!(!site.update(rules(&open.clone().busy_page("wait"))));
        assert_eq!(site.revision(), 0);
        let mut reads = open.clone();
        reads.interactive = false;
        assert!(site.update(rules(&reads)));
        assert!(!site.update(rules(&open)));
        assert!(site.update(rules(&open.clone().only("/b/"))));
        assert_eq!(site.revision(), 2);
    }

    #[test]
    fn the_total_counts_for_everybody() {
        let site = site(AddressLimits {
            requests_per_second: 1,
            ..AddressLimits::default()
        });
        let local: IpAddr = [127, 0, 0, 1].into();
        assert_eq!((0..20).filter(|_| site.allow(local)).count(), 5);
    }
}
