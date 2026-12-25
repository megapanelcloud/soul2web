//! What the commands, the offered functions and the web server share.

use std::collections::HashSet;
use std::net::IpAddr;
use std::sync::atomic::{AtomicU16, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use soul2web_api::protocol::{PLUGIN_SUFFIX, VERSION};
use soulshale_plugin::calls::apis;
use soulshale_plugin::{OfflinePlayer, Player, Uuid, plugins, warn};
use tokio::runtime::Handle;
use tokio::sync::Semaphore;

use crate::apps::Apps;
use crate::config::Config;
use crate::game;
use crate::live::Hub;
use crate::logic::access::{Left, Memory, Now};
use crate::logic::auth::{Auth, Lifetime, Who};
use crate::logic::exposure::{Plain, plain_http};
use crate::logic::net::{ProxyWarnings, host_of};
use crate::logic::places::{Place, Places};
use crate::logic::rate::Rates;
use crate::plugins::{Directory, Offered};

/// May log in.
pub const USE: &str = "soul2web.use";
/// Sees every plugin that names no permission of its own, and everybody's sessions.
pub const ADMIN: &str = "soul2web.admin";
/// Where the web interface is on the Minecraft port.
pub const GAME_PORT_PATH: &str = "/web";
/// Login attempts of one address per second.
const LOGINS_PER_SECOND: u32 = 1;
/// Files of plugins' folders read at once below `/p/`.
const READS: usize = 32;

pub struct Core {
    pub config: Config,
    pub directory: Directory,
    pub hub: Arc<Hub>,
    pub apps: Apps,
    pub reads: Arc<Semaphore>,
    auth: Mutex<Auth>,
    memory: Mutex<Memory>,
    pub rates: Mutex<Rates>,
    pub logins: Mutex<Rates>,
    pub proxy_warnings: ProxyWarnings,
    /// Uploads on their way into a plugin, which may outlast their connection.
    uploads: Arc<Places>,
    /// The port that is listened on; 0 without one.
    port: AtomicU16,
    minecraft_port: u16,
    /// The web server's threads, while it runs.
    runtime: Mutex<Option<Handle>>,
}

fn has_permission(uuid: u128, node: &str) -> bool {
    Player::new(Uuid::from_u128(uuid))
        .has_permission(node)
        .unwrap_or(false)
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Core {
    pub fn new(config: Config) -> Core {
        let rates = Rates::new(config.limits.requests_per_second);
        Core {
            config,
            directory: Directory::default(),
            hub: Arc::new(Hub::default()),
            apps: Apps::default(),
            reads: Arc::new(Semaphore::new(READS)),
            auth: Mutex::new(Auth::default()),
            memory: Mutex::new(Memory::default()),
            rates: Mutex::new(rates),
            uploads: Arc::default(),
            logins: Mutex::new(Rates::new(LOGINS_PER_SECOND)),
            proxy_warnings: ProxyWarnings::default(),
            port: AtomicU16::new(0),
            minecraft_port: crate::storage::minecraft_port(),
            runtime: Mutex::new(None),
        }
    }

    pub fn auth(&self) -> MutexGuard<'_, Auth> {
        locked(&self.auth)
    }

    pub fn life(&self) -> Lifetime {
        Lifetime {
            idle: Duration::from_secs(self.config.session_hours * 3600),
            at_most: Duration::from_secs(7 * 24 * 3600),
        }
    }

    pub fn set_port(&self, port: u16) {
        self.port.store(port, Ordering::Relaxed);
    }

    pub fn port(&self) -> u16 {
        self.port.load(Ordering::Relaxed)
    }

    pub fn sessions(&self) -> usize {
        self.auth()
            .sessions(None, Instant::now(), self.life())
            .len()
    }

    /// How many of one kind an address may have at once. A trusted proxy stands for many
    /// clients; only the total counts for it.
    pub fn per_address(&self, address: IpAddr) -> usize {
        if self
            .config
            .trusted_proxies
            .iter()
            .any(|n| n.contains(address))
        {
            usize::MAX
        } else {
            self.config.limits.connections_per_address
        }
    }

    /// Room for one more upload, within the limits of connections.
    pub fn upload_place(&self, client: IpAddr) -> Option<Place> {
        let all = self.config.limits.connections;
        Places::take(&self.uploads, client, all, self.per_address(client))
    }

    /// How long access lasts after a player left the game.
    fn away(&self) -> Duration {
        Duration::from_secs(self.config.away_minutes * 60)
    }

    /// Whether a user has a permission now. The console has every one.
    pub fn allowed(&self, who: &Who, node: &str) -> bool {
        let Some(uuid) = who.uuid else {
            return true;
        };
        let offline = OfflinePlayer::of(Uuid::from_u128(uuid));
        if offline.is_banned().unwrap_or(true) {
            return false;
        }
        let server = Now {
            online: matches!(offline.online(), Ok(Some(_))),
            permitted: has_permission(uuid, node),
            operator: offline.is_op().unwrap_or(false),
            refused: self.refused(uuid),
        };
        locked(&self.memory).decide(uuid, node, server, Instant::now(), self.away())
    }

    /// Whether a player who left would no longer be let back in.
    fn refused(&self, uuid: u128) -> bool {
        // Not held while the server is asked.
        let left = locked(&self.memory).address(uuid);
        left.is_some_and(|address| game::refused(uuid, address))
    }

    /// Whether a login is still there and may use what `node` guards.
    pub fn holds(&self, secret: &str, node: &str) -> bool {
        let life = self.life();
        let session = self.auth().session(secret, Instant::now(), life, false);
        session.is_some_and(|s| self.may_see(&s.who, node))
    }

    /// Whether a user may use the web interface, and the plugin whose node this is.
    pub fn may_see(&self, who: &Who, node: &str) -> bool {
        let node = if node.is_empty() { ADMIN } else { node };
        self.allowed(who, USE) && self.allowed(who, node)
    }

    /// Whether a user's sessions rest only because the player left the game too long ago.
    pub fn resting(&self, who: &Who) -> bool {
        who.uuid.is_some_and(|uuid| {
            let offline = OfflinePlayer::of(Uuid::from_u128(uuid));
            !offline.is_banned().unwrap_or(true)
                && matches!(offline.online(), Ok(None))
                && !self.refused(uuid)
                && locked(&self.memory).lapsed(uuid, Instant::now(), self.away())
        })
    }

    /// Asks every permission of a player who is about to leave and has a session or an open
    /// link: only what is answered with yes now holds while they are away.
    pub fn leave(&self, uuid: u128) {
        let now = Instant::now();
        let web_user = self.auth().has_access(uuid, now, self.life());
        if !web_user {
            return;
        }
        let mut nodes = HashSet::from([USE.to_owned(), ADMIN.to_owned()]);
        nodes.extend(
            self.directory
                .all()
                .iter()
                .filter_map(|p| p.permission())
                .filter(|node| !node.is_empty()),
        );
        nodes.retain(|node| has_permission(uuid, node));
        let left = Left {
            at: now,
            operator: OfflinePlayer::of(Uuid::from_u128(uuid))
                .is_op()
                .unwrap_or(false),
            granted: nodes,
            address: game::address(Uuid::from_u128(uuid)),
        };
        locked(&self.memory).leave(uuid, left, self.away());
    }

    /// A player is in the game again.
    pub fn join(&self, uuid: u128) {
        locked(&self.memory).join(uuid);
    }

    /// The web server's threads, to ask plugins from; `None` once it stops.
    pub fn set_runtime(&self, runtime: Option<Handle>) {
        *locked(&self.runtime) = runtime;
    }

    /// Asks the plugins that have not said yet what they offer, without waiting: their
    /// permissions have to be known when a player leaves.
    pub fn describe_all(&self) {
        let Some(runtime) = locked(&self.runtime).clone() else {
            return;
        };
        let wait = Duration::from_secs(self.config.limits.call_timeout_seconds);
        for plugin in self.directory.all() {
            runtime.spawn(async move { plugin.manifest(wait).await });
        }
    }

    /// Looks what the plugins offer now. `added` names one that offered anew.
    pub fn refresh(&self, added: Option<&str>) {
        let listed = match apis() {
            Ok(listed) => listed,
            Err(e) => return warn!("the plugins' functions cannot be listed: {e}"),
        };
        let versions = plugins().unwrap_or_default();
        let offered = listed
            .into_iter()
            .filter(|api| api.version.0 == VERSION.0)
            .filter_map(|api| {
                let id = api.name.strip_suffix(PLUGIN_SUFFIX)?;
                (id == api.plugin).then(|| Offered {
                    id: id.to_owned(),
                    kind: api.kind,
                    version: versions
                        .iter()
                        .find(|(plugin, _)| plugin == id)
                        .map(|(_, version)| version.clone())
                        .unwrap_or_default(),
                })
            })
            .collect();
        self.directory.replace(offered, added);
        self.describe_all();
    }

    /// Whether a plugin's pages and routes may be served; settings forms always are.
    pub fn trusted(&self, id: &str, sandboxed: bool) -> bool {
        !sandboxed || self.config.trusted_plugins.iter().any(|t| t == id)
    }

    /// The address of the web interface, without a trailing slash. `joined` is the host and
    /// port a player connected to.
    pub fn url(&self, joined: Option<&str>) -> String {
        if let Some(public) = &self.config.public {
            return public.url();
        }
        let joined = joined.filter(|j| !j.is_empty());
        let port = self.port();
        let exposed = !matches!(
            self.config.bind.as_str(),
            "" | "127.0.0.1" | "::1" | "localhost"
        );
        if self.config.game_port && !exposed {
            let at = joined.map_or_else(
                || format!("localhost:{}", self.minecraft_port),
                str::to_owned,
            );
            return format!("http://{at}{GAME_PORT_PATH}");
        }
        let host = match self.config.bind.as_str() {
            "" | "0.0.0.0" | "::" => joined.map_or("localhost", host_of).to_owned(),
            bind if bind.contains(':') => format!("[{bind}]"),
            bind => bind.to_owned(),
        };
        format!("http://{host}:{port}")
    }

    /// A one-time link for a user that opens `path`. With `editor`, a plugin and the command
    /// that asked, it is for that plugin only.
    pub fn link(
        &self,
        who: Who,
        path: &str,
        editor: Option<(&str, &str)>,
        joined: Option<&str>,
    ) -> Option<String> {
        let valid = Duration::from_secs(self.config.link_minutes * 60);
        let plugin = editor.map(|(plugin, _)| plugin);
        let token = self.auth().link(who, path, plugin, Instant::now(), valid)?;
        if let Some((_, command)) = editor {
            self.auth().name_command(&token, command);
        }
        self.describe_all();
        let root = self.url(joined);
        Some(match plugin {
            Some(plugin) => format!("{root}/editor/{plugin}/#login={token}"),
            None => format!("{root}/#login={token}"),
        })
    }

    /// Where the web interface can be used without HTTPS from another machine.
    pub fn plain_http(&self) -> Plain {
        let https = self.config.public.as_ref().is_some_and(|p| p.secure);
        plain_http(https, &self.config.bind, self.config.game_port)
    }
}
