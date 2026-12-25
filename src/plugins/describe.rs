//! What a plugin said about itself (`describe`), and asking it again.

use std::collections::BTreeMap;
use std::sync::{Arc, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use soul2web_api::protocol::{Manifest, function};
use soulshale_plugin::calls::Data;

use super::{CallError, Connected, Described, FORGIVEN, LANE, WIDEST_LANE};

/// The longest a plugin is not asked by itself after failing again and again.
const LONGEST_PAUSE: Duration = Duration::from_secs(600);

/// How long after the latest of `failures` in a row a plugin is asked without anybody waiting for
/// it: twice as long each time.
fn pause(failures: u32) -> Duration {
    let doublings = failures.saturating_sub(1).min(16);
    FORGIVEN.saturating_mul(1 << doublings).min(LONGEST_PAUSE)
}

impl Connected {
    fn described(&self) -> MutexGuard<'_, Described> {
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
        described.failures = 0;
    }

    /// The manifest as it is known now, without asking.
    pub fn known(&self) -> Option<Arc<Manifest>> {
        self.described().manifest.clone()
    }

    /// Whether `describe` should be asked now: never answered or outdated, not failed lately and
    /// not being asked already. Somebody who wants the answer is not held to the longer pauses.
    pub fn wants_asking(&self) -> bool {
        let described = self.described();
        let failed = described
            .failed
            .as_ref()
            .is_some_and(|(at, _)| at.elapsed() < pause(described.failures));
        (described.manifest.is_none() || described.stale)
            && !failed
            && self.asking.try_lock().is_ok()
    }

    /// The title it gave last, in English, without asking.
    pub fn title(&self) -> Option<String> {
        let manifest = self.described().manifest.clone()?;
        let title = manifest.title.get("en");
        (!title.is_empty()).then(|| title.to_owned())
    }

    /// The permission it named last, without asking.
    pub fn permission(&self) -> Option<String> {
        self.described().permission.clone()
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
                described.failures = 0;
                Ok(manifest)
            }
            Err(e) => {
                let mut described = self.described();
                // One that is not there yet or any more may be there at once.
                if e != CallError::Gone {
                    described.failed = Some((Instant::now(), e.clone()));
                    // One that is only busy is not broken.
                    if e != CallError::Busy {
                        described.failures = described.failures.saturating_add(1);
                    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failing_again_and_again_is_asked_less_often() {
        let seconds = |failures| pause(failures).as_secs();
        assert_eq!([seconds(1), seconds(2), seconds(3)], [10, 20, 40]);
        assert_eq!([seconds(7), seconds(100), seconds(u32::MAX)], [600; 3]);
    }
}
