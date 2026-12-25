//! HTTP on the Minecraft port: the server hands over connections that begin like HTTP, and
//! they are served like those of the own port.

use std::collections::HashMap;
use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::{Context, Poll, Waker};

use bytes::{Buf, Bytes};
use soulshale_plugin::abi::network::http_event;
use soulshale_plugin::network::{HttpConnection, HttpEvent, on_http};
use soulshale_plugin::{ErrorCode, Result};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::runtime::Handle;
use tokio::sync::{mpsc, watch};

use super::conn;
use super::router::Front;
use crate::core::{Core, GAME_PORT_PATH};

/// The most bytes a connection may have waiting to be read.
const MOST_WAITING: usize = 8 << 20;
/// The most bytes handed to the server at once.
const WRITE: usize = 64 * 1024;

/// The side of a connection the server's events reach.
struct Peer {
    bytes: mpsc::UnboundedSender<Bytes>,
    waiting: Arc<AtomicUsize>,
    /// Woken once the server takes bytes again.
    writer: Arc<Mutex<Option<Waker>>>,
}

type Peers = Arc<Mutex<HashMap<u64, Peer>>>;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A connection of the game port as a stream.
struct GameStream {
    connection: HttpConnection,
    bytes: mpsc::UnboundedReceiver<Bytes>,
    buffer: Bytes,
    waiting: Arc<AtomicUsize>,
    writer: Arc<Mutex<Option<Waker>>>,
    peers: Peers,
}

impl AsyncRead for GameStream {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        out: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        if self.buffer.is_empty() {
            match self.bytes.poll_recv(cx) {
                Poll::Ready(Some(bytes)) => {
                    self.waiting.fetch_sub(bytes.len(), Ordering::Relaxed);
                    self.buffer = bytes;
                }
                // Closed.
                Poll::Ready(None) => return Poll::Ready(Ok(())),
                Poll::Pending => return Poll::Pending,
            }
        }
        let count = self.buffer.len().min(out.remaining());
        if let Some(part) = self.buffer.get(..count) {
            out.put_slice(part);
        }
        self.buffer.advance(count);
        Poll::Ready(Ok(()))
    }
}

impl AsyncWrite for GameStream {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        data: &[u8],
    ) -> Poll<io::Result<usize>> {
        let part = data.get(..WRITE).unwrap_or(data);
        // Set first, so a `WRITABLE` between the refusal and the wait is not missed.
        *lock(&self.writer) = Some(cx.waker().clone());
        match self.connection.write(part) {
            Ok(()) => Poll::Ready(Ok(part.len())),
            Err(e) if e.code() == ErrorCode::Limit => Poll::Pending,
            Err(e) => Poll::Ready(Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                e.to_string(),
            ))),
        }
    }

    fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }

    fn poll_shutdown(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        let _ = self.connection.close();
        Poll::Ready(Ok(()))
    }
}

impl Drop for GameStream {
    fn drop(&mut self) {
        let _ = self.connection.close();
        lock(&self.peers).remove(&self.connection.0);
    }
}

/// Whether a request's head asks for something below [`GAME_PORT_PATH`].
fn is_ours(head: &[u8], base: &str) -> bool {
    let target = head.split(|b| *b == b' ').nth(1).unwrap_or_default();
    target
        .strip_prefix(base.as_bytes())
        .is_some_and(|rest| matches!(rest.first(), None | Some(b'/' | b'?')))
}

fn address(text: &str) -> IpAddr {
    text.parse::<SocketAddr>().map_or_else(
        |_| IpAddr::V4(Ipv4Addr::UNSPECIFIED),
        |a| a.ip().to_canonical(),
    )
}

struct GamePort {
    core: Arc<Core>,
    runtime: Handle,
    stop: watch::Receiver<bool>,
    peers: Peers,
}

impl GamePort {
    fn take(&self, event: &HttpEvent<'_>) -> bool {
        let base = self.core.config.public.as_ref().map_or("", |p| &p.path);
        let base = if base.is_empty() {
            GAME_PORT_PATH
        } else {
            base
        };
        // A proxy may strip its sub-path.
        let ours = is_ours(event.data(), base) || is_ours(event.data(), GAME_PORT_PATH);
        if !ours || *self.stop.borrow() {
            return false;
        }
        let connection = event.connection();
        let (sender, bytes) = mpsc::unbounded_channel();
        let waiting = Arc::new(AtomicUsize::new(event.data().len()));
        let writer = Arc::new(Mutex::new(None));
        let _ = sender.send(Bytes::copy_from_slice(event.data()));
        let peer = Peer {
            bytes: sender,
            waiting: Arc::clone(&waiting),
            writer: Arc::clone(&writer),
        };
        lock(&self.peers).insert(connection.0, peer);
        let stream = GameStream {
            connection,
            bytes,
            buffer: Bytes::new(),
            waiting,
            writer,
            peers: Arc::clone(&self.peers),
        };
        // The server limits the connections of this port itself.
        self.runtime.spawn(conn::serve(
            Arc::clone(&self.core),
            stream,
            address(event.address()),
            Front::Game,
            None,
            self.stop.clone(),
        ));
        true
    }

    /// Keeps what a connection sent until it is read; `true` when too much waits.
    fn receive(&self, id: u64, data: &[u8]) -> bool {
        let mut peers = lock(&self.peers);
        let Some(peer) = peers.get(&id) else {
            return false;
        };
        let waiting = peer.waiting.fetch_add(data.len(), Ordering::Relaxed) + data.len();
        if waiting > MOST_WAITING {
            // Its sender is dropped: the stream ends.
            peers.remove(&id);
            return true;
        }
        let _ = peer.bytes.send(Bytes::copy_from_slice(data));
        false
    }

    fn event(&self, event: &HttpEvent<'_>) -> bool {
        let id = event.connection().0;
        match event.kind() {
            http_event::REQUEST => return self.take(event),
            http_event::DATA => {
                if self.receive(id, event.data()) {
                    let _ = event.connection().close();
                }
            }
            http_event::WRITABLE => {
                let waker = lock(&self.peers)
                    .get(&id)
                    .and_then(|p| lock(&p.writer).take());
                if let Some(waker) = waker {
                    waker.wake();
                }
            }
            http_event::CLOSED => {
                let peer = lock(&self.peers).remove(&id);
                if let Some(waker) = peer.and_then(|p| lock(&p.writer).take()) {
                    waker.wake();
                }
            }
            _ => {}
        }
        true
    }
}

pub fn register(core: &Arc<Core>, runtime: Handle, stop: watch::Receiver<bool>) -> Result<()> {
    let port = GamePort {
        core: Arc::clone(core),
        runtime,
        stop,
        peers: Peers::default(),
    };
    on_http(move |event| Ok(port.event(event)))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::is_ours;

    #[test]
    fn only_requests_below_the_path_are_taken() {
        let ours = |line: &str| is_ours(line.as_bytes(), "/web");
        assert!(ours("GET /web HTTP/1.1"));
        assert!(ours("POST /web/api/login HTTP/1.1"));
        assert!(ours("GET /web?x HTTP/1.1"));
        assert!(!ours("GET /webmap/ HTTP/1.1"));
        assert!(!ours("GET /pack.zip HTTP/1.1"));
        assert!(!ours("junk"));
    }
}
