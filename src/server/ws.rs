//! One WebSocket: what the client says goes to the plugin, what the plugin sends to the client.

use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use futures_util::stream::{SplitSink, SplitStream};
use futures_util::{SinkExt, StreamExt};
use hyper::upgrade::OnUpgrade;
use hyper_util::rt::TokioIo;
use soul2web_api::User;
use soul2web_api::protocol::{PIECE, function};
use soulshale_plugin::calls::Data;
use soulshale_plugin::data;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::oneshot;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message as Frame;
use tokio_tungstenite::tungstenite::protocol::{Role, WebSocketConfig};

use super::ended::Ended;
use super::proxy::Way;
use crate::live::{Inbox, Message};
use crate::plugins::CallError;

/// How often the server pings.
const PING: Duration = Duration::from_secs(15);
/// A client that says nothing for this long, not even a pong, is gone.
const SILENT: Duration = Duration::from_secs(45);
/// The longest one message may take to leave.
const SEND: Duration = Duration::from_secs(30);
/// How long the goodbye may take: a client that does not read is not waited for.
const GOODBYE: Duration = Duration::from_secs(1);

/// What a socket talks to.
trait Peer: Send + Sync {
    /// Tells the plugin that the socket opened or closed.
    fn note(&self, id: u64, event: &'static str) -> impl Future<Output = ()> + Send;
    /// Passes on what the client said; `false` when its login does not allow that any more.
    fn message(&self, id: u64, payload: (&'static str, Data)) -> impl Future<Output = bool> + Send;
}

struct Socket {
    way: Arc<Way>,
    channel: String,
}

impl Socket {
    fn request(&self, id: u64, event: &str, payload: Option<(&str, Data)>) -> Data {
        let way = &self.way;
        let mut request = data!({
            "socket": id.cast_signed(),
            "channel": &self.channel,
            "user": User::to_data(way.head.user.as_ref()),
            "event": event,
            "base": &way.head.base,
        });
        if let (Data::Fields(fields), Some((name, value))) = (&mut request, payload) {
            fields.insert(name.to_owned(), value);
        }
        request
    }
}

impl Peer for Socket {
    async fn note(&self, id: u64, event: &'static str) {
        let request = self.request(id, event, None);
        let (plugin, wait) = (&self.way.plugin, self.way.timeout());
        let _ = plugin.call(function::SOCKET, request, wait).await;
    }

    async fn message(&self, id: u64, payload: (&'static str, Data)) -> bool {
        // Each message of a visitor of an own address counts like a request there.
        if let Some(site) = &self.way.app {
            while !site.allow(self.way.client) {
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }
        let request = self.request(id, "message", Some(payload));
        let still = self.way.still();
        let (plugin, wait) = (&self.way.plugin, self.way.timeout());
        let told = plugin.call_while(function::SOCKET, request, wait, still);
        !matches!(told.await, Err(CallError::Ended))
    }
}

fn frame(message: Message) -> Frame {
    match message {
        Message::Text { event: None, text } => Frame::text(text.to_string()),
        // A named event keeps its name, as JSON.
        Message::Text {
            event: Some(name),
            text,
        } => Frame::text(serde_json::json!({ "event": &*name, "data": &*text }).to_string()),
        Message::Binary(data) => Frame::binary(data),
        Message::Close => Frame::Close(None),
    }
}

/// Sends what the plugin says, until it closes the connection or `done` says to end.
async fn write<S: AsyncRead + AsyncWrite + Unpin>(
    mut sink: SplitSink<WebSocketStream<S>, Frame>,
    mut inbox: Inbox,
    mut done: oneshot::Receiver<()>,
) {
    let mut ping = tokio::time::interval(PING);
    loop {
        let next = tokio::select! {
            biased;
            _ = &mut done => break,
            message = inbox.recv() => message.map(frame),
            _ = ping.tick() => Some(Frame::Ping(Vec::new().into())),
        };
        let Some(next) = next else { break };
        tokio::select! {
            biased;
            // Stuck with a client that takes nothing: the socket is dropped as it is.
            _ = &mut done => return,
            sent = tokio::time::timeout(SEND, sink.send(next)) => {
                if !matches!(sent, Ok(Ok(()))) {
                    return;
                }
            }
        }
    }
    let _ = tokio::time::timeout(GOODBYE, sink.close()).await;
}

async fn read<S: AsyncRead + AsyncWrite + Unpin>(
    peer: &impl Peer,
    id: u64,
    mut stream: SplitStream<WebSocketStream<S>>,
) {
    while let Ok(Some(Ok(message))) = tokio::time::timeout(SILENT, stream.next()).await {
        let payload = match message {
            Frame::Text(text) => ("text", Data::from(text.as_str())),
            Frame::Binary(data) => ("data", Data::bytes(data.to_vec())),
            Frame::Close(_) => break,
            _ => continue,
        };
        // One after another: a client that is faster than the plugin waits.
        if !peer.message(id, payload).await {
            break;
        }
    }
}

/// Carries the messages both ways until a side ends it or `ended` resolves. What still waits
/// then, to the plugin or to the client, is dropped.
async fn converse<S>(peer: impl Peer, socket: WebSocketStream<S>, inbox: Inbox, ended: Ended)
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let (sink, stream) = socket.split();
    let id = inbox.id;
    let (done, closing) = oneshot::channel();
    let mut writer = tokio::spawn(write(sink, inbox, closing));
    let talk = async {
        peer.note(id, "open").await;
        read(&peer, id, stream).await;
    };
    tokio::select! {
        biased;
        () = ended => {}
        () = talk => {}
        // The plugin closed it or the client takes nothing.
        _ = &mut writer => {}
    }
    if !writer.is_finished() {
        let _ = done.send(());
        let _ = writer.await;
    }
    peer.note(id, "close").await;
}

pub async fn run(way: Arc<Way>, channel: String, upgrade: OnUpgrade, inbox: Inbox) {
    let Ok(upgraded) = upgrade.await else { return };
    // The login may have ended while the client switched: the plugin hears of nothing then.
    if !way.still()() {
        return;
    }
    let config = WebSocketConfig::default()
        .max_message_size(Some(PIECE))
        .max_frame_size(Some(PIECE));
    let socket =
        WebSocketStream::from_raw_socket(TokioIo::new(upgraded), Role::Server, Some(config)).await;
    let ended = way.ended();
    converse(Socket { way, channel }, socket, inbox, ended).await;
}

#[cfg(test)]
mod tests;
