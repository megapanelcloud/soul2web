//! An address of its own for a plugin's web app, and folders Soul2Web serves without asking the
//! plugin (part of the manifest).

use std::path::Path;

use soulshale_plugin::calls::Data;

use super::read::{field, fields, list, optional};

/// How many connections and requests an address of its own takes. 0 means "no limit" for the
/// numbers per address and per second.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AddressLimits {
    /// Open connections in all.
    pub connections: u32,
    /// Of them by one address of the internet.
    pub connections_per_address: u32,
    /// Requests per second of everybody; a burst of five seconds passes at once.
    pub requests_per_second: u32,
    /// Of them by one address of the internet.
    pub requests_per_second_per_address: u32,
    /// Live connections (events, WebSockets, live answers) at once. Each of them also counts
    /// for `connections`, and a quarter of those always stays free for requests.
    pub live_connections: u32,
    /// Whether the limits per address also count for this machine and local networks, where a
    /// reverse proxy has all its visitors from one address.
    pub limit_local: bool,
}

impl Default for AddressLimits {
    fn default() -> AddressLimits {
        AddressLimits {
            connections: 512,
            connections_per_address: 64,
            requests_per_second: 2000,
            requests_per_second_per_address: 500,
            live_connections: 384,
            limit_local: false,
        }
    }
}

/// An address of its own, where the plugin's web app lies at `/`. It is public: nobody logs in
/// there, and by default it only reads.
///
/// ```
/// use soul2web_api::Address;
///
/// let address = Address::new("0.0.0.0", 8100).public_url("https://map.example.org");
/// ```
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Address {
    /// The IP address to listen on.
    pub bind: String,
    pub port: u16,
    /// The address visitors open; empty: `http://localhost:<port>`.
    pub public_url: String,
    /// The paths that are served there; empty: all. A path ending in `/` covers what is below.
    pub only: Vec<String>,
    /// Whether requests other than `GET`, `HEAD` and `OPTIONS`, and WebSockets, reach the plugin.
    pub interactive: bool,
    /// Upload prefixes that also take uploads here.
    pub uploads: Vec<String>,
    /// The page a visitor gets while there are too many requests; empty: a line of text.
    pub busy_page: String,
    pub limits: AddressLimits,
}

impl Address {
    pub fn new(bind: impl Into<String>, port: u16) -> Address {
        Address {
            bind: bind.into(),
            port,
            ..Address::default()
        }
    }

    /// The address visitors open, such as behind a reverse proxy; may have a sub-path.
    pub fn public_url(mut self, url: impl Into<String>) -> Address {
        self.public_url = url.into();
        self
    }

    /// Serves only this path there, and others given the same way; ending in `/` it covers
    /// everything below.
    pub fn only(mut self, path: impl Into<String>) -> Address {
        self.only.push(path.into());
        self
    }

    /// Lets visitors change things: `POST`, `PUT`, `PATCH`, `DELETE` and WebSockets. **Nobody is
    /// logged in there**, so the handlers have to decide what anybody may do.
    pub fn interactive(mut self) -> Address {
        self.interactive = true;
        self
    }

    /// Also takes uploads below `prefix` here (with [`Address::interactive`]). Without this,
    /// upload paths are closed on this address.
    pub fn upload(mut self, prefix: impl Into<String>) -> Address {
        self.uploads.push(prefix.into());
        self
    }

    pub fn busy_page(mut self, html: impl Into<String>) -> Address {
        self.busy_page = html.into();
        self
    }

    pub fn limits(mut self, limits: AddressLimits) -> Address {
        self.limits = limits;
        self
    }

    pub(super) fn to_data(&self) -> Data {
        let limits = &self.limits;
        fields([
            ("bind", Data::from(&self.bind)),
            ("port", Data::from(u32::from(self.port))),
            ("public_url", Data::from(&self.public_url)),
            ("only", texts_data(&self.only)),
            ("interactive", Data::from(self.interactive)),
            ("uploads", texts_data(&self.uploads)),
            ("busy_page", Data::from(&self.busy_page)),
            ("connections", Data::from(limits.connections)),
            (
                "connections_per_address",
                Data::from(limits.connections_per_address),
            ),
            (
                "requests_per_second",
                Data::from(limits.requests_per_second),
            ),
            (
                "requests_per_second_per_address",
                Data::from(limits.requests_per_second_per_address),
            ),
            ("live_connections", Data::from(limits.live_connections)),
            ("limit_local", Data::from(limits.limit_local)),
        ])
    }

