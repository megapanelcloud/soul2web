//! How many calls run at once. A plugin's lane is as wide as it asks for, but the threads are
//! shared: each plugin has a few of its own, so that plugins that hang leave the others some.

use std::future::Future;
use std::sync::{Arc, Mutex, PoisonError};

use tokio::sync::{OwnedSemaphorePermit, Semaphore};

/// Threads each plugin can always count on.
pub const OWN: u32 = 2;
/// Threads that wide lanes share beyond their own.
pub const SHARED: usize = 128;
/// Calls of Soul2Web's own interface at once, beside the lane.
const URGENT: usize = 2;
/// Notices per plugin that may wait for room.
pub const NOTICES: usize = 256;

pub struct Lane {
    /// The calls at once, and its width.
    calls: Mutex<(u32, Arc<Semaphore>)>,
    own: Arc<Semaphore>,
    urgent: Arc<Semaphore>,
    notices: Arc<Semaphore>,
}

/// One running call; dropping it gives its place and its thread back.
pub struct Slot {
    _call: OwnedSemaphorePermit,
    _thread: Option<OwnedSemaphorePermit>,
}

impl Lane {
    /// A lane of one call, until the plugin said how wide it is.
    pub fn new() -> Lane {
        Lane {
            calls: Mutex::new((1, Arc::new(Semaphore::new(1)))),
            own: Arc::new(Semaphore::new(OWN as usize)),
            urgent: Arc::new(Semaphore::new(URGENT)),
            notices: Arc::new(Semaphore::new(NOTICES)),
        }
    }

    pub fn widen(&self, width: u32) {
        let mut calls = self.calls.lock().unwrap_or_else(PoisonError::into_inner);
        if calls.0 != width {
            *calls = (width, Arc::new(Semaphore::new(width as usize)));
        }
    }

    /// Waits for room for one more call.
    pub fn enter(&self, shared: &Arc<Semaphore>) -> impl Future<Output = Option<Slot>> + use<> {
        let calls = {
            let calls = self.calls.lock().unwrap_or_else(PoisonError::into_inner);
            Arc::clone(&calls.1)
        };
        let (own, shared) = (Arc::clone(&self.own), Arc::clone(shared));
        async move {
            let call = calls.acquire_owned().await.ok()?;
            let thread = tokio::select! {
                biased;
                own = own.acquire_owned() => own,
                shared = shared.acquire_owned() => shared,
            };
            Some(Slot {
                _call: call,
                _thread: Some(thread.ok()?),
            })
        }
    }

    /// Room for a call that does not queue behind the others.
    pub fn enter_urgent(&self) -> impl Future<Output = Option<Slot>> + use<> {
        let urgent = Arc::clone(&self.urgent);
        async move {
            Some(Slot {
                _call: urgent.acquire_owned().await.ok()?,
                _thread: None,
            })
        }
    }

    /// Like [`Lane::enter`] for a notice that must not get lost: the caller waits for it as long
    /// as it takes. `None` when too many wait already.
    pub fn enter_late(
        &self,
        shared: &Arc<Semaphore>,
    ) -> Option<impl Future<Output = Option<Slot>> + use<>> {
        let waiting = Arc::clone(&self.notices).try_acquire_owned().ok()?;
        let entering = self.enter(shared);
        Some(async move {
            let slot = entering.await;
            drop(waiting);
            slot
        })
    }
}

#[cfg(test)]
mod tests {
    use std::task::{Context, Poll, Waker};

    use super::*;

    fn enter(lane: &Lane, shared: &Arc<Semaphore>) -> Option<Slot> {
        let mut entering = std::pin::pin!(lane.enter(shared));
        match entering
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()))
        {
            Poll::Ready(slot) => slot,
            Poll::Pending => None,
        }
    }

    #[test]
    fn hanging_plugins_leave_the_others_their_own_threads() {
        let shared = Arc::new(Semaphore::new(4));
        let hanging: Vec<Lane> = (0..3).map(|_| Lane::new()).collect();
        let held: Vec<Slot> = hanging
            .iter()
            .flat_map(|lane| {
                lane.widen(32);
                (0..32)
                    .filter_map(|_| enter(lane, &shared))
                    .collect::<Vec<_>>()
            })
            .collect();
        assert_eq!(held.len(), 3 * OWN as usize + 4);
        let other = Lane::new();
        other.widen(4);
        let first = enter(&other, &shared);
        let second = enter(&other, &shared);
        assert!(first.is_some() && second.is_some());
        assert!(enter(&other, &shared).is_none());
        drop(first);
        assert!(enter(&other, &shared).is_some());
    }

    #[test]
    fn a_notice_waits_until_there_is_room() {
        let shared = Arc::new(Semaphore::new(1));
        let lane = Lane::new();
        let running = enter(&lane, &shared).unwrap();
        let mut notices: Vec<_> = (0..NOTICES)
            .map(|_| Box::pin(lane.enter_late(&shared).unwrap()))
            .collect();
        assert!(lane.enter_late(&shared).is_none());
        let mut context = Context::from_waker(Waker::noop());
        let first = &mut notices[0];
        assert!(first.as_mut().poll(&mut context).is_pending());
        drop(running);
        assert!(matches!(
            first.as_mut().poll(&mut context),
            Poll::Ready(Some(_))
        ));
        assert!(lane.enter_late(&shared).is_some());
    }

    #[test]
    fn the_interface_does_not_wait_behind_a_full_lane() {
        let shared = Arc::new(Semaphore::new(0));
        let lane = Lane::new();
        let _busy = enter(&lane, &shared).unwrap();
        assert!(enter(&lane, &shared).is_none());
        let mut entering = std::pin::pin!(lane.enter_urgent());
        let mut context = Context::from_waker(Waker::noop());
        assert!(matches!(
            entering.as_mut().poll(&mut context),
            Poll::Ready(Some(_))
        ));
    }

    #[test]
    fn a_lane_is_no_wider_than_asked() {
        let shared = Arc::new(Semaphore::new(8));
        let lane = Lane::new();
        let one = enter(&lane, &shared);
        assert!(one.is_some() && enter(&lane, &shared).is_none());
        lane.widen(3);
        let held: Vec<Slot> = (0..5).filter_map(|_| enter(&lane, &shared)).collect();
        // The first call still holds one of the plugin's own threads.
        assert_eq!(held.len(), 3);
    }
}
