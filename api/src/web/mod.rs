//! Connecting a plugin: `load.web("shop", "Shop")...register()`.

mod dispatch;

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use soulshale_plugin::{Ctx, Load, Mode, PermissionDefault, Result, Serialized, warn};

use self::dispatch::{Shared, only_soul2web};
use crate::absent;
use crate::again::Again;
use crate::label::Label;
use crate::live::{Socket, SocketEvent};
use crate::outcome::{Saved, Values};
use crate::protocol::{Address, Folder, Manifest, PLUGIN_SUFFIX, User, VERSION, function};
use crate::request::Request;
use crate::response::Response;
use crate::serve::{Asset, Store};
use crate::settings::Settings;

type This<'a, P, M> = <M as Mode<P>>::This<'a>;
type Show<P, M> = Box<dyn Fn(This<'_, P, M>, &Ctx<'_>, &User) -> Settings + Send + Sync + 'static>;
type Save<P, M> =
    Box<dyn Fn(This<'_, P, M>, &Ctx<'_>, &User, &Values) -> Result<Saved> + Send + Sync + 'static>;
type Http<P, M> =
    Box<dyn Fn(This<'_, P, M>, &Ctx<'_>, &Request) -> Result<Response> + Send + Sync + 'static>;
type Upload<P, M> = Box<
    dyn Fn(This<'_, P, M>, &Ctx<'_>, &Request, Piece<'_>) -> Result<Option<Response>>
        + Send
        + Sync
        + 'static,
>;
type OnSocket<P, M> = Box<
    dyn Fn(This<'_, P, M>, &Ctx<'_>, &Socket, SocketEvent<'_>) -> Result<()>
        + Send
        + Sync
        + 'static,
>;

type ServeAt<P, M> =
    Box<dyn Fn(This<'_, P, M>, &Ctx<'_>) -> Option<Address> + Send + Sync + 'static>;
type Folders<P, M> = Box<dyn Fn(This<'_, P, M>, &Ctx<'_>) -> Vec<Folder> + Send + Sync + 'static>;

/// A part of a streamed upload.
#[derive(Clone, Copy, Debug)]
pub enum Piece<'a> {
    /// More follow.
    Data(&'a [u8]),
    /// The body is complete.
    Last(&'a [u8]),
    /// The upload will not be finished (the client went away, a limit was reached): remove
    /// what was stored of it.
    Aborted,
}

/// Adds [`LoadWeb::web`] to [`Load`].
pub trait LoadWeb<P: 'static, M: Mode<P>> {
    /// Connects this plugin to Soul2Web. `id` is the plugin's id from `plugin.toml`, `title`
    /// what the web interface shows.
    fn web(&mut self, id: &str, title: impl Into<Label>) -> Web<'_, P, M>;
}

impl<P: Send + 'static, M: Mode<P>> LoadWeb<P, M> for Load<P, M> {
    fn web(&mut self, id: &str, title: impl Into<Label>) -> Web<'_, P, M> {
        Web {
            load: self,
            id: id.to_owned(),
            manifest: Manifest {
                title: title.into(),
                ..Manifest::default()
            },
            handlers: Handlers {
                settings: None,
                http: None,
                socket: None,
                uploads: Vec::new(),
                files: BTreeMap::new(),
                address: None,
                folders: None,
            },
            needs: None,
            off_text: absent::usual_text(),
            wanted: true,
        }
    }
}

pub(super) struct Handlers<P: 'static, M: Mode<P>> {
    pub(super) settings: Option<(Show<P, M>, Save<P, M>)>,
    pub(super) http: Option<Http<P, M>>,
    pub(super) socket: Option<OnSocket<P, M>>,
    pub(super) uploads: Vec<(String, Upload<P, M>)>,
    pub(super) files: BTreeMap<String, Asset>,
    pub(super) address: Option<ServeAt<P, M>>,
    pub(super) folders: Option<Folders<P, M>>,
}