    /// `None` for anything that names no address.
    pub(super) fn from_data(data: &Data) -> Option<Address> {
        let port = u16::try_from(optional::<u32>(data, "port")?).ok()?;
        let usual = AddressLimits::default();
        let number = |name: &str, usual: u32| optional::<u32>(data, name).unwrap_or(usual);
        Some(Address {
            bind: field(data, "bind"),
            port,
            public_url: field(data, "public_url"),
            only: texts(data, "only"),
            interactive: field(data, "interactive"),
            uploads: texts(data, "uploads"),
            busy_page: field(data, "busy_page"),
            limits: AddressLimits {
                connections: number("connections", usual.connections),
                connections_per_address: number(
                    "connections_per_address",
                    usual.connections_per_address,
                ),
                requests_per_second: number("requests_per_second", usual.requests_per_second),
                requests_per_second_per_address: number(
                    "requests_per_second_per_address",
                    usual.requests_per_second_per_address,
                ),
                live_connections: number("live_connections", usual.live_connections),
                limit_local: field(data, "limit_local"),
            },
        })
    }
}

/// What a request for a file that is not there gets.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Missing {
    /// `404`.
    #[default]
    NotFound,
    /// `204`: there is nothing here, and that is fine.
    Empty,
    /// The plugin answers, with its files and its handler.
    Plugin,
}

/// A folder, or a single file, that Soul2Web serves for `GET` and `HEAD` without asking the
/// plugin. Native and Java plugins only.
///
/// ```
/// use soul2web_api::{Folder, Missing};
///
/// let tiles = Folder::new("/tiles/", "plugins/shop/tiles").missing(Missing::Empty);
/// let data = Folder::new("/data.json", "plugins/shop/data.json").precompressed();
/// ```
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Folder {
    /// The path below the plugin: ending in `/` a folder, else one file.
    pub at: String,
    /// Where it is on disk.
    pub path: String,
    pub missing: Missing,
    /// Files may be stored gzipped as `<name>.gz` and are sent that way.
    pub precompressed: bool,
    /// `Cache-Control`; empty: `no-cache` (browsers keep the file and ask whether it changed).
    pub cache: String,
}

impl Folder {
    pub fn new(at: &str, path: impl AsRef<Path>) -> Folder {
        Folder {
            at: format!("/{}", at.trim_start_matches('/')),
            path: path.as_ref().to_string_lossy().into_owned(),
            ..Folder::default()
        }
    }

    pub fn missing(mut self, missing: Missing) -> Folder {
        self.missing = missing;
        self
    }

    pub fn precompressed(mut self) -> Folder {
        self.precompressed = true;
        self
    }

    pub fn cache(mut self, control: impl Into<String>) -> Folder {
        self.cache = control.into();
        self
    }

    pub(super) fn to_data(&self) -> Data {
        let missing = match self.missing {
            Missing::NotFound => "not-found",
            Missing::Empty => "empty",
            Missing::Plugin => "plugin",
        };
        fields([
            ("at", Data::from(&self.at)),
            ("path", Data::from(&self.path)),
            ("missing", Data::from(missing)),
            ("precompressed", Data::from(self.precompressed)),
            ("cache", Data::from(&self.cache)),
        ])
    }

    pub(super) fn from_data(data: &Data) -> Folder {
        Folder {
            at: field(data, "at"),
            path: field(data, "path"),
            missing: match field::<String>(data, "missing").as_str() {
                "empty" => Missing::Empty,
                "plugin" => Missing::Plugin,
                _ => Missing::NotFound,
            },
            precompressed: field(data, "precompressed"),
            cache: field(data, "cache"),
        }
    }
}

fn texts_data(texts: &[String]) -> Data {
    Data::List(texts.iter().map(Data::from).collect())
}

pub(super) fn texts(data: &Data, name: &str) -> Vec<String> {
    list(data, name)
        .iter()
        .filter_map(|p| p.to::<String>().ok())
        .collect()
}
