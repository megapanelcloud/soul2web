//! How many requests one address may make: a token bucket each.

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use super::net::limit_group;

/// A bucket holds the requests of this many seconds: a page asks for several files at once.
const BURST_SECONDS: f64 = 4.0;
/// That of an address of its own, whose pages load many files at once.
pub const APP_BURST_SECONDS: f64 = 5.0;
/// Above this many addresses, those whose bucket is full again are forgotten.
const REMEMBERED: usize = 4096;

pub struct Rates {
    per_second: f64,
    burst: f64,
    buckets: HashMap<IpAddr, (f64, Instant)>,
}

impl Rates {
    /// `per_second` 0: no limit.
    pub fn new(per_second: u32) -> Rates {
        Rates::with_burst(per_second, BURST_SECONDS)
    }

    /// Lets the requests of `seconds` pass at once.
    pub fn with_burst(per_second: u32, seconds: f64) -> Rates {
        Rates {
            per_second: f64::from(per_second),
            burst: seconds,
            buckets: HashMap::new(),
        }
    }

    pub fn allow(&mut self, client: IpAddr, now: Instant) -> bool {
        let (rate, full) = (self.per_second, self.per_second * self.burst);
        if rate <= 0.0 {
            return true;
        }
        if self.buckets.len() >= REMEMBERED {
            self.buckets.retain(|_, (left, at)| {
                *left + now.saturating_duration_since(*at).as_secs_f64() * rate < full
            });
        }
        let bucket = self.buckets.entry(limit_group(client));
        let (left, at) = bucket.or_insert((full, now));
        *left = (*left + now.saturating_duration_since(*at).as_secs_f64() * rate).min(full);
        *at = now;
        let fits = *left >= 1.0;
        if fits {
            *left -= 1.0;
        }
        fits
    }
}

/// Something that is logged at most once in ten seconds, however often it happens.
#[derive(Default)]
pub struct Quiet(Mutex<Option<Instant>>);

impl Quiet {
    const FOR: Duration = Duration::from_secs(10);

    pub const fn new() -> Quiet {
        Quiet(Mutex::new(None))
    }

    /// Whether it is said now.
    pub fn due(&self, now: Instant) -> bool {
        let mut last = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let due = last.is_none_or(|at| now.saturating_duration_since(at) >= Quiet::FOR);
        if due {
            *last = Some(now);
        }
        due
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn something_is_said_at_most_every_ten_seconds() {
        let (quiet, now) = (Quiet::new(), Instant::now());
        assert!(quiet.due(now));
        assert!(!quiet.due(now + Duration::from_secs(9)));
        assert!(quiet.due(now + Duration::from_secs(10)));
        assert!(!quiet.due(now + Duration::from_secs(11)));
    }

    #[test]
    fn a_bucket_empties_and_fills_again() {
        let (mut rates, now) = (Rates::new(2), Instant::now());
        let a: IpAddr = [1, 1, 1, 1].into();
        assert_eq!((0..20).filter(|_| rates.allow(a, now)).count(), 8);
        assert!(rates.allow([2, 2, 2, 2].into(), now));
        let later = now + Duration::from_secs(1);
        assert_eq!((0..20).filter(|_| rates.allow(a, later)).count(), 2);
        assert!((0..100).all(|_| Rates::new(0).allow(a, now)));
        let mut wide = Rates::with_burst(2, APP_BURST_SECONDS);
        assert_eq!((0..20).filter(|_| wide.allow(a, now)).count(), 10);
    }
}
