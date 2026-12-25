//! What the plugin asks about players.

use soulshale_plugin::{Player, Uuid};

use crate::core::Core;
use crate::logic::auth::Who;
use crate::messages;

/// The host and port a player connected to (`mc.example.com:25565`), if the client said one.
pub fn joined_through(player: Uuid) -> Option<String> {
    let mut joined = None;
    let read = Player::new(player).client(|info| {
        // SAFETY: the host's string is valid while the record is, which is this call.
        #[allow(unsafe_code)]
        let host = unsafe { info.virtual_host.to_str() };
        // Only what can stand in a URL; a client may send anything.
        let plain = |c: char| c.is_ascii_alphanumeric() || "-._:[]".contains(c);
        joined = host
            .filter(|h| !h.is_empty() && h.len() <= 260 && h.chars().all(plain))
            .map(str::to_owned);
    });
    read.ok().and(joined)
}

/// Sends a player a link that logs them in and opens `path`; `false` when they may not use the
/// web interface.
pub fn send_link(core: &Core, player: Uuid, path: &str, message: &str) -> bool {
    let who = Who {
        uuid: Some(player.to_u128()),
        name: Player::new(player).name().unwrap_or_default(),
    };
    if who.name.is_empty() || !core.allowed(&who, crate::core::USE) {
        return false;
    }
    let joined = joined_through(player);
    let Some(url) = core.link(who, path, None, joined.as_deref()) else {
        return false;
    };
    let sent = messages::link(player, message, &[], &url, core.config.link_minutes);
    if sent && core.exposed_without_https() {
        messages::say(Some(player), messages::PLAIN, "link.insecure", &[]);
    }
    sent
}
