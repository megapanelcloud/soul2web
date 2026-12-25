//! `/web`: a login link, and ending sessions and editors.

mod link;
mod logout;

use std::sync::Arc;

use soulshale_plugin::{ArgType, Command, Concurrent, Load, PermissionDefault, Result};

use crate::Soul2Web;
use crate::core::{ADMIN, USE};

type Node = Command<Soul2Web, Concurrent>;

pub fn register(load: &mut Load<Soul2Web, Concurrent>) -> Result<()> {
    load.permission(USE, PermissionDefault::Op)?;
    load.permission(ADMIN, PermissionDefault::Op)?;
    load.command(
        Node::literal("web")
            .requires(USE)
            .executes(|plugin, _, inv| link::link(&Arc::clone(&plugin.core), inv))
            .then(
                Node::literal("disconnect").then(
                    Node::argument("plugin", ArgType::Word)
                        .suggests(|plugin, _, request| logout::editors(&plugin.core, request))
                        .executes(|plugin, _, inv| logout::disconnect(&plugin.core, inv)),
                ),
            )
            .then(
                Node::literal("logout")
                    .executes(|plugin, _, inv| logout::own(&plugin.core, inv))
                    .then(
                        Node::literal("all")
                            .requires(ADMIN)
                            .executes(|plugin, _, inv| logout::all(&plugin.core, inv)),
                    )
                    .then(
                        Node::argument("player", ArgType::Word)
                            .requires(ADMIN)
                            .suggests(|plugin, _, request| logout::names(&plugin.core, request))
                            .executes(|plugin, _, inv| logout::player(&plugin.core, inv)),
                    ),
            ),
    )
}
