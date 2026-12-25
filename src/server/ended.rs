//! When what stays open for a request has to end: connections and transfers outlast the
//! request that was allowed.

use std::future::Future;
use std::pin::Pin;
use std::time::Duration;

use tokio::sync::watch;

/// How often rights that end without a word are looked at: a permission, a ban, an address's
/// rules.
const CHECK: Duration = Duration::from_secs(5);

/// Whether what stays open may still do so.
pub type Still = Box<dyn Fn() -> bool + Send + Sync>;

/// Resolves once it may not.
pub type Ended = Pin<Box<dyn Future<Output = ()> + Send>>;

/// Ends at once when a session ends and `still` then says no; else within [`CHECK`].
/// `ends` is [`Auth::ends`](crate::logic::auth::Auth::ends), taken before this is called.
pub fn ended(still: Still, mut ends: watch::Receiver<()>) -> Ended {
    Box::pin(async move {
        while still() {
            tokio::select! {
                changed = ends.changed() => if changed.is_err() {
                    return;
                },
                () = tokio::time::sleep(CHECK) => {}
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::task::{Context, Poll, Waker};

    use super::*;

    fn over(ended: &mut Ended) -> bool {
        ended.as_mut().poll(&mut Context::from_waker(Waker::noop())) == Poll::Ready(())
    }

    #[test]
    fn the_end_of_a_session_is_seen_at_once() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap();
        runtime.block_on(async {
            let holds = Arc::new(AtomicBool::new(true));
            let sessions = watch::Sender::new(());
            let asked = Arc::clone(&holds);
            let still = Box::new(move || asked.load(Ordering::Relaxed));
            let mut ended = ended(still, sessions.subscribe());
            assert!(!over(&mut ended));
            // Somebody else's session ended.
            sessions.send_replace(());
            assert!(!over(&mut ended));
            holds.store(false, Ordering::Relaxed);
            sessions.send_replace(());
            assert!(over(&mut ended));
        });
    }
}
