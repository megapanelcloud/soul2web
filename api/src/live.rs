//! Sending to open connections, and other calls to Soul2Web. All of them work from any thread
//! and from any handler, and never wait for another plugin.

use soulshale_plugin::calls::{Data, PluginApi};
use soulshale_plugin::prelude::Result;
use soulshale_plugin::{Error, ErrorCode, Uuid};

use crate::absent;

use crate::protocol::read::{field, fields};
use crate::protocol::{HOST_API, User, VERSION, host_function};

static HOST: PluginApi = PluginApi::new(HOST_API, VERSION);

pub(crate) fn call(function: &str, request: Data) -> Result<Data> {
    HOST.try_call_from_thread(function, request)
}

/// The most one call between plugins holds.
const CALL: usize = 1 << 20;
/// What a call to `send` holds besides the message and the names: its field names and lengths.
const AROUND: usize = 128;

/// Refuses a message that does not fit into the call to Soul2Web, before it is made.
fn fits(parts: &[usize]) -> Result<()> {
    let size = parts
        .iter()
        .fold(AROUND, |sum, part| sum.saturating_add(*part));
    if size > CALL {
        return Err(Error::msg(format!(
            "a live message holds at most 1 MiB with its names, this one has {size} bytes: \
             nothing was sent, and what was kept before stays"
        )));
    }
    Ok(())
}

/// How many connections a message reached, and how many were too far behind to take it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Sent {
    pub sent: u32,
    pub full: u32,
}

/// The connections of one of this plugin's channels: `Live::channel("tiles").event("tile", json)`.
#[derive(Clone, Debug)]
pub struct Live {
    target: (&'static str, Data),
}

impl Live {
    pub fn channel(name: &str) -> Live {
        Live {
            target: ("channel", Data::from(name)),
        }
    }

    fn send<const N: usize>(&self, rest: [(&str, Data); N]) -> Result<Sent> {
        let (key, value) = &self.target;
        let size = |data: &Data| match data {
            Data::Text(text) => text.len(),
            _ => data.as_bytes().map_or(0, <[u8]>::len),
        };
        let mut parts = vec![size(value)];
        parts.extend(rest.iter().map(|(_, v)| size(v)));
        fits(&parts)?;
        let entries = [(*key, value.clone())].into_iter().chain(rest);
        let request = entries
            .filter(|(_, v)| *v != Data::Null)
            .map(|(k, v)| (k.to_owned(), v))
            .collect();
        let answer = call(host_function::SEND, Data::Fields(request))?;
        Ok(Sent {
            sent: field(&answer, "sent"),
            full: field(&answer, "full"),
        })
    }

    /// A server-sent event; also reaches WebSockets of the channel as a text message.
    ///
    /// # Errors
    /// An event holds at most 1 MiB with its name and the channel's; a larger one is not sent.
    pub fn event(&self, name: &str, data: &str) -> Result<Sent> {
        self.send([("event", Data::from(name)), ("text", Data::from(data))])
    }

    pub fn text(&self, text: &str) -> Result<Sent> {
        self.send([("text", Data::from(text)), ("event", Data::Null)])
    }

    /// At most 512 KiB per message.
    pub fn bytes(&self, data: &[u8]) -> Result<Sent> {
        self.send([("data", Data::bytes(data.to_vec())), ("event", Data::Null)])
    }

    /// Like [`Live::event`], and keeps the event: connections that join the channel later get
    /// the latest one of each name first. So a new visitor sees the current state without a
    /// call into the plugin. At most 3 MiB are kept per channel and 8 MiB per plugin; above that
    /// this fails and nothing is sent. [`Live::close`] forgets them.
    ///
    /// One event holds at most 1 MiB with its name and the channel's. A larger one fails, is not
    /// sent, and the event kept before under this name stays: newcomers get that older state.
    ///
    /// What is kept is lost when Soul2Web stops or reloads: send your state again on
    /// `PluginApiAdded` of `soul2web`.
    pub fn retain_event(&self, name: &str, data: &str) -> Result<Sent> {
        self.send([
            ("event", Data::from(name)),
            ("text", Data::from(data)),
            ("retain", Data::from(true)),
        ])
    }

