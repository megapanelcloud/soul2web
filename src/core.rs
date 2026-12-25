//! What the commands, the offered functions and the web server share.

use std::sync::atomic::{AtomicU16, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use soul2web_api::protocol::{PLUGIN_SUFFIX, VERSION};
use soulshale_plugin::calls::apis;
use soulshale_plugin::{OfflinePlayer, Player, Uuid, plugins, warn};

use crate::config::Config;
use crate::live::Hub;
use crate::logic::access::Memory;
use crate::logic::auth::{Auth, Lifetime, Who};
use crate::logic::net::host_of;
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

pub struct Core {
    pub config: Config,
    pub directory: Directory,
    pub hub: Arc<Hub>,
    auth: Mutex<Auth>,
    memory: Mutex<Memory>,
    pub rates: Mutex<Rates>,
    pub logins: Mutex<Rates>,
    /// The port that is listened on; 0 without one.
    port: AtomicU16,
    minecraft_port: u16,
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
            auth: Mutex::new(Auth::default()),
            memory: Mutex::new(Memory::default()),
            rates: Mutex::new(rates),
            logins: Mutex::new(Rates::new(LOGINS_PER_SECOND)),
            port: AtomicU16::new(0),
            minecraft_port: crate::storage::minecraft_port(),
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

    /// Whether a user has a permission now. The console has every one.
    pub fn allowed(&self, who: &Who, node: &str) -> bool {
        let Some(uuid) = who.uuid else {
            return true;
        };
        let offline = OfflinePlayer::of(Uuid::from_u128(uuid));
        if offline.is_banned().unwrap_or(true) {
            return false;
        }
        let online = matches!(offline.online(), Ok(Some(_)));
        let answer = Player::new(Uuid::from_u128(uuid))
            .has_permission(node)
            .unwrap_or(false);
        locked(&self.memory).decide(uuid, node, online, answer)
    }

    /// Whether a user may use the web interface, and the plugin whose node this is.
    pub fn may_see(&self, who: &Who, node: &str) -> bool {
        let node = if node.is_empty() { ADMIN } else { node };
        self.allowed(who, USE) && self.allowed(who, node)
    }

    /// Asks every node of a player who is about to leave, to know the "no" while away.
    pub fn remember(&self, uuid: u128) {
        let life = self.life();
        let who = self
            .auth()
            .sessions(None, Instant::now(), life)
            .into_iter()
            .find(|s| s.who.uuid == Some(uuid))
            .map(|s| s.who);
        let Some(who) = who else { return };
        for node in [USE, ADMIN] {
            self.allowed(&who, node);
        }
        for plugin in self.directory.all() {
            if let Some(manifest) = plugin.known() {
                self.may_see(&who, &manifest.permission);
            }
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

    /// A one-time link for a user that opens `path`.
    pub fn link(&self, who: Who, path: &str, joined: Option<&str>) -> Option<String> {
        let valid = Duration::from_secs(self.config.link_minutes * 60);
        let token = self.auth().link(who, path, Instant::now(), valid)?;
        Some(format!("{}/#login={token}", self.url(joined)))
    }

    /// Whether links go over plain HTTP to another machine.
    pub fn exposed_without_https(&self) -> bool {
        let secure = self.config.public.as_ref().is_some_and(|p| p.secure);
        let local = matches!(
            self.config.bind.as_str(),
            "" | "127.0.0.1" | "::1" | "localhost"
        );
        !secure && (!local || self.config.game_port)
    }
}
