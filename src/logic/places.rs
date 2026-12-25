//! Limits how much runs at once, in total and for one address.

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Arc, Mutex, PoisonError};

use super::net::limit_group;

/// The places taken, per address.
#[derive(Default)]
pub struct Places {
    by_address: Mutex<HashMap<IpAddr, usize>>,
}

/// One counted place; dropping it gives it back.
pub struct Place {
    places: Arc<Places>,
    address: IpAddr,
}

impl Places {
    /// How many are taken.
    pub fn held(&self) -> usize {
        let by_address = self
            .by_address
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        by_address.values().sum()
    }

    pub fn take(
        places: &Arc<Places>,
        address: IpAddr,
        all: usize,
        per_address: usize,
    ) -> Option<Place> {
        let mut by_address = places
            .by_address
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let address = limit_group(address);
        let total: usize = by_address.values().sum();
        let own = by_address.get(&address).copied().unwrap_or(0);
        if total >= all || own >= per_address {
            return None;
        }
        by_address.insert(address, own + 1);
        Some(Place {
            places: Arc::clone(places),
            address,
        })
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let mut by_address = self
            .places
            .by_address
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(count) = by_address.get_mut(&self.address) {
            *count -= 1;
            if *count == 0 {
                by_address.remove(&self.address);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn places_are_limited_and_given_back() {
        let places = Arc::new(Places::default());
        let a: IpAddr = [1, 1, 1, 1].into();
        let b: IpAddr = [2, 2, 2, 2].into();
        let first = Places::take(&places, a, 3, 2).unwrap();
        let _second = Places::take(&places, a, 3, 2).unwrap();
        assert!(Places::take(&places, a, 3, 2).is_none());
        let _third = Places::take(&places, b, 3, 2).unwrap();
        assert!(Places::take(&places, b, 3, 2).is_none());
        assert_eq!(places.held(), 3);
        drop(first);
        assert_eq!(places.held(), 2);
        assert!(Places::take(&places, a, 3, 2).is_some());
    }
}
