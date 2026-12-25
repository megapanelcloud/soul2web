//! The files the plugin reads. It writes none: sessions live in memory only.

mod folder;

use std::path::Path;

pub use folder::{Opened, open_below};

/// The Minecraft port of the server, from its `server.properties`. The SDK does not say it.
pub fn minecraft_port() -> u16 {
    std::fs::read_to_string("server.properties")
        .ok()
        .and_then(|text| port_in(&text))
        .unwrap_or(25565)
}

fn port_in(properties: &str) -> Option<u16> {
    properties
        .lines()
        .find_map(|line| line.trim().strip_prefix("server-port="))
        .and_then(|port| port.trim().parse().ok())
}

/// The text of `config.toml` in the plugin's folder.
pub fn read_config(folder: &Path) -> std::io::Result<String> {
    std::fs::read_to_string(folder.join("config.toml"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_port_is_read_from_server_properties() {
        assert_eq!(
            port_in("motd=x\nserver-port=25751\nquery.port=1\n"),
            Some(25751)
        );
        assert_eq!(port_in("#server-port=1\n"), None);
        assert_eq!(port_in("server-port=abc\n"), None);
    }
}
