//! The connected plugins and the calls into them. Every plugin has its own lane: a few calls at
//! a time, each with a deadline, so a plugin that hangs does not slow down the others.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, PoisonError, RwLock};
use std::time::{Duration, Instant};

use soul2web_api::protocol::{Manifest, PLUGIN_SUFFIX, VERSION, function};
use soulshale_plugin::calls::{Data, PluginApi, PluginKind};
use soulshale_plugin::{ErrorCode, warn};
use tokio::sync::Semaphore;

/// A call that takes longer is logged.
const SLOW: Duration = Duration::from_millis(250);
const LANE: u32 = 4;
const WIDEST_LANE: u32 = 32;
/// A plugin that keeps being slow is named this often, not once per request.
const QUIET: Duration = Duration::from_secs(10);

/// Why a call has no answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CallError {
    /// The plugin is not there.
    Gone,
    /// It is busy with a call that waits for this one, or its lane is full.
    Busy,
    Timeout,
    /// The function failed; its words are for the log only.
    Failed,
}

struct Cached {
    manifest: Manifest,
    lane: Arc<Semaphore>,
}

pub struct Connected {
    pub id: String,
    pub sandboxed: bool,
    pub version: String,
    api: &'static PluginApi,
    cached: Mutex<Option<Arc<Cached>>>,
    /// For `describe`, before the plugin said how wide its lane is.
    first: Arc<Semaphore>,
    warned: Arc<Warned>,
}

/// When a plugin's slowness was logged last.
#[derive(Default)]
struct Warned(Mutex<Option<Instant>>);

impl Warned {
    fn due(&self) -> bool {
        let mut last = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let due = last.is_none_or(|at| at.elapsed() >= QUIET);
        if due {
            *last = Some(Instant::now());
        }
        due
    }
}

impl Connected {
    fn cached(&self) -> Option<Arc<Cached>> {
        self.cached
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Makes the next use ask `describe` again.
    pub fn forget(&self) {
        *self.cached.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }

    /// The manifest it said last, without asking.
    pub fn known(&self) -> Option<Manifest> {
        self.cached().map(|c| c.manifest.clone())
    }

    /// Calls a function from a thread of its own.
    pub async fn call(
        &self,
        name: &'static str,
        request: Data,
        timeout: Duration,
    ) -> Result<Data, CallError> {
        let lane = self.cached().map(|c| Arc::clone(&c.lane));
        let lane = lane.unwrap_or_else(|| Arc::clone(&self.first));
        let deadline = tokio::time::Instant::now() + timeout;
        let permit = tokio::time::timeout_at(deadline, lane.acquire_owned())
            .await
            .map_err(|_| CallError::Busy)?
            .map_err(|_| CallError::Gone)?;
        let (api, id) = (self.api, self.id.clone());
        let warned = Arc::clone(&self.warned);
        let running = tokio::task::spawn_blocking(move || {
            let started = Instant::now();
            let answer = api.call_from_thread(name, request);
            // Held until the function returned, also when nobody waits for it any more.
            drop(permit);
            if started.elapsed() > SLOW && warned.due() {
                warn!(
                    "{id}: {name} took {} ms; unless the plugin is concurrent, its events waited too",
                    started.elapsed().as_millis()
                );
            }
            answer.map_err(|e| match e.code() {
                // A plugin that left is nothing to warn about.
                ErrorCode::NotFound | ErrorCode::Disabled => CallError::Gone,
                code => {
                    warn!("{id}: {name} failed: {e}");
                    if code == ErrorCode::Busy {
                        CallError::Busy
                    } else {
                        CallError::Failed
                    }
                }
            })
        });
        match tokio::time::timeout_at(deadline, running).await {
            Ok(Ok(answer)) => answer,
            Ok(Err(_)) => Err(CallError::Failed),
            Err(_) => {
                if self.warned.due() {
                    warn!("{}: {name} did not answer in time", self.id);
                }
                Err(CallError::Timeout)
            }
        }
    }

    pub async fn manifest(&self, timeout: Duration) -> Result<Manifest, CallError> {
        if let Some(cached) = self.cached() {
            return Ok(cached.manifest.clone());
        }
        let answer = self
            .call(function::DESCRIBE, Data::Fields(BTreeMap::new()), timeout)
            .await?;
        let manifest = Manifest::from_data(&answer);
        let width = match manifest.concurrency {
            0 => LANE,
            n => n.min(WIDEST_LANE),
        };
        let cached = Cached {
            manifest: manifest.clone(),
            lane: Arc::new(Semaphore::new(width as usize)),
        };
        *self.cached.lock().unwrap_or_else(PoisonError::into_inner) = Some(Arc::new(cached));
        Ok(manifest)
    }
}

/// What the server says about a plugin that offers `<id>:web`.
pub struct Offered {
    pub id: String,
    pub kind: PluginKind,
    pub version: String,
}

#[derive(Default)]
pub struct Directory {
    plugins: RwLock<BTreeMap<String, Arc<Connected>>>,
    /// The handles of functions, one per plugin id ever seen.
    apis: Mutex<HashMap<String, &'static PluginApi>>,
}

impl Directory {
    fn api(&self, id: &str) -> &'static PluginApi {
        let mut apis = self.apis.lock().unwrap_or_else(PoisonError::into_inner);
        apis.entry(id.to_owned()).or_insert_with(|| {
            // Bounded by the plugins of this server; kept for its lifetime.
            let name: &'static str = Box::leak(format!("{id}{PLUGIN_SUFFIX}").into_boxed_str());
            Box::leak(Box::new(PluginApi::new(name, VERSION)))
        })
    }

    /// Takes over what is offered now. `added` names a plugin that offered anew.
    pub fn replace(&self, offered: Vec<Offered>, added: Option<&str>) {
        let mut plugins = self.plugins.write().unwrap_or_else(PoisonError::into_inner);
        let mut next = BTreeMap::new();
        for offer in offered {
            let keep = plugins
                .remove(&offer.id)
                .filter(|_| added != Some(offer.id.as_str()));
            let connected = keep.unwrap_or_else(|| {
                Arc::new(Connected {
                    api: self.api(&offer.id),
                    id: offer.id.clone(),
                    sandboxed: offer.kind == PluginKind::Sandboxed,
                    version: offer.version,
                    cached: Mutex::new(None),
                    first: Arc::new(Semaphore::new(1)),
                    warned: Arc::default(),
                })
            });
            next.insert(offer.id, connected);
        }
        *plugins = next;
    }

    pub fn get(&self, id: &str) -> Option<Arc<Connected>> {
        let plugins = self.plugins.read().unwrap_or_else(PoisonError::into_inner);
        plugins.get(id).map(Arc::clone)
    }

    pub fn all(&self) -> Vec<Arc<Connected>> {
        let plugins = self.plugins.read().unwrap_or_else(PoisonError::into_inner);
        plugins.values().map(Arc::clone).collect()
    }
}
