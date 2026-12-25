//! Soul2Web: one web server for all plugins of a Soulshale server. This file only starts the
//! plugin and registers it.

mod api;
mod apps;
mod commands;
mod config;
mod core;
mod editor;
mod events;
mod game;
mod live;
mod logic;
mod logins;
mod messages;
mod placeholders;
mod plugins;
mod server;
mod storage;

use std::sync::{Arc, Mutex, PoisonError};

use soulshale_plugin::{
    Concurrent, ConcurrentPlugin, Ctx, Load, Result, data_dir, error, info, warn,
};

use crate::config::Config;
use crate::core::Core;
use crate::logic::exposure::Plain;
use crate::server::Server;

pub(crate) struct Soul2Web {
    core: Arc<Core>,
    server: Mutex<Option<Server>>,
}

/// The settings of `config.toml`, written with its comments on the first start.
fn read_config(load: &mut Load<Soul2Web, Concurrent>) -> Result<Config> {
    let written = load.config(config::DEFAULT);
    let text = storage::read_config(&data_dir()?);
    let (config, problems) = match &text {
        Ok(text) => Config::read(text),
        Err(e) => {
            warn!("config.toml cannot be read, defaults are used: {e}");
            (Config::default(), Vec::new())
        }
    };
    if problems.is_empty()
        && let Err(e) = written
    {
        warn!("{e}");
    }
    for problem in problems {
        warn!("{problem}");
    }
    Ok(config)
}

impl ConcurrentPlugin for Soul2Web {
    fn load(load: &mut Load<Self, Concurrent>) -> Result<Self> {
        let core = Arc::new(Core::new(read_config(load)?));
        commands::register(load)?;
        events::register(load)?;
        api::register(load)?;
        placeholders::register(&core)?;
        Ok(Soul2Web {
            core,
            server: Mutex::new(None),
        })
    }

    fn enable(&self, _: &Ctx<'_>) -> Result<()> {
        self.core.refresh(None);
        match Server::start(&self.core) {
            Ok(server) => {
                info!("web interface: {}  (log in with /web)", self.core.url(None));
                match self.core.plain_http() {
                    Plain::Nowhere => {}
                    Plain::Links => warn!(
                        "the web interface is reachable over plain HTTP: logins can be read on \
                         the way. Put a reverse proxy with HTTPS in front (docs/SETUP.md)"
                    ),
                    Plain::BesideHttps => warn!(
                        "public-url is HTTPS, but the web interface also answers without it \
                         (web.bind is not this machine only, or web.game-port is on): who goes \
                         there is not encrypted. Set bind = \"127.0.0.1\" and game-port = false, \
                         or make sure only your proxy can reach them (docs/SETUP.md)"
                    ),
                }
                let mut slot = self.server.lock().unwrap_or_else(PoisonError::into_inner);
                *slot = Some(server);
            }
            Err(e) => error!("the web server does not start: {e}"),
        }
        Ok(())
    }

    fn disable(&self, _: &Ctx<'_>) -> Result<()> {
        let server = self
            .server
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(server) = server {
            server.stop(&self.core);
        }
        Ok(())
    }
}

soulshale_plugin::export_plugin!(concurrent Soul2Web);
