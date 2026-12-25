//! The plugins a user may see, and their settings forms.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use hyper::{Response, StatusCode};
use serde_json::{Value as Json, json};
use soul2web_api::protocol::{Manifest, function};
use soul2web_api::{Label, Saved, Settings, User};
use soulshale_plugin::calls::Data;
use soulshale_plugin::info;
use tokio::task::JoinSet;

use super::super::body::{Body, json as reply, refuse};
use crate::core::{ADMIN, Core};
use crate::logic::auth::Who;
use crate::logic::form;
use crate::logic::shown::shown;
use crate::plugins::{CallError, Connected};

/// How long the overview waits for a plugin that has not said yet what it offers.
pub const PATIENCE: Duration = Duration::from_secs(1);

pub fn timeout(core: &Core) -> Duration {
    Duration::from_secs(core.config.limits.call_timeout_seconds)
}

/// The answer for a plugin that did not.
pub fn failed(error: &CallError) -> Response<Body> {
    match error {
        CallError::Gone => refuse(StatusCode::NOT_FOUND, "plugin-gone"),
        CallError::Busy => refuse(StatusCode::SERVICE_UNAVAILABLE, "plugin-busy"),
        CallError::Timeout => refuse(StatusCode::GATEWAY_TIMEOUT, "plugin-timeout"),
        CallError::Failed => refuse(StatusCode::BAD_GATEWAY, "plugin-failed"),
        CallError::Ended => refuse(StatusCode::UNAUTHORIZED, "login"),
    }
}

/// The plugin's own address for the overview: where it is, or for admins why it is not open.
fn address(core: &Core, id: &str, admin: bool) -> Json {
    match core.apps.status(id) {
        Some(status) if status.open() => json!({
            "url": status.public.then_some(status.url),
            "port": status.port,
            "start": status.start,
        }),
        Some(status) if admin => json!({ "problem": status.problem }),
        _ => Json::Null,
    }
}

fn entry(core: &Core, plugin: &Connected, manifest: &Manifest, lang: &str) -> Json {
    let trusted = core.trusted(&plugin.id, plugin.sandboxed);
    let title = manifest.title.get(lang);
    json!({
        "id": plugin.id,
        "title": if title.is_empty() { &plugin.id } else { title },
        "description": manifest.description.get(lang),
        "version": plugin.version,
        "settings": manifest.settings,
        "page": manifest.page && trusted,
        "sandboxed": plugin.sandboxed,
        "untrusted": manifest.web && !trusted,
    })
}

pub async fn list(core: &Arc<Core>, who: &Who, lang: &str) -> Response<Body> {
    let mut asked = JoinSet::new();
    let wait = timeout(core);
    for plugin in core.directory.all() {
        asked.spawn(async move {
            let manifest = plugin.manifest_soon(PATIENCE, wait).await;
            (plugin, manifest)
        });
    }
    let mut answered = asked.join_all().await;
    answered.sort_by(|a, b| a.0.id.cmp(&b.0.id));
    let admin = core.allowed(who, ADMIN);
    let list: Vec<Json> = answered
        .iter()
        .filter_map(|(plugin, manifest)| match manifest {
            Ok(manifest) => core.may_see(who, &manifest.permission).then(|| {
                let mut entry = entry(core, plugin, manifest, lang);
                if let Json::Object(fields) = &mut entry {
                    fields.insert("address".to_owned(), address(core, &plugin.id, admin));
                }
                entry
            }),
            // Its permission is unknown: only admins learn that it is there.
            Err(_) => admin.then(|| {
                json!({ "id": plugin.id, "title": plugin.id, "version": plugin.version,
                        "sandboxed": plugin.sandboxed, "broken": true })
            }),
        })
        .collect();
    reply(StatusCode::OK, &json!({ "plugins": list }))
}

/// A plugin the user may see, with its manifest.
async fn plugin(
    core: &Core,
    who: &Who,
    id: &str,
) -> Result<(Arc<Connected>, Arc<Manifest>), Response<Body>> {
    let gone = || refuse(StatusCode::NOT_FOUND, "plugin-gone");
    let plugin = core.directory.get(id).ok_or_else(gone)?;
    let manifest = plugin
        .manifest(timeout(core))
        .await
        .map_err(|e| failed(&e))?;
    if !core.may_see(who, &manifest.permission) {
        return Err(refuse(StatusCode::FORBIDDEN, "no-permission"));
    }
    Ok((plugin, manifest))
}

