//! Editors: a one-time link, asked for by a command of a plugin, that opens that plugin alone.
//! The player or the console who ran the command is the login.

use soulshale_plugin::{Player, Uuid, info};

use crate::core::{Core, USE};
use crate::game;
use crate::logic::auth::Who;
use crate::logic::net::page_link;
use crate::messages;

/// Where a link leads: the settings form for an empty path, else a page of the plugin.
fn target(plugin: &str, path: &str) -> Option<String> {
    if path.is_empty() {
        Some("/".to_owned())
    } else {
        page_link(plugin, path)
    }
}

/// What a plugin is called, as far as it said.
pub fn title(core: &Core, plugin: &str) -> String {
    let title = core.directory.get(plugin).and_then(|p| p.title());
    title.unwrap_or_else(|| plugin.to_owned())
}

/// Whether a user may open the editor of a plugin. Every request asks again; this spares a
/// link that would lead nowhere.
fn may_open(core: &Core, who: &Who, plugin: &str) -> bool {
    core.directory.get(plugin).is_some_and(|connected| {
        connected
            .permission()
            .map_or_else(|| core.allowed(who, USE), |node| core.may_see(who, &node))
    })
}

/// Sends a player the link to their editor of a plugin; says why when there is none.
/// `editor` is the plugin and the command the player ran.
pub fn send(core: &Core, player: Uuid, editor: (&str, &str), path: &str) -> bool {
    let (plugin, _) = editor;
    let who = Who {
        uuid: Some(player.to_u128()),
        name: Player::new(player).name().unwrap_or_default(),
    };
    let name = title(core, plugin);
    let url = target(plugin, path)
        .filter(|_| !who.name.is_empty() && may_open(core, &who, plugin))
        .and_then(|path| {
            let joined = game::joined_through(player);
            core.link(who, &path, Some(editor), joined.as_deref())
        });
    let Some(url) = url else {
        messages::say(Some(player), messages::ERROR, "editor.failed", &[&name]);
        return false;
    };
    let minutes = core.config.link_minutes;
    let sent = messages::link(player, "editor.link", &[&name], &url, minutes);
    if sent && core.exposed_without_https() {
        messages::say(Some(player), messages::PLAIN, "link.insecure", &[]);
    }
    sent
}

/// The lines that hand the console a link.
pub fn console_lines(core: &Core, url: &str) -> Vec<String> {
    let minutes = core.config.link_minutes;
    let mut lines = vec![format!(
        "Open this link within {minutes} minutes; it works once: {url}"
    )];
    if core.exposed_without_https() {
        lines.push(
            "Warning: without HTTPS, others on the way can read this and take over the session."
                .to_owned(),
        );
    }
    lines
}

/// The console's link to its editor of a plugin, as the lines that answer its command; `None`
/// without one. Only `soul2web-api` asks for this, and only for a command the console itself
/// ran.
pub fn console(core: &Core, editor: (&str, &str), path: &str) -> Option<Vec<String>> {
    let (plugin, _) = editor;
    let who = Who {
        uuid: None,
        name: "Console".to_owned(),
    };
    let url = target(plugin, path)
        .filter(|_| core.directory.get(plugin).is_some())
        .and_then(|path| core.link(who, &path, Some(editor), None));
    url.map(|url| console_lines(core, &url))
}

/// Tells who asked for an editor that a browser opened it, with a button that ends it: it
/// may not have been them.
pub fn opened(core: &Core, who: &Who, plugin: &str, address: &str) {
    let Some(uuid) = who.uuid else {
        let name = title(core, plugin);
        info!(
            "the console's {name} editor was opened from {address}; end it with: web disconnect {plugin}"
        );
        return;
    };
    tell(core, uuid, false);
}

/// Says what a player has not heard of yet, once they are in the game and may use the web
/// interface, so that the button works; `late` when that is not the moment it happened.
pub fn tell(core: &Core, uuid: u128, late: bool) {
    if !core.auth().has_unheard(uuid) {
        return;
    }
    let player = Uuid::from_u128(uuid);
    let name = Player::new(player).name().unwrap_or_default();
    let who = Who {
        uuid: Some(uuid),
        name,
    };
    if who.name.is_empty() || !core.allowed(&who, USE) {
        return;
    }
    let opened = core.auth().take_unheard(uuid);
    for plugin in opened {
        messages::connected(player, &title(core, &plugin), &plugin, late);
    }
}
