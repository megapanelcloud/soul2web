//! Response bodies: bytes at hand, pieces pulled from a plugin, and live connections.

use std::io;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;

use bytes::Bytes;
use hyper::body::Frame;
use hyper::header::{HeaderName, HeaderValue};
use hyper::{Response, StatusCode};
use tokio::sync::mpsc;
use tokio::time::Interval;

use super::ended::Ended;
use crate::live::{Inbox, Message};
use crate::logic::headers::OWN_POLICY;

/// How often an event stream says that it is still there.
const HEARTBEAT: Duration = Duration::from_secs(15);

pub struct LiveBody {
    inbox: Inbox,
    /// Server-sent events; else the bytes as they are.
    events: bool,
    ticks: Interval,
    /// `None` once the connection may not stay open.
    ended: Option<Ended>,
}

pub enum Body {
    Full(Option<Bytes>),
    Pieces(mpsc::Receiver<io::Result<Bytes>>),
    Live(Box<LiveBody>),
    /// Pieces that are cut off once `Ended` resolves.
    Until(Box<Body>, Option<Ended>),
}

impl Body {
    pub fn empty() -> Body {
        Body::Full(None)
    }

    pub fn live(inbox: Inbox, events: bool, ended: Ended) -> Body {
        let mut ticks = tokio::time::interval(HEARTBEAT);
        ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        Body::Live(Box::new(LiveBody {
            inbox,
            events,
            ticks,
            ended: Some(ended),
        }))
    }

    /// Cuts off a body that comes in pieces once `ended` resolves; a live one has its own end,
    /// and what is at hand goes out.
    pub fn until(self, ended: Ended) -> Body {
        match self {
            Body::Pieces(_) => Body::Until(Box::new(self), Some(ended)),
            other => other,
        }
    }
}

impl From<Vec<u8>> for Body {
    fn from(bytes: Vec<u8>) -> Body {
        Body::Full(Some(Bytes::from(bytes)))
    }
}

/// A server-sent event. Line breaks start new `data:` lines, so a text cannot add fields.
pub fn event(name: Option<&str>, text: &str) -> String {
    let mut out = String::new();
    if let Some(name) = name {
        out.push_str("event: ");
        out.extend(name.chars().filter(|c| !c.is_control()));
        out.push('\n');
    }
    for line in text.split('\n') {
        out.push_str("data: ");
        out.extend(line.chars().filter(|c| *c != '\r'));
        out.push('\n');
    }
    out.push('\n');
    out
}

impl LiveBody {
    fn encode(&self, message: Message) -> Bytes {
        match message {
            Message::Text { event: name, text } if self.events => {
                Bytes::from(event(name.as_deref(), &text))
            }
            Message::Text { text, .. } => Bytes::copy_from_slice(text.as_bytes()),
            // Events carry text only.
            Message::Binary(data) if self.events => {
                Bytes::from(event(None, &String::from_utf8_lossy(&data)))
            }
            Message::Binary(data) => data,
            Message::Close => Bytes::new(),
        }
    }

    fn poll(&mut self, cx: &mut Context<'_>) -> Poll<Option<Bytes>> {
        // Asked first: what still waits is not for who lost the right to it.
        let may = self.ended.as_mut();
        if may.is_none_or(|e| e.as_mut().poll(cx).is_ready()) {
            self.ended = None;
            return Poll::Ready(None);
        }
        match self.inbox.poll_recv(cx) {
            Poll::Ready(Some(message)) => return Poll::Ready(Some(self.encode(message))),
            Poll::Ready(None) => return Poll::Ready(None),
            Poll::Pending => {}
        }
        while self.ticks.poll_tick(cx).is_ready() {
            // The first tick is at once: the client learns that the stream is open.
            if self.events {
                return Poll::Ready(Some(Bytes::from_static(b":\n\n")));
            }
        }
        Poll::Pending
    }
}

impl hyper::body::Body for Body {
    type Data = Bytes;
    type Error = io::Error;

    fn poll_frame(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, io::Error>>> {
        match self.get_mut() {
            Body::Full(bytes) => Poll::Ready(bytes.take().map(|b| Ok(Frame::data(b)))),
            Body::Pieces(pieces) => pieces
                .poll_recv(cx)
                .map(|piece| piece.map(|p| p.map(Frame::data))),
            Body::Live(live) => live.poll(cx).map(|b| b.map(|b| Ok(Frame::data(b)))),
            Body::Until(body, ended) => {
                let Some(may) = ended.as_mut() else {
                    return Poll::Ready(None);
                };
                if may.as_mut().poll(cx).is_ready() {
                    *ended = None;
                    // An error: a cut-off body must not look complete.
                    return Poll::Ready(Some(Err(io::Error::other("the login ended"))));
                }
                Pin::new(&mut **body).poll_frame(cx)
            }
        }
    }

    fn size_hint(&self) -> hyper::body::SizeHint {
        match self {
            Body::Full(bytes) => {
                let length = bytes.as_ref().map_or(0, Bytes::len);
                hyper::body::SizeHint::with_exact(length as u64)
            }
            _ => hyper::body::SizeHint::default(),
        }
    }

    fn is_end_stream(&self) -> bool {
        matches!(self, Body::Full(None))
    }
}

/// Adds a header; one that is not valid is left out.
pub fn header(response: &mut Response<Body>, name: &str, value: &str) {
    if let (Ok(name), Ok(value)) = (name.parse::<HeaderName>(), HeaderValue::from_str(value)) {
        response.headers_mut().append(name, value);
    }
}

/// An answer of Soul2Web itself.
pub fn own(status: StatusCode, content_type: &str, body: impl Into<Vec<u8>>) -> Response<Body> {
    let mut response = Response::new(Body::from(body.into()));
    *response.status_mut() = status;
    for (name, value) in [
        ("content-type", content_type),
        ("content-security-policy", OWN_POLICY),
        ("x-content-type-options", "nosniff"),
        ("referrer-policy", "same-origin"),
        ("cache-control", "no-store"),
    ] {
        header(&mut response, name, value);
    }
    response
}

pub fn json(status: StatusCode, value: &serde_json::Value) -> Response<Body> {
    let mut response = own(status, "application/json", value.to_string());
    // Also not through a tag of another port of this host.
    header(&mut response, "cross-origin-resource-policy", "same-origin");
    response
}

/// An error the UI shows by its code.
pub fn refuse(status: StatusCode, code: &str) -> Response<Body> {
    json(status, &serde_json::json!({ "error": code }))
}

pub fn text(status: StatusCode, message: &str) -> Response<Body> {
    own(status, "text/plain; charset=utf-8", message)
}

pub fn redirect(location: &str) -> Response<Body> {
    let mut response = text(StatusCode::SEE_OTHER, "");
    header(&mut response, "location", location);
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_event_cannot_add_fields() {
        assert_eq!(
            event(Some("a\nb"), "x\r\nevent: y"),
            "event: ab\ndata: x\ndata: event: y\n\n"
        );
    }
}
