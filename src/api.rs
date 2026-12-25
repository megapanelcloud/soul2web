//! The functions plugins call: sending to open connections and links for players.

use soul2web_api::protocol::{HOST_API, VERSION, host_function};
use soulshale_plugin::calls::{Call, Data};
use soulshale_plugin::{Concurrent, Load, Result, Uuid, data};

use crate::Soul2Web;
use crate::core::Core;
use crate::game;
use crate::live::{Message, Target};
use crate::logic::net::clean_path;

fn target(call: &Call<'_>) -> Result<Target> {
    match call.get::<Option<i64>>("socket")? {
        Some(socket) => Ok(Target::Socket(socket.cast_unsigned())),
        None => Ok(Target::Channel(call.get("channel")?)),
    }
}

fn send(core: &Core, call: &Call<'_>) -> Result<Data> {
    let message = match call.data().field("data").and_then(Data::as_bytes) {
        Some(data) => Message::Binary(data.to_vec()),
        None => Message::Text {
            event: call.get("event")?,
            text: call.get::<Option<String>>("text")?.unwrap_or_default(),
        },
    };
    // Only the caller's own connections.
    let (sent, full) = core.hub.send(call.caller(), &target(call)?, &message);
    Ok(data!({ "sent": sent, "full": full }))
}

fn link(core: &Core, call: &Call<'_>) -> Result<Data> {
    let player: Uuid = call.get("player")?;
    let path = call.get::<Option<String>>("path")?.unwrap_or_default();
    // Always below the caller's own pages.
    let path = clean_path(&format!(
        "/p/{}/{}",
        call.caller(),
        path.trim_start_matches('/')
    ));
    let sent = path.is_some_and(|path| game::send_link(core, player, &path, "link.plugin"));
    Ok(data!({ "sent": sent }))
}

pub fn register(load: &mut Load<Soul2Web, Concurrent>) -> Result<()> {
    load.offer(HOST_API, VERSION)
        // Open: they only reach the caller's own connections.
        .open(host_function::SEND, |plugin, _, call| {
            send(&plugin.core, call)
        })
        .nested()
        .open(host_function::CLOSE, |plugin, _, call| {
            let closed = plugin.core.hub.close(call.caller(), &target(call)?);
            Ok(data!({ "closed": closed }))
        })
        .nested()
        .open(host_function::INFO, |plugin, _, _| {
            Ok(data!({ "url": plugin.core.url(None) }))
        })
        .nested()
        .open(host_function::REFRESH, |plugin, _, call| {
            if let Some(connected) = plugin.core.directory.get(call.caller()) {
                connected.forget();
            }
            Ok(data!({}))
        })
        .nested()
        // Restricted: it puts a message into a player's chat.
        .restricted(host_function::LINK, |plugin, _, call| {
            link(&plugin.core, call)
        })
        .nested()
        .register()?;
    Ok(())
}