    /// How many connections are open on the channel.
    pub fn count(&self) -> Result<u32> {
        let (key, value) = &self.target;
        let answer = call(host_function::COUNT, fields([(key, value.clone())]))?;
        Ok(field(&answer, "open"))
    }

    /// Ends the connections.
    pub fn close(&self) -> Result<()> {
        let (key, value) = &self.target;
        call(host_function::CLOSE, fields([(key, value.clone())]))?;
        Ok(())
    }
}

/// One WebSocket.
#[derive(Clone, Debug)]
pub struct Socket {
    pub id: u64,
    pub channel: String,
    pub user: Option<User>,
}

impl Socket {
    fn live(&self) -> Live {
        Live {
            target: ("socket", Data::Int(self.id.cast_signed())),
        }
    }

    pub fn send(&self, text: &str) -> Result<Sent> {
        self.live().text(text)
    }

    pub fn send_bytes(&self, data: &[u8]) -> Result<Sent> {
        self.live().bytes(data)
    }

    pub fn close(&self) -> Result<()> {
        self.live().close()
    }
}

/// What happened on a WebSocket.
#[derive(Clone, Copy, Debug)]
pub enum SocketEvent<'a> {
    Open,
    Text(&'a str),
    Binary(&'a [u8]),
    Close,
}

/// Sends a player a link that logs them in and opens `path` (below this plugin, `/` for its
/// page). The link goes to their chat only. `false` when they may not use Soul2Web, and when
/// there is none: then they are told so (see [`Web::text_without_soul2web`]).
///
/// [`Web::text_without_soul2web`]: crate::Web::text_without_soul2web
pub fn send_link(player: Uuid, path: &str) -> Result<bool> {
    let request = fields([("player", Data::from(player)), ("path", Data::from(path))]);
    match call(host_function::LINK, request) {
        Ok(answer) => Ok(field(&answer, "sent")),
        Err(e) if matches!(e.code(), ErrorCode::NotFound | ErrorCode::Disabled) => {
            absent::tell(player)?;
            Ok(false)
        }
        Err(e) => Err(e),
    }
}

/// How many live connections are open on all channels of this plugin.
pub fn live_connections() -> Result<u32> {
    Ok(field(&call(host_function::COUNT, fields([]))?, "open"))
}

/// Has Soul2Web ask again for the address, the folders and the settings it was told, such as
/// after the plugin read its config again or a folder came or went.
pub fn refresh() -> Result<()> {
    call(host_function::REFRESH, fields([]))?;
    Ok(())
}

/// The plugin's own address as it is now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OwnAddress {
    /// The address visitors open, as the server's owner may have set it.
    pub url: String,
    /// Whether Soul2Web listens there.
    pub open: bool,
    /// Why not; empty when it does.
    pub problem: String,
    /// The IP address and port it listens on, such as `0.0.0.0:8100`; empty while it does not.
    pub listen: String,
    /// Connections that are open there now.
    pub connections: u32,
}

/// The plugin's own address; `None` while it has none (yet), and without Soul2Web 0.2.
pub fn own_address() -> Option<OwnAddress> {
    let answer = call(host_function::INFO, fields([])).ok()?;
    let address = answer
        .field("address")
        .filter(|a| matches!(a, Data::Fields(_)))?;
    Some(OwnAddress {
        url: field(address, "url"),
        open: field(address, "open"),
        problem: field(address, "problem"),
        listen: field(address, "listen"),
        connections: field(address, "connections"),
    })
}

/// The version of the installed Soul2Web, such as `0.2.0`; `None` without it.
pub fn version() -> Option<String> {
    let answer = call(host_function::INFO, fields([])).ok()?;
    Some(field::<String>(&answer, "version")).filter(|version| !version.is_empty())
}

/// The address of the web interface, or `None` without Soul2Web.
pub fn server_url() -> Option<String> {
    let answer = call(host_function::INFO, fields([])).ok()?;
    Some(field::<String>(&answer, "url")).filter(|url| !url.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_message_must_fit_into_one_call() {
        assert!(fits(&[CALL - AROUND]).is_ok());
        let refused = fits(&[CALL - AROUND, 1]).unwrap_err().to_string();
        assert!(refused.contains("at most 1 MiB"), "{refused}");
    }
}
