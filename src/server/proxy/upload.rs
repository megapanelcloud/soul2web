//! Passes a request with its body to the plugin, piece by piece.

use std::future::Future;
use std::sync::Arc;
use std::time::{Duration, Instant};

use hyper::body::{Body as _, Incoming};
use hyper::{Response, StatusCode};
use soul2web_api::protocol::{Head, HttpCall, Reply, ReplyOrContinue, function};
use soulshale_plugin::calls::Data;
use soulshale_plugin::data;

use super::super::body::{Body, text};
use super::super::ended::Ended;
use super::super::rest::frame;
use super::{Way, failed};
use crate::logic::places::Place;
use crate::logic::unread::Unread;
use crate::plugins::{Answer, CallError};

/// The longest a client may take for the next part of its body.
const PART: Duration = Duration::from_secs(30);
/// The longest a whole body may take.
const WHOLE: Duration = Duration::from_secs(3600);

/// The most bytes this request's body may have.
pub fn most(way: &Way, usual: u64) -> u64 {
    let limit = way.core.config.limits.max_upload_mb << 20;
    let streamed = way
        .manifest
        .uploads
        .iter()
        .any(|prefix| way.head.path.starts_with(prefix.as_str()));
    match way.manifest.max_body {
        _ if streamed => limit,
        0 => usual.min(limit),
        n => n.min(limit),
    }
}

fn too_large() -> Response<Body> {
    text(StatusCode::PAYLOAD_TOO_LARGE, "The upload is too large.")
}

fn not_allowed() -> Response<Body> {
    let why = "The upload is not allowed any more.";
    text(StatusCode::FORBIDDEN, why)
}

/// Reads the body in pieces of a fixed size.
struct Pieces {
    body: Incoming,
    buffer: Vec<u8>,
    taken: u64,
    most: u64,
    size: usize,
    until: Instant,
}

impl Pieces {
    /// The next piece and whether more follows it.
    async fn next(&mut self) -> Result<(Vec<u8>, bool), Response<Body>> {
        let broken = || text(StatusCode::BAD_REQUEST, "The upload broke off.");
        let mut ended = false;
        // One byte more than a piece tells whether another follows.
        while self.buffer.len() <= self.size && !ended {
            match tokio::time::timeout(PART, frame(&mut self.body)).await {
                Ok(Some(Ok(part))) => {
                    self.taken += part.len() as u64;
                    if self.taken > self.most {
                        return Err(too_large());
                    }
                    self.buffer.extend_from_slice(&part);
                }
                Ok(None) => ended = true,
                Ok(Some(Err(_))) => return Err(broken()),
                Err(_) => return Err(text(StatusCode::REQUEST_TIMEOUT, "Too slow.")),
            }
            if Instant::now() > self.until {
                return Err(text(StatusCode::REQUEST_TIMEOUT, "Too slow."));
            }
        }
        let rest = self.buffer.split_off(self.buffer.len().min(self.size));
        let piece = std::mem::replace(&mut self.buffer, rest);
        Ok((piece, !ended || !self.buffer.is_empty()))
    }
}

/// Where the pieces of a request go.
trait Target: Send + Sync + 'static {
    fn call(
        &self,
        name: &'static str,
        request: Data,
    ) -> impl Future<Output = Result<Answer, CallError>> + Send;
    /// Tells the plugin that an upload it began will not be finished.
    fn give_up(&self);
    /// Resolves once the upload may not go on: its login or editor has ended, or its own
    /// address does not take it any more.
    fn ended(&self) -> Ended;
    /// Room for an upload that may go on without its connection.
    fn place(&self) -> Option<Place>;
}

impl Target for Arc<Way> {
    async fn call(&self, name: &'static str, request: Data) -> Result<Answer, CallError> {
        let still = self.still();
        self.plugin
            .ask_while(name, request, self.timeout(), still)
            .await
    }

    fn give_up(&self) {
        self.plugin.abandon(self.head.id);
    }

    fn ended(&self) -> Ended {
        Way::ended(self)
    }

    fn place(&self) -> Option<Place> {
        match &self.app {
            Some(site) => site.upload_place(self.client),
            None => self.core.upload_place(self.client),
        }
    }
}

/// Passes the pieces on until the plugin replies.
async fn relay(
    target: impl Target,
    id: u64,
    mut pieces: Pieces,
    first: Data,
    more: bool,
) -> Result<(Reply, Unread), Response<Body>> {
    // Only a body in more than one piece leaves something behind in the plugin.
    let begun = more;
    let (mut name, mut request, mut more) = (function::HTTP, first, more);
    let mut ended = target.ended();
    loop {
        let answer = match target.call(name, request).await {
            Ok(answer) => answer,
            Err(e) => {
                // A first call that found no room, or came too late for its login, never
                // ran: the plugin knows of nothing.
                let never_ran = matches!(e, CallError::Busy | CallError::Ended);
                if begun && !(name == function::HTTP && never_ran) {
                    target.give_up();
                }
                return Err(match e {
                    CallError::Ended if begun => not_allowed(),
                    e => failed(&e),
                });
            }
        };
        match ReplyOrContinue::from_data(&answer.data) {
            ReplyOrContinue::Reply(reply) => return Ok((reply, answer.unread)),
            ReplyOrContinue::Continue if more => {}
            ReplyOrContinue::Continue => {
                target.give_up();
                return Err(failed(&CallError::Failed));
            }
        }
        // A client may take long for its next piece; the upload does not wait for it once
        // it may not go on.
        let next = tokio::select! {
            biased;
            () = &mut ended => Err(not_allowed()),
            next = pieces.next() => next,
        };
        let (piece, follows) = match next {
            Ok(next) => next,
            Err(response) => {
                target.give_up();
                return Err(response);
            }
        };
        more = follows;
        name = function::BODY;
        request = data!({
            "id": id.cast_signed(),
            "data": Data::bytes(piece),
            "more": more,
        });
    }
}

/// Sends the first piece with the head, then the others.
async fn deliver(
    target: impl Target,
    head: Head,
    mut pieces: Pieces,
) -> Result<(Reply, Unread), Response<Body>> {
    let (first, more) = pieces.next().await?;
    let id = head.id;
    let request = HttpCall {
        head,
        body: first,
        more,
    };
    if !more {
        return relay(target, id, pieces, request.to_data(), more).await;
    }
    // The plugin has to learn how an upload ends. A client that disconnects drops this future,
    // so the upload runs on its own; it keeps a place until it is done.
    let place = target.place().ok_or_else(|| failed(&CallError::Busy))?;
    let request = request.to_data();
    let upload = tokio::spawn(async move {
        let _place = place;
        relay(target, id, pieces, request, more).await
    });
    upload
        .await
        .unwrap_or_else(|_| Err(failed(&CallError::Failed)))
}

/// Sends the request and its body; the plugin's answer.
pub async fn send(
    way: &Arc<Way>,
    body: Incoming,
    most: u64,
    size: usize,
) -> Result<(Reply, Unread), Response<Body>> {
    if body.size_hint().lower() > most {
        return Err(too_large());
    }
    let pieces = Pieces {
        body,
        buffer: Vec::new(),
        taken: 0,
        most,
        size,
        until: Instant::now() + WHOLE,
    };
    deliver(Arc::clone(way), way.head.clone(), pieces).await
}

#[cfg(test)]
mod tests;
