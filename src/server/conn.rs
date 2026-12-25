//! Accepting connections and serving HTTP on them, with limits on how many there are and how
//! long one may stall.

use std::io;
use std::net::{IpAddr, TcpListener};
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper_util::rt::{TokioIo, TokioTimer};
use soulshale_plugin::warn;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::sync::watch;

use super::cut;
use super::router::{self, Front};
use crate::core::Core;
use crate::logic::net::canonical;
use crate::logic::places::{Place, Places};

/// How long a request's head may take, also the wait for the next one on an open connection.
const HEAD: Duration = Duration::from_secs(15);
/// A client that takes nothing for this long is dropped.
const STALLED: u64 = 60;
const HEAD_BYTES: usize = 32 * 1024;
const HEADERS: usize = 64;
/// How long a connection whose login ended gets to end by itself.
const LAST_WORDS: Duration = Duration::from_millis(500);

pub async fn accept(core: Arc<Core>, listener: TcpListener, mut stop: watch::Receiver<bool>) {
    let listener = match tokio::net::TcpListener::from_std(listener) {
        Ok(listener) => listener,
        Err(e) => return warn!("the web server cannot listen: {e}"),
    };
    let open = Arc::new(Places::default());
    let limits = core.config.limits;
    loop {
        let accepted = tokio::select! {
            accepted = listener.accept() => accepted,
            _ = stop.changed() => return,
        };
        let Ok((stream, peer)) = accepted else {
            // Out of file handles, for example: do not spin.
            tokio::time::sleep(Duration::from_millis(100)).await;
            continue;
        };
        let address = canonical(peer.ip());
        let per_address = core.per_address(address);
        let Some(place) = Places::take(&open, address, limits.connections, per_address) else {
            continue;
        };
        let _ = stream.set_nodelay(true);
        let core = Arc::clone(&core);
        tokio::spawn(serve(
            core,
            stream,
            address,
            Front::Web,
            Some(place),
            stop.clone(),
        ));
    }
}

/// A stream that notes since when a write makes no progress, and holds the connection's place.
struct Watched<S> {
    stream: S,
    /// Seconds after `started` since a write waits; 0: none waits.
    blocked: Arc<AtomicU64>,
    started: Instant,
    _place: Option<Place>,
}

impl<S> Watched<S> {
    fn note<T>(&self, polled: &Poll<T>) {
        if polled.is_ready() {
            self.blocked.store(0, Ordering::Relaxed);
        } else {
            let now = self.started.elapsed().as_secs().max(1);
            let _ = self
                .blocked
                .compare_exchange(0, now, Ordering::Relaxed, Ordering::Relaxed);
        }
    }
}

impl<S: AsyncRead + Unpin> AsyncRead for Watched<S> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_read(cx, buf)
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for Watched<S> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        data: &[u8],
    ) -> Poll<io::Result<usize>> {
        let polled = Pin::new(&mut self.stream).poll_write(cx, data);
        self.note(&polled);
        polled
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let polled = Pin::new(&mut self.stream).poll_flush(cx);
        self.note(&polled);
        polled
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_shutdown(cx)
    }
}

/// Serves HTTP on one connection until it ends, stalls or the server stops.
pub async fn serve<S>(
    core: Arc<Core>,
    stream: S,
    peer: IpAddr,
    front: Front,
    place: Option<Place>,
    mut stop: watch::Receiver<bool>,
) where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let blocked = Arc::new(AtomicU64::new(0));
    let started = Instant::now();
    let watched = Watched {
        stream,
        blocked: Arc::clone(&blocked),
        started,
        _place: place,
    };
    let (telling, mut sending) = cut::watch();
    let service = service_fn(move |request| {
        let answered = router::handle(Arc::clone(&core), peer, front.clone(), request);
        let telling = telling.clone();
        async move {
            telling.request();
            let response = answered.await;
            if let Ok(response) = &response {
                telling.answer(response);
            }
            response
        }
    });
    let connection = http1::Builder::new()
        .timer(TokioTimer::new())
        .header_read_timeout(HEAD)
        .max_buf_size(HEAD_BYTES)
        .max_headers(HEADERS)
        .serve_connection(TokioIo::new(watched), service)
        .with_upgrades();
    let mut connection = std::pin::pin!(connection);
    loop {
        tokio::select! {
            _ = connection.as_mut() => return,
            () = sending.login_over() => {
                connection.as_mut().graceful_shutdown();
                let _ = tokio::time::timeout(LAST_WORDS, connection).await;
                return;
            }
            _ = stop.changed() => {
                connection.as_mut().graceful_shutdown();
                let _ = tokio::time::timeout(Duration::from_millis(500), connection).await;
                return;
            }
            () = tokio::time::sleep(Duration::from_secs(5)) => {
                let since = blocked.load(Ordering::Relaxed);
                if since != 0 && started.elapsed().as_secs() - since > STALLED {
                    return;
                }
            }
        }
    }
}
