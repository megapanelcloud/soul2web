//! The wire protocol between Soul2Web and a connected plugin (docs/PROTOCOL.md). Both sides use
//! these types; plugins without this crate speak the same data.

mod app;
mod http;
mod manifest;
pub(crate) mod read;

pub use app::{Address, AddressLimits, Folder, Missing};
pub use http::{Channel, ChannelKind, Head, HttpCall, Reply, ReplyOrContinue, User};
pub use manifest::Manifest;

/// The API Soul2Web offers to plugins.
pub const HOST_API: &str = "soul2web";
/// A plugin offers its functions as `<plugin id>:web`.
pub const PLUGIN_SUFFIX: &str = ":web";
/// Major and minor version of both APIs. Fields and functions are only added within a major one.
pub const VERSION: (u32, u32) = (1, 0);
/// The most bytes of a body one call carries (a call holds at most 1 MiB).
pub const PIECE: usize = 512 * 1024;

/// The functions of a connected plugin.
pub mod function {
    pub const DESCRIBE: &str = "describe";
    pub const SETTINGS: &str = "settings";
    pub const SAVE: &str = "save";
    pub const HTTP: &str = "http";
    pub const BODY: &str = "body";
    pub const READ: &str = "read";
    pub const CLOSED: &str = "closed";
    pub const SOCKET: &str = "socket";
}

/// The functions Soul2Web offers.
pub mod host_function {
    pub const SEND: &str = "send";
    pub const CLOSE: &str = "close";
    pub const LINK: &str = "link";
    pub const INFO: &str = "info";
    pub const REFRESH: &str = "refresh";
    pub const COUNT: &str = "count";
    pub const EDITOR: &str = "editor";
}
