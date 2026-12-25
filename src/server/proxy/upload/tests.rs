use std::convert::Infallible;
use std::sync::{Mutex, PoisonError};

use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper_util::rt::TokioIo;
use tokio::io::AsyncWriteExt;

use super::*;
use crate::logic::places::Places;

/// A plugin that takes its time and notes how an upload ended.
#[derive(Clone, Default)]
struct Slow {
    ends: Arc<Mutex<Vec<&'static str>>>,
    places: Arc<Places>,
    /// The login or address ends once the upload began.
    revoked: bool,
    /// The login ends this long after the upload began.
    ends_after: Option<Duration>,
}

impl Slow {
    fn note(&self, end: &'static str) {
        let mut ends = self.ends.lock().unwrap_or_else(PoisonError::into_inner);
        ends.push(end);
    }

    fn ends(&self) -> Vec<&'static str> {
        let ends = self.ends.lock().unwrap_or_else(PoisonError::into_inner);
        ends.clone()
    }
}

impl Target for Slow {
    async fn call(&self, _: &'static str, request: Data) -> Result<Answer, CallError> {
        tokio::time::sleep(Duration::from_millis(100)).await;
        let answer = |reply: ReplyOrContinue| Answer {
            data: reply.to_data(),
            unread: Unread::default(),
        };
        if request.get::<bool>("more").unwrap_or(false) {
            return Ok(answer(ReplyOrContinue::Continue));
        }
        self.note("last");
        Ok(answer(ReplyOrContinue::Reply(Reply::default())))
    }

    fn give_up(&self) {
        self.note("aborted");
    }

    fn ended(&self) -> Ended {
        match (self.revoked, self.ends_after) {
            (true, _) => Box::pin(std::future::ready(())),
            (false, Some(after)) => Box::pin(tokio::time::sleep(after)),
            (false, None) => Box::pin(std::future::pending()),
        }
    }

    fn place(&self) -> Option<Place> {
        Places::take(&self.places, [127, 0, 0, 1].into(), 1, 1)
    }
}

/// Uploads 1,400 KiB into `plugin` from a client that leaves at once.
fn upload(plugin: &Slow) {
    send(plugin, 1400, true);
}

/// Announces 1,400 KiB and sends `sent` of them; the client then leaves or stays silent.
fn send(plugin: &Slow, sent: usize, leave: bool) {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap();
    runtime.block_on(async {
        let (mut client, server) = tokio::io::duplex(4 << 20);
        let target = plugin.clone();
        let service = service_fn(move |request: hyper::Request<Incoming>| {
            let target = target.clone();
            async move {
                let pieces = Pieces {
                    body: request.into_body(),
                    buffer: Vec::new(),
                    taken: 0,
                    most: 4 << 20,
                    size: 512 << 10,
                    until: Instant::now() + WHOLE,
                };
                let _ = deliver(target, Head::default(), pieces).await;
                Ok::<_, Infallible>(Response::new(Body::empty()))
            }
        });
        let head = format!(
            "POST /up HTTP/1.1\r\ncontent-length: {}\r\n\r\n",
            1400 << 10
        );
        client.write_all(head.as_bytes()).await.unwrap();
        client.write_all(&vec![b'x'; sent << 10]).await.unwrap();
        let client = (!leave).then_some(client);
        let connection = http1::Builder::new().serve_connection(TokioIo::new(server), service);
        let connection = tokio::spawn(connection);
        tokio::time::sleep(Duration::from_millis(900)).await;
        drop(client);
        connection.abort();
        assert!(plugin.place().is_some(), "the place is given back");
    });
}

#[test]
fn an_upload_ends_although_the_client_left() {
    let plugin = Slow::default();
    upload(&plugin);
    assert_eq!(plugin.ends().len(), 1, "{:?}", plugin.ends());
}

#[test]
fn an_upload_stops_when_it_is_no_longer_welcome() {
    let plugin = Slow {
        revoked: true,
        ..Slow::default()
    };
    upload(&plugin);
    assert_eq!(plugin.ends(), ["aborted"]);
}

#[test]
fn a_stalled_upload_does_not_outlast_its_login() {
    let plugin = Slow {
        ends_after: Some(Duration::from_millis(300)),
        ..Slow::default()
    };
    // Enough for the first piece only; the client then says nothing more.
    send(&plugin, 600, false);
    assert_eq!(plugin.ends(), ["aborted"]);
}
