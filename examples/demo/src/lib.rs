//! An example of a plugin connected to Soul2Web, with all three levels: a settings form, a
//! page, and full control (live events, a chat over a WebSocket, uploads, downloads, a public
//! route).

mod files;
mod game;
mod settings;
mod web;

use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use soulshale_plugin::{Concurrent, ConcurrentPlugin, Load, Result, data_dir};

use crate::settings::Options;

pub(crate) struct Demo {
    options: Arc<Mutex<Options>>,
    path: PathBuf,
    uploads: PathBuf,
}

impl Demo {
    pub(crate) fn options(&self) -> MutexGuard<'_, Options> {
        self.options.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl ConcurrentPlugin for Demo {
    fn load(load: &mut Load<Self, Concurrent>) -> Result<Self> {
        let folder = data_dir()?;
        let uploads = folder.join("uploads");
        if let Err(e) = std::fs::create_dir_all(&uploads) {
            soulshale_plugin::warn!("no folder for uploads: {e}");
        }
        let path = folder.join("settings.json");
        web::register(load)?;
        game::register(load)?;
        Ok(Demo {
            options: Arc::new(Mutex::new(settings::load(&path))),
            path,
            uploads,
        })
    }
}

soulshale_plugin::export_plugin!(concurrent Demo);
