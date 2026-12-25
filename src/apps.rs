//! What is known about the addresses of plugins' own: for `info`, the overview and the log. The
//! listeners are in `server/apps.rs`.

use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};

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
pub struct Apps(Mutex<HashMap<String, Status>>);

impl Apps {
    pub fn status(&self, plugin: &str) -> Option<Status> {
        let all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        all.get(plugin).cloned()
    }

    /// Notes how a plugin's address is; `true` when that is news.
    pub fn set(&self, plugin: &str, status: Option<Status>) -> bool {
        let mut all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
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
        let all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        all.keys().cloned().collect()
    }

    pub fn clear(&self) {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
    }
}
