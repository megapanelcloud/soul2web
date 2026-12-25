//! One WebSocket: what the client says goes to the plugin, what the plugin sends to the client.

use std::sync::Arc;
use std::time::Duration;

use futures_util::stream::{SplitSink, SplitStream};
use futures_util::{SinkExt, StreamExt};
use hyper::upgrade::{OnUpgrade, Upgraded};
use hyper_util::rt::TokioIo;
use soul2web_api::User;
use soul2web_api::protocol::{PIECE, function};
use soulshale_plugin::calls::Data;
use soulshale_plugin::data;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message as Frame;
use tokio_tungstenite::tungstenite::protocol::{Role, WebSocketConfig};

use super::proxy::Way;
use crate::live::{Inbox, Message};

/// How often the server pings.
const PING: Duration = Duration::from_secs(15);
/// A client that says nothing for this long, not even a pong, is gone.
const SILENT: Duration = Duration::from_secs(45);
/// The longest one message may take to leave.
const SEND: Duration = Duration::from_secs(30);

type Socket = WebSocketStream<TokioIo<Upgraded>>;

async fn tell(way: &Way, channel: &str, id: u64, event: &str, payload: Option<(&str, Data)>) {
    let mut request = data!({
        "socket": id.cast_signed(),
        "channel": channel,
        "user": User::to_data(way.head.user.as_ref()),
        "event": event,
        "base": &way.head.base,
    });
    if let (Data::Fields(fields), Some((name, value))) = (&mut request, payload) {
        fields.insert(name.to_owned(), value);
    }
    let _ = way
        .plugin
        .call(function::SOCKET, request, way.timeout())
        .await;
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

async fn write(
    way: Arc<Way>,
    mut sink: SplitSink<Socket, Frame>,
    mut inbox: Inbox,
    mut done: tokio::sync::oneshot::Receiver<()>,
) {
    let still = way.still();
    let mut ping = tokio::time::interval(PING);
    let mut check = tokio::time::interval(Duration::from_secs(5));
    loop {
        let next = tokio::select! {
            message = inbox.recv() => message.map(frame),
            _ = ping.tick() => Some(Frame::Ping(Vec::new().into())),
            _ = check.tick() => {
                if still() {
                    continue;
                }
                None
            }
            _ = &mut done => None,
        };
        let Some(next) = next else { break };
        if !matches!(
            tokio::time::timeout(SEND, sink.send(next)).await,
            Ok(Ok(()))
        ) {
            return;
        }
    }
    let _ = tokio::time::timeout(SEND, sink.close()).await;
}

async fn read(way: &Way, channel: &str, id: u64, mut stream: SplitStream<Socket>) {
    while let Ok(Some(Ok(message))) = tokio::time::timeout(SILENT, stream.next()).await {
        let payload = match message {
            Frame::Text(text) => ("text", Data::from(text.as_str())),
            Frame::Binary(data) => ("data", Data::bytes(data.to_vec())),
            Frame::Close(_) => break,
            _ => continue,
        };
        // Nothing more once the address takes no WebSockets of this kind any longer.
        if !way.current() {
            break;
        }
        // Each message of a visitor of an own address counts like a request there.
        if let Some(site) = &way.app {
            while !site.allow(way.client) {
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }
        // One after another: a client that is faster than the plugin waits.
        tell(way, channel, id, "message", Some(payload)).await;
    }
}

pub async fn run(way: Arc<Way>, channel: String, upgrade: OnUpgrade, inbox: Inbox) {
    let Ok(upgraded) = upgrade.await else { return };
    let config = WebSocketConfig::default()
        .max_message_size(Some(PIECE))
        .max_frame_size(Some(PIECE));
    let socket =
        WebSocketStream::from_raw_socket(TokioIo::new(upgraded), Role::Server, Some(config)).await;
    let (sink, stream) = socket.split();
    let id = inbox.id;
    let (done, closing) = tokio::sync::oneshot::channel();
    let writer = tokio::spawn(write(Arc::clone(&way), sink, inbox, closing));
    tell(&way, &channel, id, "open", None).await;
    let mut writer = writer;
    tokio::select! {
        () = read(&way, &channel, id, stream) => {
            let _ = done.send(());
            let _ = writer.await;
        }
        // The plugin closed it, the login ended or the client takes nothing.
        _ = &mut writer => {}
    }
    tell(&way, &channel, id, "close", None).await;
}
