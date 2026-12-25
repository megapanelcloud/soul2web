//! `config.toml`, read and checked once.

use std::collections::BTreeMap;

use serde::Deserialize;

use crate::logic::apps::Override;
use crate::logic::net::{Network, PublicUrl};

/// The file written on the first start.
pub const DEFAULT: &str = include_str!("../config.toml");

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
struct File {
    web: Web,
    login: Login,
    limits: Limits,
    plugins: Plugins,
    address: BTreeMap<String, toml::Table>,
}

#[derive(Debug, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
struct Web {
    bind: String,
    port: u16,
    public_url: String,
    trusted_proxies: Vec<String>,
    game_port: bool,
}

impl Default for Web {
    fn default() -> Web {
        Web {
            bind: "127.0.0.1".to_owned(),
            port: 7160,
            public_url: String::new(),
            trusted_proxies: Vec::new(),
            game_port: false,
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
struct Login {
    link_minutes: u64,
    session_hours: u64,
    away_minutes: u64,
}

impl Default for Login {
    fn default() -> Login {
        Login {
            link_minutes: 5,
            session_hours: 12,
            away_minutes: 60,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct Limits {
    pub connections: usize,
    pub connections_per_address: usize,
    pub requests_per_second: u32,
    pub max_upload_mb: u64,
    pub call_timeout_seconds: u64,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits {
            connections: 256,
            connections_per_address: 32,
            requests_per_second: 100,
            max_upload_mb: 64,
            call_timeout_seconds: 10,
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
struct Plugins {
    trusted: Vec<String>,
    own_addresses: bool,
    own_policy: Vec<String>,
}

impl Default for Plugins {
    fn default() -> Plugins {
        Plugins {
            trusted: Vec::new(),
            own_addresses: true,
            own_policy: Vec::new(),
        }
    }
}

#[derive(Debug)]
pub struct Config {
    /// Empty: no port of its own.
    pub bind: String,
    pub port: u16,
    pub public: Option<PublicUrl>,
    pub trusted_proxies: Vec<Network>,
    pub game_port: bool,
    pub link_minutes: u64,
    pub session_hours: u64,
    /// How long access lasts after a player left the game; 0: not at all.
    pub away_minutes: u64,
    pub limits: Limits,
    pub trusted_plugins: Vec<String>,
    /// Plugins whose own `Content-Security-Policy` alone counts.
    pub own_policy: Vec<String>,
    /// Whether plugins may open addresses of their own.
    pub own_addresses: bool,
    /// The owner's word about single plugins' addresses.
    pub addresses: BTreeMap<String, Override>,
}

impl Default for Config {
    fn default() -> Config {
        Config::read("").0
    }
}

impl Config {
    /// The settings, and what was wrong with them. A wrong value is replaced by a safe one.
    pub fn read(text: &str) -> (Config, Vec<String>) {
        let mut problems = Vec::new();
        let mut readable = true;
        let file: File = toml::from_str(text).unwrap_or_else(|e| {
            readable = false;
            // Only the reason: the line it quotes stays in the file.
            problems.push(format!(
                "config.toml is not read, defaults are used: {}",
                e.message()
            ));
            File::default()
        });
        let public = match file.web.public_url.trim() {
            "" => None,
            url => PublicUrl::parse(url).or_else(|| {
                problems.push("web.public-url is not an http or https URL; ignored".to_owned());
                None
            }),
        };
        let trusted_proxies = file
            .web
            .trusted_proxies
            .iter()
            .filter_map(|text| {
                Network::parse(text).or_else(|| {
                    problems.push(format!(
                        "web.trusted-proxies: {text:?} is no address or network; ignored"
                    ));
                    None
                })
            })
            .collect();
        let limits = file.limits;
        let config = Config {
            bind: file.web.bind.trim().to_owned(),
            port: file.web.port,
            public,
            trusted_proxies,
            game_port: file.web.game_port,
            link_minutes: file.login.link_minutes.clamp(1, 60),
            session_hours: file.login.session_hours.clamp(1, 24 * 7),
            away_minutes: file.login.away_minutes.min(7 * 24 * 60),
            limits: Limits {
                connections: limits.connections.clamp(8, 10_000),
                connections_per_address: limits.connections_per_address.clamp(4, 10_000),
                requests_per_second: limits.requests_per_second,
                max_upload_mb: limits.max_upload_mb.clamp(1, 4096),
                call_timeout_seconds: limits.call_timeout_seconds.clamp(1, 30),
            },
            trusted_plugins: file.plugins.trusted,
            own_policy: file.plugins.own_policy,
            // What the owner closed may stand in a file that cannot be read.
            own_addresses: file.plugins.own_addresses && readable,
            addresses: addresses(file.address, &mut problems),
        };
        (config, problems)
    }
}

/// The `[address.<plugin>]` tables. One that cannot be read closes that address: a typo must
/// not open what was meant to stay shut.
fn addresses(
    tables: BTreeMap<String, toml::Table>,
    problems: &mut Vec<String>,
) -> BTreeMap<String, Override> {
    let read = |(plugin, table): (String, toml::Table)| {
        let over = table.try_into().unwrap_or_else(|e: toml::de::Error| {
            problems.push(format!(
                "address.{plugin} is not read, the address stays closed: {}",
                e.message()
            ));
            Override {
                enabled: Some(false),
                ..Override::default()
            }
        });
        (plugin, over)
    };
    tables.into_iter().map(read).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_file_is_the_default() {
        let (config, problems) = Config::read(DEFAULT);
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!((config.bind.as_str(), config.port), ("127.0.0.1", 7160));
        assert!(!config.game_port && config.public.is_none());
        assert_eq!(config.limits.requests_per_second, 100);
        assert_eq!(config.away_minutes, 60);
    }

    #[test]
    fn wrong_values_are_named_and_replaced() {
        let (config, problems) = Config::read(
            "[web]\npublic-url = \"x\"\ntrusted-proxies = [\"all\"]\n[limits]\nconnections = 0",
        );
        assert_eq!(problems.len(), 2);
        assert!(config.public.is_none() && config.trusted_proxies.is_empty());
        assert_eq!(config.limits.connections, 8);
        let (_, problems) = Config::read("secret = \"hunter2");
        assert!(!problems[0].contains("hunter2"));
    }

    #[test]
    fn a_broken_file_opens_no_address_a_plugin_asks_for() {
        assert!(Config::default().own_addresses);
        assert!(
            !Config::read("[plugins]\nown-addresses = false")
                .0
                .own_addresses
        );
        assert!(!Config::read("broken =").0.own_addresses);
        let (config, problems) = Config::read(
            "[address.a]\nport = 9000\n[address.b]\nenable = false\n[address.c]\nenabled = false",
        );
        assert_eq!(problems.len(), 1);
        assert_eq!(config.addresses["a"].port, Some(9000));
        assert_eq!(config.addresses["b"].enabled, Some(false));
        assert_eq!(config.addresses["c"].enabled, Some(false));
    }
}
