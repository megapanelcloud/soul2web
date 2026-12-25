//! Accepting connections and serving HTTP on them, with limits on how many there are and how
//! long one may stall.

use std::collections::HashMap;
use std::io;
use std::net::{IpAddr, TcpListener};
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper_util::rt::{TokioIo, TokioTimer};
use soulshale_plugin::warn;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::sync::watch;

use super::router;
use crate::core::Core;
use crate::logic::net::{canonical, limit_group};

/// How long a request's head may take, also the wait for the next one on an open connection.
const HEAD: Duration = Duration::from_secs(15);
/// A client that takes nothing for this long is dropped.
const STALLED: u64 = 60;
const HEAD_BYTES: usize = 32 * 1024;
const HEADERS: usize = 64;

/// The open connections, to keep them within the limits.
#[derive(Default)]
struct Open {
    by_address: Mutex<HashMap<IpAddr, usize>>,
}

/// One counted connection; dropping it gives its place back.
pub struct Place {
    open: Arc<Open>,
    address: IpAddr,
}

impl Open {
    fn place(open: &Arc<Open>, address: IpAddr, all: usize, per_address: usize) -> Option<Place> {
        let mut by_address = open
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
            open: Arc::clone(open),
            address,
        })
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let mut by_address = self
            .open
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

pub async fn accept(core: Arc<Core>, listener: TcpListener, mut stop: watch::Receiver<bool>) {
    let listener = match tokio::net::TcpListener::from_std(listener) {
        Ok(listener) => listener,
        Err(e) => return warn!("the web server cannot listen: {e}"),
    };
    let open = Arc::new(Open::default());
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
        // A trusted proxy stands for many clients; only the total counts for it.
        let proxy = core
            .config
            .trusted_proxies
            .iter()
            .any(|n| n.contains(address));
        let per_address = if proxy {
            usize::MAX
        } else {
            limits.connections_per_address
        };
        let Some(place) = Open::place(&open, address, limits.connections, per_address) else {
            continue;
        };
        let _ = stream.set_nodelay(true);
        let core = Arc::clone(&core);
        tokio::spawn(serve(
            core,
            stream,
            address,
            false,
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
    game_port: bool,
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
    let service =
        service_fn(move |request| router::handle(Arc::clone(&core), peer, game_port, request));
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn places_are_limited_and_given_back() {
        let open = Arc::new(Open::default());
        let a: IpAddr = [1, 1, 1, 1].into();
        let b: IpAddr = [2, 2, 2, 2].into();
        let first = Open::place(&open, a, 3, 2).unwrap();
        let _second = Open::place(&open, a, 3, 2).unwrap();
        assert!(Open::place(&open, a, 3, 2).is_none());
        let _third = Open::place(&open, b, 3, 2).unwrap();
        assert!(Open::place(&open, b, 3, 2).is_none());
        drop(first);
        assert!(Open::place(&open, a, 3, 2).is_some());
    }
}