/// What a plugin is about to offer. Nothing happens until [`Web::register`].
#[must_use = "the plugin is connected only once `register` is called"]
pub struct Web<'l, P: 'static, M: Mode<P> = Serialized> {
    load: &'l mut Load<P, M>,
    id: String,
    manifest: Manifest,
    handlers: Handlers<P, M>,
    /// The oldest Soul2Web that does all of it, when the plugin names it.
    needs: Option<String>,
    off_text: Label,
    wanted: bool,
}

impl<P: 'static, M: Mode<P>> std::fmt::Debug for Web<'_, P, M> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Web({})", self.id)
    }
}

impl<P: Send + 'static, M: Again<P>> Web<'_, P, M> {
    pub fn description(mut self, text: impl Into<Label>) -> Self {
        self.manifest.description = text.into();
        self
    }

    /// The permission a user needs for this plugin, registered for operators. Without one it is
    /// `soul2web.admin`.
    pub fn permission(mut self, node: &str) -> Self {
        node.clone_into(&mut self.manifest.permission);
        self
    }

    /// Level 1: a settings form. `show` describes it with the current values; `save` gets what
    /// changed, already checked against the fields.
    pub fn settings(
        mut self,
        show: impl Fn(M::This<'_>, &Ctx<'_>, &User) -> Settings + Send + Sync + 'static,
        save: impl Fn(M::This<'_>, &Ctx<'_>, &User, &Values) -> Result<Saved> + Send + Sync + 'static,
    ) -> Self {
        self.handlers.settings = Some((Box::new(show), Box::new(save)));
        self
    }

    /// Level 2: a file below `/p/<id>`, such as `("/index.html", include_bytes!(..))`.
    pub fn file(mut self, path: &str, bytes: &'static [u8]) -> Self {
        let path = format!("/{}", path.trim_start_matches('/'));
        self.handlers.files.insert(path, Asset::new(bytes));
        self
    }

    /// Level 3: every request below `/p/<id>` that no file answers.
    pub fn http(
        mut self,
        handler: impl Fn(M::This<'_>, &Ctx<'_>, &Request) -> Result<Response> + Send + Sync + 'static,
    ) -> Self {
        self.handlers.http = Some(Box::new(handler));
        self
    }

