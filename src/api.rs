//! The functions plugins call: sending to open connections, links and editors.

use bytes::Bytes;
use soul2web_api::protocol::{HOST_API, VERSION, host_function};
use soulshale_plugin::calls::{Call, Data};
use soulshale_plugin::{Concurrent, Error, Load, Result, Uuid, data};

use crate::Soul2Web;
use crate::core::Core;
use crate::live::{Message, Target};
use crate::logic::net::page_link;
use crate::{editor, game};

fn target(call: &Call<'_>) -> Result<Target> {
    match call.get::<Option<i64>>("socket")? {
        Some(socket) => Ok(Target::Socket(socket.cast_unsigned())),
        None => Ok(Target::Channel(call.get("channel")?)),
    }
}

fn send(core: &Core, call: &Call<'_>) -> Result<Data> {
    let message = match call.data().field("data").and_then(Data::as_bytes) {
        Some(data) => Message::Binary(Bytes::copy_from_slice(data)),
        None => Message::Text {
            event: call.get::<Option<String>>("event")?.map(Into::into),
            text: call
                .get::<Option<String>>("text")?
                .unwrap_or_default()
                .into(),
        },
    };
    // Only the caller's own connections.
    let target = target(call)?;
    let kept = call.get::<Option<bool>>("retain")?.unwrap_or(false);
    let (sent, full) = match &target {
        Target::Channel(channel) if kept => core
            .hub
            .keep(call.caller(), channel, message)
            .ok_or_else(|| {
                Error::msg(
                    "too much is kept for newcomers (3 MiB per channel, 8 MiB and 1,024 events per \
                 plugin)",
                )
            })?,
        _ => core.hub.send(call.caller(), &target, &message),
    };
    Ok(data!({ "sent": sent, "full": full }))
}

fn count(core: &Core, call: &Call<'_>) -> Result<Data> {
    let all = call.data().field("channel").is_none() && call.data().field("socket").is_none();
    let target = if all { None } else { Some(target(call)?) };
    let open = core.hub.count(call.caller(), target.as_ref());
    Ok(data!({ "open": open }))
}

fn info(core: &Core, call: &Call<'_>) -> Result<Data> {
    let address = core
        .apps
        .status(call.caller())
        .map_or(Data::Null, |status| {
            let open = status.open();
            let listening = core.apps.listening(call.caller()).filter(|_| open);
            let (listen, connections) = listening.map_or_else(Default::default, |(socket, n)| {
                (socket.to_string(), u32::try_from(n).unwrap_or(u32::MAX))
            });
            data!({
                "url": status.url,
                "open": open,
                "problem": status.problem,
                "listen": listen,
                "connections": connections,
            })
        });
    Ok(data!({
        "url": core.url(None),
        "version": env!("CARGO_PKG_VERSION"),
        "address": address,
    }))
}

fn link(core: &Core, call: &Call<'_>) -> Result<Data> {
    let player: Uuid = call.get("player")?;
    let path = call.get::<Option<String>>("path")?.unwrap_or_default();
    // Always below the caller's own pages.
    let path = page_link(call.caller(), &path);
    let sent = path.is_some_and(|path| game::send_link(core, player, &path, "link.plugin"));
    Ok(data!({ "sent": sent }))
}

fn editor_link(core: &Core, call: &Call<'_>) -> Result<Data> {
    let path = call.get::<Option<String>>("path")?.unwrap_or_default();
    // Always the caller's own editor.
    let plugin = call.caller();
    // Shown to whoever has to run it again; only what a command can look like.
    let command = call.get::<Option<String>>("command")?.unwrap_or_default();
    let command = command_line(&command);
    if call.get::<Option<bool>>("console")?.unwrap_or(false) {
        let link = editor::console(core, (plugin, command), &path);
        let sent = link.is_some();
        let lines = link.unwrap_or_else(|| vec!["No editor link could be made.".to_owned()]);
        let lines = Data::List(lines.into_iter().map(Data::from).collect());
        return Ok(data!({ "sent": sent, "lines": lines }));
    }
    let player: Uuid = call.get("player")?;
    Ok(data!({ "sent": editor::send(core, player, (plugin, command), &path) }))
}

/// A command line as typed, or nothing if it is not one that can be shown.
fn command_line(line: &str) -> &str {
    let plain = |c: char| c.is_ascii_alphanumeric() || "-_:. ".contains(c);
    let line = line.trim();
    if line.len() <= 64 && line.chars().all(plain) {
        line
    } else {
        ""
    }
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
        .open(host_function::INFO, |plugin, _, call| {
            info(&plugin.core, call)
        })
        .nested()
        .open(host_function::COUNT, |plugin, _, call| {
            count(&plugin.core, call)
        })
        .nested()
        .open(host_function::REFRESH, |plugin, _, call| {
            if let Some(connected) = plugin.core.directory.get(call.caller()) {
                connected.outdate();
                plugin.core.describe_all();
            }
            Ok(data!({}))
        })
        .nested()
        // Restricted: it puts a message into a player's chat.
        .restricted(host_function::LINK, |plugin, _, call| {
            link(&plugin.core, call)
        })
        .nested()
        // Restricted: it logs a player or the console in.
        .restricted(host_function::EDITOR, |plugin, _, call| {
            editor_link(&plugin.core, call)
        })
        .nested()
        .register()?;
    Ok(())
}
