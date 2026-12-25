//! Sending to open connections, and other calls to Soul2Web. All of them work from any thread
//! and from any handler, and never wait for another plugin.

use soulshale_plugin::Uuid;
use soulshale_plugin::calls::{Data, PluginApi};
use soulshale_plugin::prelude::Result;

use crate::protocol::read::{field, fields};
use crate::protocol::{HOST_API, User, VERSION, host_function};

static HOST: PluginApi = PluginApi::new(HOST_API, VERSION);

fn call(function: &str, request: Data) -> Result<Data> {
    HOST.try_call_from_thread(function, request)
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

    fn send(&self, rest: [(&str, Data); 2]) -> Result<Sent> {
        let [first, second] = rest;
        let (key, value) = &self.target;
        let answer = call(
            host_function::SEND,
            fields([(key, value.clone()), first, second]),
        )?;
        Ok(Sent {
            sent: field(&answer, "sent"),
            full: field(&answer, "full"),
        })
    }

    /// A server-sent event; also reaches WebSockets of the channel as a text message.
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
/// page). The link goes to their chat only. `false` when they may not use Soul2Web.
pub fn send_link(player: Uuid, path: &str) -> Result<bool> {
    let request = fields([("player", Data::from(player)), ("path", Data::from(path))]);
    Ok(field(&call(host_function::LINK, request)?, "sent"))
}

/// The address of the web interface, or `None` without Soul2Web.
pub fn server_url() -> Option<String> {
    let answer = call(host_function::INFO, fields([])).ok()?;
    Some(field::<String>(&answer, "url")).filter(|url| !url.is_empty())
}
