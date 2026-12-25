//! Plugins that come and go, and players who join and leave.

use soul2web_api::protocol::PLUGIN_SUFFIX;
use soulshale_plugin::{Concurrent, Load, Priority, Result, event};

use crate::{Soul2Web, logins};

pub fn register(load: &mut Load<Soul2Web, Concurrent>) -> Result<()> {
    load.on::<event::PluginApiAdded>().handle(|plugin, _, e| {
        if let Some(id) = e.name().strip_suffix(PLUGIN_SUFFIX) {
            plugin.core.refresh(Some(id));
        }
        Ok(())
    })?;
    load.on::<event::PluginApiRemoved>()
        .handle(|plugin, _, e| {
            if let Some(id) = e.name().strip_suffix(PLUGIN_SUFFIX) {
                plugin.core.refresh(None);
                plugin.core.hub.close_plugin(id);
            }
            Ok(())
        })?;
    load.on::<event::PlayerLeave>()
        .priority(Priority::LOWEST)
        .handle(|plugin, _, e| {
            plugin.core.leave(e.player().to_u128());
            Ok(())
        })?;
    load.on::<event::PlayerJoin>()
        .priority(Priority::LOWEST)
        .handle(|plugin, _, e| {
            plugin.core.join(e.player().to_u128());
            Ok(())
        })?;
    // Last: a permission plugin has set up the player by now.
    load.on::<event::PlayerJoin>()
        .priority(Priority::MONITOR)
        .handle(|plugin, _, e| {
            logins::tell(&plugin.core, e.player().to_u128(), true);
            Ok(())
        })?;
    Ok(())
}
