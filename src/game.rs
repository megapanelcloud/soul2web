//! What the plugin asks about players.

use std::net::{IpAddr, SocketAddr};
use std::time::{SystemTime, UNIX_EPOCH};

use soulshale_plugin::abi::server::access_list;
use soulshale_plugin::{OfflinePlayer, Player, Uuid, raw};

use crate::core::Core;
use crate::logic::auth::Who;
use crate::logic::bans;
use crate::logic::exposure::Plain;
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

/// The address of a player in the game, behind a forwarding proxy the forwarded one.
pub fn address(player: Uuid) -> Option<IpAddr> {
    let mut address = None;
    let read = Player::new(player).client(|info| {
        // SAFETY: the address's string is valid while the record is, which is this call.
        #[allow(unsafe_code)]
        let text = unsafe { info.address.to_str() };
        let parsed = text.and_then(|text| text.parse::<SocketAddr>().ok());
        address = parsed.map(|a| a.ip().to_canonical());
    });
    read.ok().and(address)
}

/// Whether an address is banned now. What cannot be asked counts as banned.
fn ip_banned(address: IpAddr) -> bool {
    let text = address.to_string();
    let listed = raw::server::access_get(access_list::IP_BAN, Uuid::NIL, &text);
    if !listed.unwrap_or(true) {
        return false;
    }
    // The list still holds bans that have run out, until somebody tries to join with one.
    let entries = raw::strings(|out| raw::server::ban_entries(access_list::IP_BAN, out));
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs());
    entries.map_or(true, |entries| bans::holds(&entries, address, now))
}

/// Whether the server would refuse a player who played from `address`: the whitelist is on
/// without them, or the address is banned.
pub fn refused(uuid: u128, address: Option<IpAddr>) -> bool {
    let offline = OfflinePlayer::of(Uuid::from_u128(uuid));
    // The server's answer is "yes" while the whitelist is off, and for operators.
    !offline.is_whitelisted().unwrap_or(false) || address.is_some_and(ip_banned)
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
    if sent && core.plain_http() == Plain::Links {
        messages::say(Some(player), messages::PLAIN, "link.insecure", &[]);
    }
    sent
}
