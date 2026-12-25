//! The connected plugins and the calls into them. Every plugin has its own lane: a few calls at
//! a time, each with a deadline, so a plugin that hangs does not slow down the others.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, PoisonError, RwLock};
use std::time::{Duration, Instant};

use soul2web_api::protocol::{Manifest, PLUGIN_SUFFIX, VERSION, function};
use soulshale_plugin::calls::{Data, PluginApi, PluginKind};
use soulshale_plugin::{ErrorCode, data, warn};
use tokio::sync::Semaphore;
use tokio::task::JoinHandle;

use crate::logic::lanes::{Lane, SHARED, Slot};
use crate::logic::rate::Quiet;
use crate::logic::unread::Unread;

/// A call that takes longer is logged.
mod describe;

const SLOW: Duration = Duration::from_millis(250);
const LANE: u32 = 4;
const WIDEST_LANE: u32 = 32;
/// How long a failed `describe` is not asked again.
const FORGIVEN: Duration = Duration::from_secs(10);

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
    /// Not made: the login it was for ended while it waited.
    Ended,
}

/// An answer of a plugin, and the stream it may have opened with it.
pub struct Answer {
    pub data: Data,
    pub unread: Unread,
}

/// What `describe` said, or how it failed lately.
#[derive(Default)]
struct Described {
    manifest: Option<Arc<Manifest>>,
    /// The plugin said that it has changed; the manifest counts until the new one is there.
    stale: bool,
    failed: Option<(Instant, CallError)>,
    /// How often in a row it failed.
    failures: u32,
    /// The permission it named last, kept while it is asked again.
    permission: Option<String>,
}

pub struct Connected {
    pub id: String,
    pub sandboxed: bool,
    pub version: String,
    api: &'static PluginApi,
    described: Mutex<Described>,
    /// One `describe` at a time.
    asking: tokio::sync::Mutex<()>,
    lane: Lane,
    /// The threads the lanes of all plugins share.
    shared: Arc<Semaphore>,
    slow: Arc<Quiet>,
    failing: Arc<Quiet>,
}

impl Connected {
    /// Calls a function from a thread of its own.
    pub async fn call(
        self: &Arc<Self>,
        name: &'static str,
        request: Data,
        timeout: Duration,
    ) -> Result<Data, CallError> {
        Ok(self.ask(name, request, timeout).await?.data)
    }

    /// Like [`Connected::call`], but only if `may` still says so once it is this call's turn:
    /// it may have waited behind others for long.
    pub async fn call_while(
        self: &Arc<Self>,
        name: &'static str,
        request: Data,
        timeout: Duration,
        may: impl FnOnce() -> bool + Send,
    ) -> Result<Data, CallError> {
        Ok(self.ask_while(name, request, timeout, may).await?.data)
    }

    /// Like [`Connected::call`], for answers that may open a stream: dropping `unread` closes it.
    pub async fn ask(
        self: &Arc<Self>,
        name: &'static str,
        request: Data,
        timeout: Duration,
    ) -> Result<Answer, CallError> {
        self.ask_while(name, request, timeout, || true).await
    }

    /// [`Connected::ask`] under the condition of [`Connected::call_while`].
    pub async fn ask_while(
        self: &Arc<Self>,
        name: &'static str,
        request: Data,
        timeout: Duration,
        may: impl FnOnce() -> bool + Send,
    ) -> Result<Answer, CallError> {
        let deadline = tokio::time::Instant::now() + timeout;
        let entering = async {
            match name {
                // What somebody does in Soul2Web itself does not queue behind a busy web app.
                function::DESCRIBE | function::SETTINGS | function::SAVE => {
                    self.lane.enter_urgent().await
                }
                _ => self.lane.enter(&self.shared).await,
            }
        };
        let slot = tokio::time::timeout_at(deadline, entering)
            .await
            .map_err(|_| CallError::Busy)?
            .ok_or(CallError::Gone)?;
        if !may() {
            return Err(CallError::Ended);
        }
        let running = self.start(slot, name, request);
        match tokio::time::timeout_at(deadline, running).await {
            Ok(Ok(answer)) => answer,
            Ok(Err(_)) => Err(CallError::Failed),
            Err(_) => {
                if self.slow.due(Instant::now()) {
                    warn!("{}: {name} did not answer in time", self.id);
                }
                Err(CallError::Timeout)
            }
        }
    }

