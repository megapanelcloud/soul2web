//! The addresses of their own that plugins ask for: opened, changed and closed as the plugins
//! and their wishes come and go.

mod route;
mod site;

use std::collections::{BTreeMap, HashMap};
use std::net::{SocketAddr, TcpListener};
use std::sync::Arc;
use std::time::Duration;

use soul2web_api::protocol::{Address, Manifest};
use soulshale_plugin::{info, warn};
use tokio::runtime::Handle;
use tokio::sync::watch;
use tokio::task::JoinHandle;

pub use route::handle;
pub use site::Site;

use super::conn;
use super::router::Front;
use crate::apps::Status;
use crate::core::Core;
use crate::logic::apps::{Wanted, shares_anew, wanted};
use crate::logic::net::PublicUrl;
use crate::logic::net::{canonical, is_public};
use crate::plugins::Connected;

/// How often the plugins' wishes are looked at, and a port that was taken is tried again.
const EVERY: Duration = Duration::from_millis(500);
/// How long closing waits for a listener to be gone.
const CLOSING: Duration = Duration::from_secs(1);

async fn accept(
    core: Arc<Core>,
    site: Arc<Site>,
    listener: TcpListener,
    mut stop: watch::Receiver<bool>,
) {
    let listener = match tokio::net::TcpListener::from_std(listener) {
        Ok(listener) => listener,
        Err(e) => return warn!("{}: its web app cannot listen: {e}", site.plugin),
    };
    loop {
        let accepted = tokio::select! {
            accepted = listener.accept() => accepted,
            _ = stop.changed() => return,
        };
        let Ok((stream, peer)) = accepted else {
            // Out of file handles, for example: do not spin.
            tokio::time::sleep(Duration::from_millis(100)).await;
            continue;
        };
        let address = canonical(peer.ip());
        let proxies = &core.config.trusted_proxies;
        let trusted = proxies.iter().any(|n| n.contains(address));
        let Some(place) = site.connection_place(address, trusted) else {
            continue;
        };
        let _ = stream.set_nodelay(true);
        tokio::spawn(conn::serve(
            Arc::clone(&core),
            stream,
            address,
            Front::App(Arc::clone(&site)),
            Some(place),
            stop.clone(),
        ));
    }
}

struct Open {
    site: Arc<Site>,
    socket: SocketAddr,
    stop: watch::Sender<bool>,
    listening: JoinHandle<()>,
}

/// A permission says that not everything is for everybody, but an own address asks for none.
fn warn_everything_public(plugin: &str, manifest: &Manifest, wanted: &Wanted) {
    if wanted.only.is_empty() && !manifest.permission.is_empty() {
        warn!(
            "{plugin}: its web app has an address of its own without `only`, so every path it \
             answers is public there, also what needs {} below /p/{plugin}/",
            manifest.permission
        );
    }
}

struct Manager {
    core: Arc<Core>,
    /// The threads the addresses are served on.
    runtime: Handle,
    open: HashMap<String, Open>,
}

impl Manager {
    /// Stops listening and ends the connections of an address.
    async fn close(&mut self, plugin: &str) {
        let Some(open) = self.open.remove(plugin) else {
            return;
        };
        let _ = open.stop.send(true);
        // The port is free once the listener is gone.
        let _ = tokio::time::timeout(CLOSING, open.listening).await;
        self.core.apps.serving(plugin, None);
        self.core.hub.close_own(plugin);
    }

    fn note(&self, plugin: &str, status: Option<Status>) {
        let line = status.as_ref().map(|s| {
            let listening = s.open().then(|| format!("web app at {}", s.url));
            (s.open(), listening.unwrap_or_else(|| s.problem.clone()))
        });
        if !self.core.apps.set(plugin, status) {
            return;
        }
        match line {
            Some((true, line)) => info!("{plugin}: {line}"),
            Some((false, why)) => warn!("{plugin}: its web app is not open: {why}"),
            None => info!("{plugin}: its web app is closed"),
        }
    }

    /// Why a port cannot be had.
    fn taken(&self, plugin: &str, socket: SocketAddr, error: &std::io::Error) -> String {
        if socket.port() == self.core.port() {
            return format!("port {} is Soul2Web's own", socket.port());
        }
        let other = self
            .open
            .iter()
            .find(|(id, open)| id.as_str() != plugin && open.socket.port() == socket.port());
        match other {
            Some((id, _)) => format!("port {} is used by the web app of {id}", socket.port()),
            None => format!("cannot listen on {socket} ({error}); it is tried again"),
        }
    }

    fn listen(&self, plugin: &str, wanted: Wanted) -> Result<Open, String> {
        let socket = wanted.socket;
        let listener = TcpListener::bind(socket)
            .and_then(|l| l.set_nonblocking(true).map(|()| l))
            .map_err(|e| self.taken(plugin, socket, &e))?;
        let site = Arc::new(Site::new(plugin, wanted));
        let (stop, stopping) = watch::channel(false);
        let listening = self.runtime.spawn(accept(
            Arc::clone(&self.core),
            Arc::clone(&site),
            listener,
            stopping,
        ));
        Ok(Open {
            site,
            socket,
            stop,
            listening,
        })
    }