fn request(user: &User, values: Option<Data>) -> Data {
    let mut fields = BTreeMap::from([("user".to_owned(), User::to_data(Some(user)))]);
    if let Some(values) = values {
        fields.insert("values".to_owned(), values);
    }
    Data::Fields(fields)
}

async fn form_of(core: &Core, plugin: &Arc<Connected>, user: &User) -> Result<Settings, CallError> {
    let answer = plugin
        .call(function::SETTINGS, request(user, None), timeout(core))
        .await?;
    Ok(Settings::from_data(&answer))
}

pub async fn settings(
    core: &Arc<Core>,
    who: &Who,
    user: &User,
    id: &str,
    lang: &str,
) -> Response<Body> {
    let (plugin, manifest) = match plugin(core, who, id).await {
        Ok(found) => found,
        Err(response) => return response,
    };
    let mut answer = json!({ "plugin": entry(core, &plugin, &manifest, lang) });
    if manifest.settings {
        match form_of(core, &plugin, user).await {
            Ok(settings) => {
                if let Json::Object(fields) = &mut answer {
                    fields.insert("form".to_owned(), form::to_json(&settings, lang));
                }
            }
            Err(e) => return failed(&e),
        }
    }
    reply(StatusCode::OK, &answer)
}

fn texts(errors: &BTreeMap<String, Label>, lang: &str) -> BTreeMap<String, String> {
    errors
        .iter()
        .map(|(key, why)| (key.clone(), why.get(lang).to_owned()))
        .collect()
}

/// Who saves, and the login that has to hold until the plugin gets the values.
pub struct Asking<'a> {
    pub who: &'a Who,
    pub secret: &'a str,
    pub user: &'a User,
    pub lang: &'a str,
}

pub async fn save(core: &Arc<Core>, asking: &Asking<'_>, id: &str, body: &Json) -> Response<Body> {
    let &Asking {
        who,
        secret,
        user,
        lang,
    } = asking;
    let (plugin, manifest) = match plugin(core, who, id).await {
        Ok(found) => found,
        Err(response) => return response,
    };
    let Some(input) = body
        .get("values")
        .and_then(Json::as_object)
        .filter(|_| manifest.settings)
    else {
        return refuse(StatusCode::BAD_REQUEST, "bad-request");
    };
    // The fields as they are now, not as the browser remembers them.
    let settings = match form_of(core, &plugin, user).await {
        Ok(settings) => settings,
        Err(e) => return failed(&e),
    };
    let values = match form::check(&settings, input) {
        Ok(values) => values,
        Err(errors) => {
            let answer = json!({ "ok": false, "errors": texts(&errors, lang) });
            return reply(StatusCode::OK, &answer);
        }
    };
    if values.0.is_empty() {
        return reply(StatusCode::OK, &json!({ "ok": true, "unchanged": true }));
    }
    let restart = settings
        .fields()
        .any(|f| f.restart && values.0.contains_key(&f.key));
    let asked = request(user, Some(values.to_data()));
    let may = || core.holds(secret, &manifest.permission);
    // Who changed what, never the values: they may be secrets.
    let keys: Vec<&str> = values.0.keys().map(String::as_str).collect();
    let changed = shown(&keys.join(", "), 1000);
    let by = who
        .uuid
        .map_or_else(|| "the console".to_owned(), |_| shown(&who.name, 32));
    let saved = plugin.call_while(function::SAVE, asked, timeout(core), may);
    match saved.await {
        Ok(answer) => {
            let saved = Saved::from_data(&answer);
            let ok = saved.errors.is_empty();
            if ok {
                info!("{by} changed settings of {id}: {changed}");
            }
            let answer = json!({
                "ok": ok,
                "errors": texts(&saved.errors, lang),
                "message": saved.message.get(lang),
                "restart": ok && (saved.restart || restart),
            });
            reply(StatusCode::OK, &answer)
        }
        Err(e) => {
            // The plugin may have them all the same.
            if matches!(e, CallError::Timeout | CallError::Failed) {
                info!("{by} sent changes of {changed} to {id}, which did not confirm them");
            }
            failed(&e)
        }
    }
}