    /// Tells the plugin that an upload will not be finished.
    pub fn abandon(self: &Arc<Self>, id: u64) {
        self.tell_closed(data!({ "id": id.cast_signed() }));
    }

    /// The caller does not wait: the notice does, however long the plugin's lane is full,
    /// until Soul2Web stops.
    fn tell_closed(self: &Arc<Self>, request: Data) {
        let Some(entering) = self.lane.enter_late(&self.shared) else {
            if self.failing.due(Instant::now()) {
                warn!(
                    "{}: too many notices wait; the plugin is not told one",
                    self.id
                );
            }
            return;
        };
        let plugin = Arc::clone(self);
        tokio::spawn(async move {
            if let Some(slot) = entering.await {
                let _ = plugin.start(slot, function::CLOSED, request).await;
            }
        });
    }

    /// The stream an answer to a request opened, to be closed unless somebody reads it.
    fn unread(self: &Arc<Self>, name: &str, answer: &Data) -> Unread {
        let may_stream = matches!(name, function::HTTP | function::BODY);
        match answer.get::<Option<i64>>("stream") {
            Ok(Some(stream)) if may_stream => {
                let plugin = Arc::clone(self);
                Unread::new(stream.cast_unsigned(), move |stream| {
                    plugin.tell_closed(data!({ "stream": stream.cast_signed() }));
                })
            }
            _ => Unread::default(),
        }
    }

    /// Runs a call on a thread of its own, which holds the slot until the function returned.
    fn start(
        self: &Arc<Self>,
        slot: Slot,
        name: &'static str,
        request: Data,
    ) -> JoinHandle<Result<Answer, CallError>> {
        let plugin = Arc::clone(self);
        tokio::task::spawn_blocking(move || {
            let started = Instant::now();
            let answer = plugin.api.call_from_thread(name, request);
            // Held until the function returned, also when nobody waits for it any more.
            drop(slot);
            let id = &plugin.id;
            if started.elapsed() > SLOW && plugin.slow.due(Instant::now()) {
                warn!(
                    "{id}: {name} took {} ms; unless the plugin is concurrent, its events waited too",
                    started.elapsed().as_millis()
                );
            }
            match answer {
                Ok(data) => Ok(Answer {
                    unread: plugin.unread(name, &data),
                    data,
                }),
                // A plugin that left is nothing to warn about.
                Err(e) if matches!(e.code(), ErrorCode::NotFound | ErrorCode::Disabled) => {
                    Err(CallError::Gone)
                }
                Err(e) => {
                    if plugin.failing.due(Instant::now()) {
                        warn!("{id}: {name} failed: {e}");
                    }
                    if e.code() == ErrorCode::Busy {
                        Err(CallError::Busy)
                    } else {
                        Err(CallError::Failed)
                    }
                }
            }
        })
    }
}

/// What the server says about a plugin that offers `<id>:web`.
pub struct Offered {
    pub id: String,
    pub kind: PluginKind,
    pub version: String,
}

pub struct Directory {
    plugins: RwLock<BTreeMap<String, Arc<Connected>>>,
    /// The handles of functions, one per plugin id ever seen.
    apis: Mutex<HashMap<String, &'static PluginApi>>,
    shared: Arc<Semaphore>,
}

impl Default for Directory {
    fn default() -> Directory {
        Directory {
            plugins: RwLock::default(),
            apis: Mutex::default(),
            shared: Arc::new(Semaphore::new(SHARED)),
        }
    }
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
                    described: Mutex::default(),
                    asking: tokio::sync::Mutex::default(),
                    lane: Lane::new(),
                    shared: Arc::clone(&self.shared),
                    slow: Arc::default(),
                    failing: Arc::default(),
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