    /// What is to be open for a plugin, or why nothing.
    fn wish(&self, plugin: &Connected, address: &Address) -> Result<Wanted, String> {
        let config = &self.core.config;
        if !config.own_addresses {
            return Err("own addresses are switched off (config.toml, own-addresses)".to_owned());
        }
        if !self.core.trusted(&plugin.id, plugin.sandboxed) {
            return Err("this sandboxed plugin is not trusted (config.toml, trusted)".to_owned());
        }
        wanted(address, config.addresses.get(&plugin.id))?
            .ok_or_else(|| "switched off in Soul2Web's config.toml".to_owned())
    }

    /// Whether the app would share an origin with Soul2Web, so that its pages could act there.
    fn warn_shared_origin(&self, plugin: &str, before: Option<&PublicUrl>, wanted: &Wanted) {
        let soul2web = self.core.config.public.as_ref();
        if shares_anew(soul2web, before, wanted.public.as_ref()) {
            warn!(
                "{plugin}: its web app has the same host and port as Soul2Web, so its pages can \
                 act in Soul2Web for whoever is logged in. Give it its own host name or port"
            );
        }
    }

    async fn apply(&mut self, plugin: &Connected, manifest: &Manifest) {
        let id = &plugin.id;
        let Some(address) = &manifest.address else {
            self.close(id).await;
            self.note(id, None);
            return;
        };
        let start = match address.only.first() {
            Some(first) if !is_public("/", &address.only) => first.clone(),
            _ => "/".to_owned(),
        };
        let refused = |why: String| Status {
            url: address.public_url.trim_end_matches('/').to_owned(),
            start: start.clone(),
            port: address.port,
            public: !address.public_url.is_empty(),
            problem: why,
        };
        let wanted = match self.wish(plugin, address) {
            Ok(wanted) => wanted,
            Err(why) => {
                self.close(id).await;
                return self.note(id, Some(refused(why)));
            }
        };
        let status = Status {
            url: wanted.url(),
            start,
            port: wanted.socket.port(),
            public: wanted.public.is_some(),
            problem: String::new(),
        };
        if let Some(open) = self.open.get(id)
            && open.socket == wanted.socket
            && !open.listening.is_finished()
        {
            let rules = open.site.rules();
            // Only its public address may have moved, to Soul2Web's own.
            self.warn_shared_origin(id, rules.public.as_ref(), &wanted);
            let narrowed = !rules.only.is_empty();
            let opens_all = narrowed && wanted.only.is_empty();
            if opens_all {
                warn_everything_public(id, manifest, &wanted);
            }
            if open.site.update(wanted) {
                self.core.hub.close_own(id);
            }
            return self.note(id, Some(status));
        }
        self.close(id).await;
        let new = self.core.apps.status(id).as_ref() != Some(&status);
        if new {
            self.warn_shared_origin(id, None, &wanted);
            warn_everything_public(id, manifest, &wanted);
        }
        match self.listen(id, wanted) {
            Ok(open) => {
                let serving = (open.socket, Arc::clone(&open.site.connections));
                self.core.apps.serving(id, Some(serving));
                self.open.insert(id.clone(), open);
                self.note(id, Some(status));
            }
            Err(why) => self.note(
                id,
                Some(Status {
                    problem: why,
                    ..status
                }),
            ),
        }
    }

    async fn reconcile(&mut self) {
        let plugins: BTreeMap<String, Arc<Connected>> = self
            .core
            .directory
            .all()
            .into_iter()
            .map(|p| (p.id.clone(), p))
            .collect();
        let gone: Vec<String> = self
            .open
            .keys()
            .filter(|id| !plugins.contains_key(*id))
            .cloned()
            .collect();
        for id in gone {
            self.close(&id).await;
        }
        for id in self.core.apps.plugins() {
            if !plugins.contains_key(&id) {
                self.note(&id, None);
            }
        }
        let wait = Duration::from_secs(self.core.config.limits.call_timeout_seconds);
        for plugin in plugins.values() {
            if plugin.wants_asking() {
                let asked = Arc::clone(plugin);
                tokio::spawn(async move { asked.manifest(wait).await });
            }
            // Until it is known again, what is open stays so.
            if let Some(manifest) = plugin.known() {
                self.apply(plugin, &manifest).await;
            }
        }
    }
}

/// Keeps the addresses as the plugins want them, until the server stops.
pub async fn manage(core: Arc<Core>, runtime: Handle, mut stop: watch::Receiver<bool>) {
    let mut manager = Manager {
        core,
        runtime,
        open: HashMap::new(),
    };
    loop {
        manager.reconcile().await;
        tokio::select! {
            () = tokio::time::sleep(EVERY) => {}
            _ = stop.changed() => break,
        }
    }
    let open: Vec<String> = manager.open.keys().cloned().collect();
    for plugin in open {
        manager.close(&plugin).await;
    }
}
