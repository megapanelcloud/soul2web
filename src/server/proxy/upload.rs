//! Passes a request with its body to the plugin, piece by piece.

use std::time::{Duration, Instant};

use hyper::body::{Body as _, Incoming};
use hyper::{Response, StatusCode};
use soul2web_api::protocol::{HttpCall, Reply, ReplyOrContinue, function};
use soulshale_plugin::calls::Data;
use soulshale_plugin::data;

use super::super::body::{Body, text};
use super::super::rest::frame;
use super::{Way, failed};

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

async fn call(way: &Way, name: &'static str, request: Data) -> Result<Data, Response<Body>> {
    way.plugin
        .call(name, request, way.timeout())
        .await
        .map_err(|e| failed(&e))
}

/// Tells the plugin that an upload it began will not be finished.
async fn give_up(way: &Way) {
    let request = data!({ "id": way.head.id.cast_signed() });
    let _ = way
        .plugin
        .call(function::CLOSED, request, way.timeout())
        .await;
}

/// A call that carries a part of a body; an upload that ends with it is given up.
async fn call_part(
    way: &Way,
    name: &'static str,
    request: Data,
    upload: bool,
) -> Result<Data, Response<Body>> {
    let answer = call(way, name, request).await;
    if answer.is_err() && upload {
        give_up(way).await;
    }
    answer
}

/// Sends the request and its body; the plugin's answer.
pub async fn send(
    way: &Way,
    body: Incoming,
    most: u64,
    size: usize,
) -> Result<Reply, Response<Body>> {
    if body.size_hint().lower() > most {
        return Err(too_large());
    }
    let mut pieces = Pieces {
        body,
        buffer: Vec::new(),
        taken: 0,
        most,
        size,
        until: Instant::now() + WHOLE,
    };
    let (first, more) = pieces.next().await?;
    let request = HttpCall {
        head: way.head.clone(),
        body: first,
        more,
    };
    let mut answer = call_part(way, function::HTTP, request.to_data(), more).await?;
    let mut more = more;
    loop {
        match ReplyOrContinue::from_data(&answer) {
            ReplyOrContinue::Reply(reply) => return Ok(reply),
            ReplyOrContinue::Continue if more => {}
            ReplyOrContinue::Continue => {
                give_up(way).await;
                return Err(failed(&crate::plugins::CallError::Failed));
            }
        }
        let (piece, follows) = match pieces.next().await {
            Ok(next) => next,
            Err(response) => {
                give_up(way).await;
                return Err(response);
            }
        };
        more = follows;
        let request = data!({
            "id": way.head.id.cast_signed(),
            "data": Data::bytes(piece),
            "more": more,
        });
        answer = call_part(way, function::BODY, request, true).await?;
    }
}
