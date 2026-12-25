//! An example of a plugin connected to Soul2Web, with all three levels: a settings form, a
//! page, and full control (live events, a chat over a WebSocket, uploads, downloads, a public
//! route).

mod files;
mod game;
mod settings;
mod web;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use soulshale_plugin::{Concurrent, ConcurrentPlugin, Load, Result, data_dir};

use crate::settings::Options;

pub(crate) struct Demo {
    options: Arc<Mutex<Options>>,
    path: PathBuf,
    uploads: PathBuf,
    /// The status page's files.
    public: PathBuf,
}

impl Demo {
    pub(crate) fn options(&self) -> MutexGuard<'_, Options> {
        self.options.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The status page comes with the plugin and is written out, so that Soul2Web can serve it.
fn write_public(folder: &Path) -> std::io::Result<()> {
    let files: [(&str, &[u8]); 3] = [
        ("index.html", include_bytes!("../public/index.html")),
        ("status.js", include_bytes!("../public/status.js")),
        ("status.css", include_bytes!("../public/status.css")),
    ];
    std::fs::create_dir_all(folder)?;
    for (name, bytes) in files {
        std::fs::write(folder.join(name), bytes)?;
    }
    Ok(())
}

impl ConcurrentPlugin for Demo {
    fn load(load: &mut Load<Self, Concurrent>) -> Result<Self> {
        let folder = data_dir()?;
        let uploads = folder.join("uploads");
        if let Err(e) = std::fs::create_dir_all(&uploads) {
            soulshale_plugin::warn!("no folder for uploads: {e}");
        }
        let public = folder.join("public");
        if let Err(e) = write_public(&public) {
            soulshale_plugin::warn!("the status page cannot be written: {e}");
        }
        let path = folder.join("settings.json");
        web::register(load)?;
        game::register(load)?;
        Ok(Demo {
            options: Arc::new(Mutex::new(settings::load(&path))),
            path,
            uploads,
            public,
        })
    }
}

soulshale_plugin::export_plugin!(concurrent Demo);
