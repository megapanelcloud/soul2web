//! Connect a Soulshale plugin to [Soul2Web](https://github.com/megapanelcloud/soul2web): one web
//! server for all plugins, with login and permissions.
//!
//! ```no_run
//! use soul2web_api::prelude::*;
//! use soulshale_plugin::prelude::*;
//!
//! struct Greeter {
//!     enabled: bool,
//! }
//!
//! impl Plugin for Greeter {
//!     fn load(load: &mut Load<Self>) -> Result<Self> {
//!         load.web("greeter", "Greeter")
//!             .settings(
//!                 |this, _, _| Settings::new().field(Field::toggle("enabled", "Enabled").value(this.enabled)),
//!                 |this, _, _, values| {
//!                     this.enabled = values.bool("enabled").unwrap_or(this.enabled);
//!                     Ok(Saved::done())
//!                 },
//!             )
//!             .register()?;
//!         Ok(Greeter { enabled: true })
//!     }
//! }
//! # soulshale_plugin::export_plugin!(Greeter);
//! ```
//!
//! The plugin runs on a server without Soul2Web too, only without the web interface: the log says
//! so once after the start, and [`send_link`] and [`send_editor`] tell who asked. A plugin whose
//! own config switches its web interface off says so with [`Web::wanted`] or [`set_wanted`], and
//! nothing is said.

mod absent;
mod again;
mod editor;
mod label;
mod live;
mod outcome;
pub mod protocol;
mod request;
mod response;
mod serve;
mod settings;
mod web;

pub use absent::set_wanted;
#[doc(hidden)]
pub use again::Again;
pub use editor::send_editor;
pub use label::Label;
pub use live::{
    Live, OwnAddress, Socket, SocketEvent, live_connections, own_address, refresh, send_link,
    server_url, version,
};
pub use outcome::{Saved, Values};
pub use protocol::{Address, AddressLimits, Folder, Missing, User};
pub use request::Request;
pub use response::Response;
#[doc(hidden)]
pub use response::content_type;
pub use settings::{Field, Kind, Section, Settings, Value};
pub use web::{LoadWeb, Piece, Web};

/// Everything a plugin usually needs.
pub mod prelude {
    pub use crate::{
        Address, AddressLimits, Field, Folder, Label, Live, LoadWeb as _, Missing, Piece, Request,
        Response, Saved, Section, Settings, Socket, SocketEvent, User, Value, Values,
    };
}
