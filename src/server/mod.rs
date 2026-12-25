//! The web server: its own threads, the listener and the connection to the Minecraft port.

mod apps;
mod body;
mod conn;
mod cut;
mod ended;
mod files;
mod gameport;
mod page;
mod proxy;
mod rest;
mod router;
mod ui;
mod unpack;
mod ws;

use std::net::TcpListener;
use std::sync::Arc;
use std::time::Duration;

use soulshale_plugin::{error, warn};
use tokio::runtime::{Builder, Runtime};
use tokio::sync::watch;

use crate::core::Core;

/// How long stopping waits for connections and calls; what is left then is let go.
const STOP: Duration = Duration::from_millis(1500);
/// How long live connections get to send their goodbye.
const GOODBYE: Duration = Duration::from_millis(100);
/// Threads for calls into plugins: more than the lanes of hundreds of plugins can take
/// (`logic::lanes`). They are made when needed.
const CALL_THREADS: usize = 1024;

/// The threads of the plugins' own addresses: what floods them does not slow Soul2Web's own.
fn app_threads() -> usize {
    let cores = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
    (cores / 4).clamp(2, 8)
}

fn runtime(name: &str, threads: usize, calls: usize) -> std::io::Result<Runtime> {
    Builder::new_multi_thread()
        .worker_threads(threads)
        .max_blocking_threads(calls)
        .thread_name(name)
        .enable_io()
        .enable_time()
        .build()
}

pub struct Server {
    apps: Runtime,
    runtime: Runtime,
    stop: watch::Sender<bool>,
}

impl Server {
    pub fn start(core: &Arc<Core>) -> std::io::Result<Server> {
        let apps = runtime("soul2web-app", app_threads(), CALL_THREADS)?;
        let runtime = runtime("soul2web", 2, CALL_THREADS)?;
        let (stop, stopping) = watch::channel(false);
        let config = &core.config;
        if !config.bind.is_empty() {
            let listener = TcpListener::bind((config.bind.as_str(), config.port))?;
            listener.set_nonblocking(true)?;
            core.set_port(listener.local_addr()?.port());
            runtime.spawn(conn::accept(Arc::clone(core), listener, stopping.clone()));
        }
        if config.game_port {
            let stopping = stopping.clone();
            if let Err(e) = gameport::register(core, runtime.handle().clone(), stopping) {
                error!("web requests on the Minecraft port are not taken: {e}");
            }
        } else if config.bind.is_empty() {
            warn!("web.bind is empty and web.game-port is off: nothing can be reached");
        }
        core.set_runtime(Some(runtime.handle().clone()));
        core.describe_all();
        runtime.spawn(apps::manage(
            Arc::clone(core),
            apps.handle().clone(),
            stopping,
        ));
        Ok(Server {
            apps,
            runtime,
            stop,
        })
    }

    pub fn stop(self, core: &Core) {
        core.set_runtime(None);
        let _ = self.stop.send(true);
        core.hub.close_all();
        // The timer has to be made inside the runtime.
        self.runtime
            .block_on(async { tokio::time::sleep(GOODBYE).await });
        // A plugin that hangs keeps its thread; the server does not wait for it.
        let until = std::time::Instant::now() + STOP;
        self.apps.shutdown_timeout(STOP);
        let left = until.saturating_duration_since(std::time::Instant::now());
        self.runtime.shutdown_timeout(left);
        core.apps.clear();
    }
}
