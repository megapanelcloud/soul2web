//! Closing a connection whose answer outlives its login. A client that does not read holds the
//! answer back, and with it everything in the answer that would end it: only closing the
//! connection does then.

use std::future::pending;
use std::sync::{Arc, Mutex, PoisonError};

use hyper::Response;
use tokio::sync::mpsc;

use super::body::Body;
use super::ended::Ended;

/// Travels with an answer that needs a login, to the connection that sends it.
#[derive(Clone)]
pub struct Login(Arc<Mutex<Option<Ended>>>);

impl Login {
    /// `ended` resolves once the login no longer holds.
    pub fn new(ended: Ended) -> Login {
        Login(Arc::new(Mutex::new(Some(ended))))
    }
}

/// What a connection is told about each request, in order.
#[derive(Clone)]
pub struct Telling(mpsc::UnboundedSender<Option<Ended>>);

impl Telling {
    /// A new request: the answer before is sent.
    pub fn request(&self) {
        let _ = self.0.send(None);
    }

    pub fn answer(&self, response: &Response<Body>) {
        let Some(Login(ended)) = response.extensions().get::<Login>() else {
            return;
        };
        let ended = ended.lock().unwrap_or_else(PoisonError::into_inner).take();
        let _ = self.0.send(ended);
    }
}

/// The login of the answer a connection is sending.
pub struct Sending {
    told: mpsc::UnboundedReceiver<Option<Ended>>,
    login: Option<Ended>,
}

pub fn watch() -> (Telling, Sending) {
    let (tell, told) = mpsc::unbounded_channel();
    (Telling(tell), Sending { told, login: None })
}

async fn over(login: &mut Option<Ended>) {
    match login {
        Some(ended) => ended.await,
        None => pending().await,
    }
}

impl Sending {
    /// Resolves once the login of the last answer no longer holds. Only to be awaited until
    /// then.
    pub async fn login_over(&mut self) {
        loop {
            tokio::select! {
                // What was told first: a new request puts the old login aside.
                biased;
                Some(next) = self.told.recv() => self.login = next,
                () = over(&mut self.login) => return,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::task::{Context, Poll, Waker};

    use super::*;

    fn answer(ended: bool) -> Response<Body> {
        let mut response = Response::new(Body::empty());
        let ended: Ended = if ended {
            Box::pin(std::future::ready(()))
        } else {
            Box::pin(pending())
        };
        response.extensions_mut().insert(Login::new(ended));
        response
    }

    fn is_over(sending: &mut Sending) -> bool {
        let mut context = Context::from_waker(Waker::noop());
        let over = std::pin::pin!(sending.login_over());
        std::future::Future::poll(over, &mut context) == Poll::Ready(())
    }

    #[test]
    fn a_connection_hears_of_the_login_of_its_last_answer_only() {
        let (telling, mut sending) = watch();
        assert!(!is_over(&mut sending));
        telling.request();
        telling.answer(&answer(false));
        assert!(!is_over(&mut sending));
        telling.answer(&answer(true));
        // A request that needs no login came after: what is sent now has none.
        telling.request();
        telling.answer(&Response::new(Body::empty()));
        assert!(!is_over(&mut sending));
        telling.answer(&answer(true));
        assert!(is_over(&mut sending));
    }
}
