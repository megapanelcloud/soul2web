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
use crate::logic::unread::Unread;

/// A call that takes longer is logged.
const SLOW: Duration = Duration::from_millis(250);
const LANE: u32 = 4;
const WIDEST_LANE: u32 = 32;
/// A plugin that keeps being slow or failing is named this often, not once per request.
const QUIET: Duration = Duration::from_secs(10);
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
    slow: Arc<Warned>,
    failing: Arc<Warned>,
}

/// When something about a plugin was logged last.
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
    fn described(&self) -> std::sync::MutexGuard<'_, Described> {
        self.described
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// The manifest or the failure that still counts.
    fn answer(&self) -> Option<Result<Arc<Manifest>, CallError>> {
        let described = self.described();
        if let Some(manifest) = &described.manifest {
            return Some(Ok(Arc::clone(manifest)));
        }
        let (at, error) = described.failed.as_ref()?;
        (at.elapsed() < FORGIVEN).then(|| Err(error.clone()))
    }

    /// Has `describe` asked again. What it said before counts until the answer is there.
    pub fn outdate(&self) {
        let mut described = self.described();
        described.stale = true;
        described.failed = None;
    }

    /// The manifest as it is known now, without asking.
    pub fn known(&self) -> Option<Arc<Manifest>> {
        self.described().manifest.clone()
    }

    /// Whether `describe` should be asked now: never answered or outdated, not failed just now
    /// and not being asked already.
    pub fn wants_asking(&self) -> bool {
        let described = self.described();
        let failed = described
            .failed
            .as_ref()
            .is_some_and(|(at, _)| at.elapsed() < FORGIVEN);
        (described.manifest.is_none() || described.stale)
            && !failed
            && self.asking.try_lock().is_ok()
    }

    /// The permission it named last, without asking.
    pub fn permission(&self) -> Option<String> {
        self.described().permission.clone()
    }

    /// Calls a function from a thread of its own.
    pub async fn call(
        self: &Arc<Self>,
        name: &'static str,
        request: Data,
        timeout: Duration,
    ) -> Result<Data, CallError> {
        Ok(self.ask(name, request, timeout).await?.data)
    }

    /// Like [`Connected::call`], for answers that may open a stream: dropping `unread` closes it.
    pub async fn ask(
        self: &Arc<Self>,
        name: &'static str,
        request: Data,
        timeout: Duration,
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
        let running = self.start(slot, name, request);
        match tokio::time::timeout_at(deadline, running).await {
            Ok(Ok(answer)) => answer,
            Ok(Err(_)) => Err(CallError::Failed),
            Err(_) => {
                if self.slow.due() {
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
            if self.failing.due() {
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
            if started.elapsed() > SLOW && plugin.slow.due() {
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
                    if plugin.failing.due() {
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

    pub async fn manifest(self: &Arc<Self>, timeout: Duration) -> Result<Arc<Manifest>, CallError> {
        let current = |plugin: &Connected| {
            let stale = plugin.described().stale;
            plugin.answer().filter(|_| !stale)
        };
        if let Some(answer) = current(self) {
            return answer;
        }
        let _asking = tokio::time::timeout(timeout, self.asking.lock())
            .await
            .map_err(|_| CallError::Timeout)?;
        // Somebody else may have asked meanwhile.
        if let Some(answer) = current(self) {
            return answer;
        }
        // One that says again that it changed, while this runs, is asked again.
        self.described().stale = false;
        let answer = self
            .call(function::DESCRIBE, Data::Fields(BTreeMap::new()), timeout)
            .await;
        match answer.map(|data| Arc::new(Manifest::from_data(&data))) {
            Ok(manifest) => {
                self.lane.widen(match manifest.concurrency {
                    0 => LANE,
                    n => n.min(WIDEST_LANE),
                });
                let mut described = self.described();
                described.permission = Some(manifest.permission.clone());
                described.manifest = Some(Arc::clone(&manifest));
                described.failed = None;
                Ok(manifest)
            }
            Err(e) => {
                let mut described = self.described();
                // One that is not there yet or any more may be there at once.
                if e != CallError::Gone {
                    described.failed = Some((Instant::now(), e.clone()));
                }
                match &described.manifest {
                    Some(manifest) => {
                        let manifest = Arc::clone(manifest);
                        described.stale = true;
                        Ok(manifest)
                    }
                    None => Err(e),
                }
            }
        }
    }

    /// The manifest if it comes within `patience`; the plugin is asked on without the caller. A
    /// caller with less than `timeout` does not wait for one that failed before.
    pub async fn manifest_soon(
        self: &Arc<Self>,
        patience: Duration,
        timeout: Duration,
    ) -> Result<Arc<Manifest>, CallError> {
        if let Some(answer) = self.answer() {
            return answer;
        }
        let before = self.described().failed.as_ref().map(|(_, e)| e.clone());
        let plugin = Arc::clone(self);
        let asked = tokio::spawn(async move { plugin.manifest(timeout).await });
        if let Some(error) = before.filter(|_| patience < timeout) {
            return Err(error);
        }
        match tokio::time::timeout(patience, asked).await {
            Ok(answer) => answer.unwrap_or(Err(CallError::Failed)),
            Err(_) => Err(CallError::Timeout),
        }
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
