//! A plugin's own `/<plugin> editor`: a one-time link that opens this plugin in the browser
//! and nothing else of Soul2Web. Whoever runs the command is the login.

use soulshale_plugin::calls::Data;
use soulshale_plugin::prelude::Result;
use soulshale_plugin::{ErrorCode, Invocation, Sender, Text};

use crate::absent;
use crate::live::call;
use crate::protocol::host_function;
use crate::protocol::read::{field, fields, list};

/// Answers a command such as `/shop editor`: the player who runs it, or the console, gets a
/// link that works once. It logs in with their rights, to this plugin only; their earlier
/// editor of this plugin ends. Require a permission on the command (`.requires(..)`).
///
/// `path` is empty for the settings form (or the page, for a plugin without settings), else
/// a page as for [`send_link`](crate::send_link), `/` for the plugin's page.
///
/// `false` when there is no link: the sender may not open it (they are told), the sender is
/// neither a player nor the console, or there is no fitting Soul2Web (they are told, unless
/// [`set_wanted`](crate::set_wanted) says the web interface is off).
///
/// # Errors
/// What the server answers, such as [`ErrorCode::Busy`].
pub fn send_editor(inv: &Invocation<'_>, path: &str) -> Result<bool> {
    let who = match inv.sender() {
        Sender::Player(player) => ("player", Data::from(player)),
        // The console itself. A player who runs a command "as" somebody stays the player, and
        // what runs as an entity or from a command block is not the console and gets no link.
        Sender::Console => ("console", Data::from(true)),
        _ => {
            inv.reply(&Text::from(
                "Only players and the console can open an editor.",
            ))?;
            return Ok(false);
        }
    };
    let command = ("command", Data::from(inv.line()));
    let request = fields([who, ("path", Data::from(path)), command]);
    match call(host_function::EDITOR, request) {
        Ok(answer) => {
            // The console's link: the answer to its command.
            for line in list(&answer, "lines") {
                if let Data::Text(line) = line {
                    inv.reply(&Text::from(line.as_str()))?;
                }
            }
            Ok(field(&answer, "sent"))
        }
        Err(e) if matches!(e.code(), ErrorCode::NotFound | ErrorCode::Disabled) => {
            absent::answer(inv)?;
            Ok(false)
        }
        Err(e) => Err(e),
    }
}
