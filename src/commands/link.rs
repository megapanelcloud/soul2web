//! `/web`: a link that logs the sender in.

use std::sync::Arc;

use soulshale_plugin::{Invocation, Result, Sender, Text};

use crate::core::Core;
use crate::logic::auth::Who;
use crate::{editor, game, messages};

pub fn link(core: &Arc<Core>, inv: &Invocation<'_>) -> Result<i32> {
    match inv.sender() {
        // To the player's own chat, also when somebody else ran it with `execute as`.
        Sender::Player(player) => {
            if !game::send_link(core, player, "/", "link.ready") {
                messages::say(Some(player), messages::ERROR, "link.failed", &[]);
            }
        }
        Sender::Console => {
            let who = Who {
                uuid: None,
                name: "Console".to_owned(),
            };
            let Some(url) = core.link(who, "/", None, None) else {
                inv.reply(&Text::from("No link could be made."))?;
                return Ok(0);
            };
            for line in editor::console_lines(core, &url) {
                inv.reply(&Text::from(line))?;
            }
        }
        _ => inv.reply(&Text::from("Only players and the console can log in."))?,
    }
    Ok(1)
}