    /// Takes uploads below `prefix` piece by piece (up to 512 KiB each) instead of as one
    /// body. A response ends the upload early.
    pub fn upload(
        mut self,
        prefix: &str,
        handler: impl Fn(M::This<'_>, &Ctx<'_>, &Request, Piece<'_>) -> Result<Option<Response>>
        + Send
        + Sync
        + 'static,
    ) -> Self {
        self.manifest.uploads.push(prefix.to_owned());
        self.handlers
            .uploads
            .push((prefix.to_owned(), Box::new(handler)));
        self
    }

    /// What happens on WebSockets that [`Response::websocket`] accepted.
    pub fn socket(
        mut self,
        handler: impl Fn(M::This<'_>, &Ctx<'_>, &Socket, SocketEvent<'_>) -> Result<()>
        + Send
        + Sync
        + 'static,
    ) -> Self {
        self.handlers.socket = Some(Box::new(handler));
        self
    }

    /// An address of its own for the web app, such as from the plugin's config. There the app
    /// lies at `/`, it is public and it stays below `/p/<id>/` too. `None`: no address of its
    /// own. Asked again after [`refresh`](crate::refresh). The server's owner can move or close
    /// it in Soul2Web's config.
    pub fn address(
        mut self,
        address: impl Fn(M::This<'_>, &Ctx<'_>) -> Option<Address> + Send + Sync + 'static,
    ) -> Self {
        self.handlers.address = Some(Box::new(address));
        self
    }

    /// Folders and files Soul2Web serves itself, so that they cost no call into the plugin.
    /// They need the same login as the pages, and none on an address of its own. Asked again
    /// after [`refresh`](crate::refresh).
    pub fn folders(
        mut self,
        folders: impl Fn(M::This<'_>, &Ctx<'_>) -> Vec<Folder> + Send + Sync + 'static,
    ) -> Self {
        self.handlers.folders = Some(Box::new(folders));
        self
    }

    /// The oldest Soul2Web this plugin needs, such as `0.2.0`, for the warning on a server with
    /// an older one. Without it: `0.2.0` with [`Web::address`] or [`Web::folders`], else any.
    pub fn needs_soul2web(mut self, version: &str) -> Self {
        self.needs = Some(version.to_owned());
        self
    }

    /// What [`send_link`](crate::send_link) tells a player on a server without Soul2Web, instead
    /// of the usual sentence.
    pub fn text_without_soul2web(mut self, text: impl Into<Label>) -> Self {
        self.off_text = text.into();
        self
    }

    /// Whether the plugin's own config has its web interface switched on; on by default. See
    /// [`set_wanted`](crate::set_wanted), which says it again after a reload.
    pub fn wanted(mut self, wanted: bool) -> Self {
        self.wanted = wanted;
        self
    }

    /// Shows an "Open" button for `/p/<id>/` (implied by a file `/index.html`).
    pub fn page(mut self) -> Self {
        self.manifest.page = true;
        self
    }

    /// Lets this path work without a login; ending in `/` it covers everything below.
    pub fn public(mut self, path: &str) -> Self {
        self.manifest.public.push(path.to_owned());
        self
    }

    /// The most bytes of a request body (default 1 MiB); Soul2Web's own limit still counts.
    pub fn max_body(mut self, bytes: u64) -> Self {
        self.manifest.max_body = bytes;
        self
    }

    /// How many calls Soul2Web may make at once (default 4, at most 32).
    pub fn concurrency(mut self, calls: u32) -> Self {
        self.manifest.concurrency = calls;
        self
    }

    /// Offers everything to Soul2Web. Call it in `load`.
    ///
    /// # Errors
    /// What the server answers, such as for an id that is not the plugin's.
    pub fn register(self) -> Result<()> {
        let Web {
            load,
            id,
            mut manifest,
            handlers,
            needs,
            off_text,
            wanted,
        } = self;
        let address = handlers.address.is_some();
        let newer = address || handlers.folders.is_some();
        let needs = needs.unwrap_or_else(|| if newer { "0.2.0" } else { "0.1.0" }.to_owned());
        manifest.settings = handlers.settings.is_some();
        manifest.page |= handlers.files.contains_key("/index.html");
        manifest.web = handlers.http.is_some()
            || !handlers.files.is_empty()
            || !handlers.uploads.is_empty()
            || handlers.folders.is_some();
        if !manifest.permission.is_empty() {
            load.permission(&manifest.permission, PermissionDefault::Op)?;
        }
        let shared = Arc::new(Shared {
            manifest,
            handlers,
            store: Mutex::new(Store::default()),
        });
        let name = format!("{id}{PLUGIN_SUFFIX}");
        let mut offer = load.offer(&name, VERSION);
        // Every function is restricted and answers Soul2Web only: it names the logged-in user.
        macro_rules! offer {
            ($($name:expr => $method:ident),*) => {$(
                let this_shared = Arc::clone(&shared);
                offer = offer.restricted($name, move |this, ctx, call| {
                    only_soul2web(call)?;
                    this_shared.$method(this, ctx, call.data())
                });
            )*};
        }
        offer!(
            function::DESCRIBE => describe,
            function::SETTINGS => settings,
            function::SAVE => save,
            function::HTTP => http,
            function::BODY => body,
            function::READ => read,
            function::CLOSED => closed,
            function::SOCKET => socket
        );
        offer.register()?;
        // The plugin works without this notice.
        if let Err(e) = absent::watch(&id, &off_text, needs, wanted, address) {
            warn!("a missing Soul2Web will not be reported: {e}");
        }
        Ok(())
    }
}
