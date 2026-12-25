//! What is known about the addresses of plugins' own: for `info`, the overview and the log. The
//! listeners are in `server/apps.rs`.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, PoisonError};

use crate::logic::places::Places;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Status {
    /// The address visitors open.
    pub url: String,
    /// The path a person starts at, when the address does not serve `/`.
    pub start: String,
    pub port: u16,
    /// The owner or the plugin named the URL; otherwise a browser may put its own host in it.
    pub public: bool,
    /// Why nothing listens; empty while something does.
    pub problem: String,
}

impl Status {
    pub fn open(&self) -> bool {
        self.problem.is_empty()
    }
}

#[derive(Default)]
pub struct Apps {
    status: Mutex<HashMap<String, Status>>,
    /// The open ones: where they listen and their connections.
    open: Mutex<HashMap<String, (SocketAddr, Arc<Places>)>>,
}

impl Apps {
    pub fn status(&self, plugin: &str) -> Option<Status> {
        let all = self.status.lock().unwrap_or_else(PoisonError::into_inner);
        all.get(plugin).cloned()
    }

    /// Notes how a plugin's address is; `true` when that is news.
    pub fn set(&self, plugin: &str, status: Option<Status>) -> bool {
        let mut all = self.status.lock().unwrap_or_else(PoisonError::into_inner);
        match status {
            Some(status) => {
                let news = all.get(plugin) != Some(&status);
                all.insert(plugin.to_owned(), status);
                news
            }
            None => all.remove(plugin).is_some(),
        }
    }

    /// The plugins something is known about.
    pub fn plugins(&self) -> Vec<String> {
        let all = self.status.lock().unwrap_or_else(PoisonError::into_inner);
        all.keys().cloned().collect()
    }

    pub fn clear(&self) {
        self.status
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
        self.open
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
    }

    /// Notes that a plugin's address listens, or with `None` that it does no more.
    pub fn serving(&self, plugin: &str, open: Option<(SocketAddr, Arc<Places>)>) {
        let mut all = self.open.lock().unwrap_or_else(PoisonError::into_inner);
        match open {
            Some(open) => all.insert(plugin.to_owned(), open),
            None => all.remove(plugin),
        };
    }

    /// Where a plugin's address listens and how many connections it holds.
    pub fn listening(&self, plugin: &str) -> Option<(SocketAddr, usize)> {
        let all = self.open.lock().unwrap_or_else(PoisonError::into_inner);
        let (socket, connections) = all.get(plugin)?;
        Some((*socket, connections.held()))
    }
}
