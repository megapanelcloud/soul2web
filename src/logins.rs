//! News of logins: every one is logged, and a player hears of theirs, with a button that ends
//! it, as it may not have been them.

use soulshale_plugin::{Player, Uuid, info};

use crate::core::{Core, USE};
use crate::editor::title;
use crate::logic::auth::Who;
use crate::logic::shown::shown;
use crate::messages;

/// A link was spent: by a browser at `address` that calls itself `agent`. With `editor`, the
/// login is for that plugin only.
pub fn opened(core: &Core, who: &Who, editor: Option<&str>, address: &str, agent: &str) {
    let agent = match agent {
        "" => "unknown browser".to_owned(),
        agent => shown(agent, 200),
    };
    let what = editor.map_or_else(
        || "web interface".to_owned(),
        |plugin| format!("{} editor", title(core, plugin)),
    );
    let Some(uuid) = who.uuid else {
        let end = editor.map_or_else(
            || "web logout".to_owned(),
            |plugin| format!("web disconnect {plugin}"),
        );
        info!(
            "the console's link to the {what} was opened from {address} ({agent}); end it with: {end}"
        );
        return;
    };
    let name = shown(&who.name, 32);
    info!("{name} signed in to the {what} from {address} ({agent})");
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
    let news = core.auth().take_unheard(uuid);
    for editor in news {
        match editor {
            Some(plugin) => messages::connected(player, &title(core, &plugin), &plugin, late),
            None => messages::signed_in(player, late),
        }
    }
}
