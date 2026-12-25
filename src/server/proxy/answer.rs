//! Turns a plugin's answer into the HTTP response: whole, streamed or live.

use std::future::pending;
use std::io;
use std::sync::Arc;

use bytes::Bytes;
use hyper::upgrade::OnUpgrade;
use hyper::{Method, Response, StatusCode};
use soul2web_api::protocol::{Channel, ChannelKind, Reply, function};
use soulshale_plugin::calls::Data;
use soulshale_plugin::data;
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::handshake::derive_accept_key;

use super::super::body::{Body, header, text};
use super::super::ended::Ended;
use super::super::ws;
use super::Way;
use crate::logic::headers::from_plugin;
use crate::logic::unread::Unread;

fn response(way: &Way, reply: &Reply, body: Body) -> Response<Body> {
    let status = StatusCode::from_u16(reply.status)
        .ok()
        .filter(|s| !s.is_informational())
        .unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    let mut response = Response::new(body);
    *response.status_mut() = status;
    let sent = from_plugin(&reply.headers, &way.head.base, way.reader(), way.guarded());
    for (name, value) in sent {
        header(&mut response, &name, &value);
    }
    if !response.headers().contains_key("content-type") {
        header(&mut response, "content-type", "application/octet-stream");
    }
    response
}

/// Tells the plugin that nobody reads a stream any more.
async fn closed(way: &Way, stream: u64) {
    let request = data!({ "stream": stream.cast_signed() });
    let _ = way
        .plugin
        .call(function::CLOSED, request, way.timeout())
        .await;
}

/// Fetches the pieces of a stream as fast as the client takes them.
async fn pump(way: Arc<Way>, stream: u64, pieces: mpsc::Sender<io::Result<Bytes>>) {
    let mut login_over: Ended = match way.secret {
        Some(_) => way.ended(),
        None => Box::pin(pending()),
    };
    loop {
        // Waits here while the client is behind, but not longer than its login holds.
        let room = tokio::select! {
            room = pieces.reserve() => room,
            () = &mut login_over => {
                closed(&way, stream).await;
                // An error: a cut-off body must not look complete.
                let _ = pieces.send(Err(io::Error::other("the login ended"))).await;
                return;
            }
        };
        let Ok(room) = room else {
            return closed(&way, stream).await;
        };
        let request = data!({ "stream": stream.cast_signed() });
        // Nothing more is read for a login that ended meanwhile.
        let still = way.secret.is_some().then(|| way.still());
        let may = move || still.is_none_or(|still| still());
        let answer = way
            .plugin
            .call_while(function::READ, request, way.timeout(), may)
            .await;
        let Ok(answer) = answer else {
            // The connection breaks: a cut-off body must not look complete.
            room.send(Err(io::Error::other("the plugin stopped sending")));
            return closed(&way, stream).await;
        };
        let data = answer.field("data").and_then(Data::as_bytes);
        if let Some(data) = data.filter(|d| !d.is_empty()) {
            room.send(Ok(Bytes::copy_from_slice(data)));
        }
        if !answer.get::<bool>("more").unwrap_or(false) {
            return;
        }
    }
}

async fn live(
    way: Arc<Way>,
    reply: &Reply,
    channel: &Channel,
    upgrade: Option<(OnUpgrade, String)>,
) -> Response<Body> {
    let most_own = way.app.as_ref().map(|s| s.rules().limits.live_connections);
    let Some(inbox) = way.core.hub.join(&way.plugin.id, &channel.name, most_own) else {
        let mut refused = text(StatusCode::SERVICE_UNAVAILABLE, "Too many viewers.");
        // Else who is refused keeps a connection that others could use.
        header(&mut refused, "connection", "close");
        return refused;
    };
    match channel.kind {
        ChannelKind::WebSocket => {
            let Some((upgrade, key)) = upgrade else {
                return text(StatusCode::UPGRADE_REQUIRED, "This is a WebSocket.");
            };
            let mut response = response(&way, reply, Body::empty());
            *response.status_mut() = StatusCode::SWITCHING_PROTOCOLS;
            response.headers_mut().remove("content-type");
            for (name, value) in [
                ("upgrade", "websocket"),
                ("connection", "Upgrade"),
                (
                    "sec-websocket-accept",
                    derive_accept_key(key.as_bytes()).as_str(),
                ),
            ] {
                header(&mut response, name, value);
            }
            let name = channel.name.clone();
            tokio::spawn(ws::run(way, name, upgrade, inbox));
            response
        }
        kind => {
            let events = kind == ChannelKind::Events;
            let body = Body::live(inbox, events, way.ended());
            let mut response = response(&way, reply, body);
            if events {
                response.headers_mut().remove("content-type");
                header(&mut response, "content-type", "text/event-stream");
            }
            response.headers_mut().remove("cache-control");
            header(&mut response, "cache-control", "no-store");
            // Proxies pass events on at once.
            header(&mut response, "x-accel-buffering", "no");
            response
        }
    }
}

/// The response for a reply. A stream that is not read is closed when `unread` is dropped.
pub async fn answer(
    way: Arc<Way>,
    mut reply: Reply,
    mut unread: Unread,
    upgrade: Option<(OnUpgrade, String)>,
) -> Response<Body> {
    if let Some(channel) = reply.channel.take() {
        return live(way, &reply, &channel, upgrade).await;
    }
    let first = Bytes::from(std::mem::take(&mut reply.body));
    let Some(stream) = reply.stream else {
        return response(&way, &reply, Body::Full(Some(first)));
    };
    if way.head.method == Method::HEAD.as_str() {
        return response(&way, &reply, Body::empty());
    }
    let (pieces, body) = mpsc::channel(1);
    let response = response(&way, &reply, Body::Pieces(body));
    let _ = pieces.try_send(Ok(first));
    unread.take();
    tokio::spawn(pump(way, stream, pieces));
    response
}
