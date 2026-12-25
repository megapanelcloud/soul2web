//! `%soul2web_url%`, `%soul2web_plugins%` and `%soul2web_sessions%`.

use std::sync::{Arc, Weak};

use soulshale_plugin::Result;
use soulshale_plugin::services::{ServicePriority, register_placeholders};

use crate::core::Core;

fn value(core: &Core, params: &str) -> Option<String> {
    match params {
        "url" => Some(core.url(None)),
        "plugins" => Some(core.directory.all().len().to_string()),
        "sessions" => Some(core.sessions().to_string()),
        _ => None,
    }
}

pub fn register(core: &Arc<Core>) -> Result<()> {
    let core: Weak<Core> = Arc::downgrade(core);
    register_placeholders("soul2web", ServicePriority::Normal, move |_, params| {
        value(core.upgrade()?.as_ref(), params)
    })
}
