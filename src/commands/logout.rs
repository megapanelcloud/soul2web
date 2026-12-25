//! `/web logout`: ends sessions, one's own or, for admins, anybody's.

use soulshale_plugin::{Invocation, OfflinePlayer, Result, Sender, SuggestRequest, Uuid};

use crate::core::Core;
use crate::{editor, messages};

fn sender(inv: &Invocation<'_>) -> Option<Uuid> {
    match inv.sender() {
        Sender::Player(uuid) => Some(uuid),
        _ => None,
    }
}

fn said(to: Option<Uuid>, ended: usize) -> Result<i32> {
    messages::say(to, messages::PLAIN, "logout.done", &[&ended.to_string()]);
    Ok(i32::try_from(ended).unwrap_or(i32::MAX))
}

pub fn own(core: &Core, inv: &Invocation<'_>) -> Result<i32> {
    let sender = sender(inv);
    let ended = core.auth().revoke_user(sender.map(Uuid::to_u128));
    said(sender, ended)
}

pub fn all(core: &Core, inv: &Invocation<'_>) -> Result<i32> {
    let ended = core.auth().revoke_all();
    core.hub.close_all();
    said(sender(inv), ended)
}

/// `/web disconnect <plugin>`: ends the sender's editor of a plugin, what the button of the
/// message about a connected editor does.
pub fn disconnect(core: &Core, inv: &Invocation<'_>) -> Result<i32> {
    let to = sender(inv);
    let plugin = inv.string("plugin").unwrap_or_default();
    let ended = core.auth().revoke_editor(to.map(Uuid::to_u128), plugin);
    let key = if ended > 0 {
        "editor.disconnected"
    } else {
        "editor.none"
    };
    let name = editor::title(core, plugin);
    messages::say(to, messages::PLAIN, key, &[&name]);
    Ok(i32::from(ended > 0))
}

/// The plugins the sender has an editor of.
pub fn editors(core: &Core, request: &SuggestRequest<'_>) -> Result<Vec<String>> {
    let uuid = match request.sender() {
        Sender::Player(uuid) => Some(uuid.to_u128()),
        _ => None,
    };
    let mut plugins = core.auth().editors(uuid);
    plugins.retain(|id| id.starts_with(request.remaining()));
    Ok(plugins)
}

/// The names of those who are logged in.
pub fn names(core: &Core, request: &SuggestRequest<'_>) -> Result<Vec<String>> {
    let typed = request.remaining().to_ascii_lowercase();
    let mut names: Vec<String> = core
        .auth()
        .sessions(None, std::time::Instant::now(), core.life())
        .into_iter()
        .filter(|s| s.who.uuid.is_some())
        .map(|s| s.who.name)
        .filter(|n| n.to_ascii_lowercase().starts_with(&typed))
        .collect();
    names.sort();
    names.dedup();
    Ok(names)
}

pub fn player(core: &Core, inv: &Invocation<'_>) -> Result<i32> {
    let to = sender(inv);
    let name = inv.string("player").unwrap_or_default();
    let logged_in = core
        .auth()
        .sessions(None, std::time::Instant::now(), core.life())
        .into_iter()
        .find(|s| s.who.uuid.is_some() && s.who.name.eq_ignore_ascii_case(name))
        .and_then(|s| s.who.uuid);
    let uuid = match logged_in {
        Some(uuid) => Some(uuid),
        None => OfflinePlayer::find(name)
            .ok()
            .map(|(player, _)| player.uuid.to_u128()),
    };
    let Some(uuid) = uuid else {
        messages::say(to, messages::ERROR, "logout.unknown", &[name]);
        return Ok(0);
    };
    said(to, core.auth().revoke_user(Some(uuid)))
}
