//! Requests for a plugin's pages, below `/p/<plugin>/` or on its own address, passed on to it.

use std::net::IpAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use hyper::body::Incoming;
use hyper::header;
use hyper::{Method, Request, Response};
use soul2web_api::User;
use soul2web_api::protocol::{Head, Manifest, PIECE};

use super::apps::Site;
use super::body::{Body, redirect};
use super::cut::Login;
use super::ended::{Ended, Still, ended};
use super::page::{Notice, notice};
use super::rest::PATIENCE;
use super::router::{Visit, header_text};
use crate::core::Core;
use crate::logic::headers::{Reader, without_session};
use crate::logic::net::{clean_path, is_id, is_public};
use crate::plugins::{CallError, Connected};

mod answer;
mod app;
mod folder;
mod upload;

pub use app::app;

/// The size of a body a plugin takes when it says nothing.
const USUAL_BODY: u64 = 1 << 20;
static LAST_REQUEST: AtomicU64 = AtomicU64::new(0);

/// Whether a plugin's pages are held to the minimum policy. Below `/p/` they are, and on an
/// address of the plugin's own (`app`) that is one origin with Soul2Web, unless the owner frees
/// the plugin.
pub fn guarded(core: &Core, plugin: &str, app: Option<&Site>) -> bool {
    if core.config.own_policy.iter().any(|free| free == plugin) {
        return false;
    }
    app.is_none_or(|site| {
        let soul2web = core.config.public.as_ref();
        let app = site.rules().public.clone();
        soul2web.zip(app).is_some_and(|(a, b)| a.same_origin_as(&b))
    })
}

/// A request on its way into a plugin.
pub struct Way {
    pub core: Arc<Core>,
    pub plugin: Arc<Connected>,
    pub manifest: Arc<Manifest>,
    pub head: Head,
    pub client: IpAddr,
    /// The session's secret, when the user is logged in.
    pub secret: Option<String>,
    /// The plugin's own address the request came to.
    pub app: Option<Arc<Site>>,
    /// [`Site::revision`] when the request was let in.
    pub revision: u64,
}

impl Way {
    pub fn timeout(&self) -> Duration {
        Duration::from_secs(self.core.config.limits.call_timeout_seconds)
    }

    /// Who the answer goes to.
    pub fn reader(&self) -> Reader {
        match (&self.app, &self.head.user) {
            (Some(_), _) => Reader::OwnAddress,
            (None, Some(_)) => Reader::LoggedIn,
            (None, None) => Reader::Anonymous,
        }
    }

    /// Whether the answer is held to the minimum policy.
    pub fn guarded(&self) -> bool {
        guarded(&self.core, &self.plugin.id, self.app.as_deref())
    }

    /// Resolves once a connection or transfer that stays open may not do so any longer.
    pub fn ended(&self) -> Ended {
        let ends = self.core.auth().ends();
        ended(self.still(), ends)
    }

    /// Whether what stays open may still do so: its login holds, or its own address still has
    /// the rules it was let in by.
    pub fn still(&self) -> Still {
        if let Some(site) = self.app.clone() {
            let revision = self.revision;
            return Box::new(move || site.revision() == revision);
        }
        let core = Arc::clone(&self.core);
        let secret = self.secret.clone();
        let node = self.manifest.permission.clone();
        Box::new(move || secret.as_ref().is_none_or(|s| core.holds(s, &node)))
    }
}

pub fn failed(error: &CallError) -> Response<Body> {
    notice(match error {
        CallError::Gone => Notice::Gone,
        CallError::Busy => Notice::Busy,
        CallError::Timeout => Notice::Timeout,
        CallError::Failed => Notice::Failed,
        CallError::Ended => Notice::Login,
    })
}

/// Whether the request asks to switch to a WebSocket.
pub fn wants_websocket(request: &Request<Incoming>) -> bool {
    header_text(request, "upgrade").is_some_and(|u| u.eq_ignore_ascii_case("websocket"))
}

fn headers(request: &Request<Incoming>) -> Vec<(String, String)> {
    let own = [
        "connection",
        "keep-alive",
        "upgrade",
        "te",
        "trailer",
        "expect",
    ];
    request
        .headers()
        .iter()
        .filter(|(name, _)| !own.contains(&name.as_str()))
        .filter_map(|(name, value)| {
            let value = value.to_str().ok()?;
            let value = if name == header::COOKIE {
                without_session(value)?
            } else {
                value.to_owned()
            };
            Some((name.as_str().to_owned(), value))
        })
        .collect()
}

/// The answer that asks to log in first.
fn log_in(visit: &Visit, request: &Request<Incoming>) -> Response<Body> {
    // A person who opens a page is shown how to log in.
    let page = request.method() == Method::GET
        && header_text(request, "accept").is_some_and(|a| a.contains("text/html"));
    if page {
        redirect(&format!("{}/", visit.base))
    } else {
        notice(Notice::Login)
    }
}

/// The plugin of an id whose pages may be served, with its manifest.
async fn find(
    core: &Core,
    id: &str,
    logged_in: bool,
) -> Result<(Arc<Connected>, Arc<Manifest>), Response<Body>> {
    let missing = || notice(Notice::NotFound);
    if !is_id(id) {
        return Err(missing());
    }
    let plugin = core.directory.get(id).ok_or_else(missing)?;
    let wait = Duration::from_secs(core.config.limits.call_timeout_seconds);
    // Nobody without a login is kept waiting for a plugin that does not answer.
    let patience = if logged_in { wait } else { PATIENCE };
    let manifest = plugin
        .manifest_soon(patience, wait)
        .await
        .map_err(|e| failed(&e))?;
    if !manifest.web {
        return Err(missing());
    }
    if !core.trusted(id, plugin.sandboxed) {
        return Err(notice(Notice::Untrusted));
    }
    Ok((plugin, manifest))
}

/// The user a request is made for, or the answer that refuses it.
fn entitled(
    visit: &Visit,
    core: &Core,
    manifest: &Manifest,
    path: &str,
    request: &Request<Incoming>,
) -> Result<Option<User>, Response<Body>> {
    let public = is_public(path, &manifest.public);
    let user = visit
        .session
        .as_ref()
        .filter(|(_, s)| core.may_see(&s.who, &manifest.permission))
        .map(|(_, s)| User {
            uuid: s.who.uuid.map(soulshale_plugin::Uuid::from_u128),
            name: s.who.name.clone(),
        });
    if user.is_none() && !public {
        return Err(match &visit.session {
            Some(_) => notice(Notice::Forbidden),
            None => log_in(visit, request),
        });
    }
    // With a login, only Soul2Web's own pages may change things or open sockets.
    let changes = !matches!(
        *request.method(),
        Method::GET | Method::HEAD | Method::OPTIONS
    );
    if (changes || wants_websocket(request)) && user.is_some() && !visit.origin_ok {
        return if public {
            Ok(None)
        } else {
            Err(notice(Notice::OtherSite))
        };
    }
    Ok(user)
}

pub async fn handle(
    core: &Arc<Core>,
    visit: &Visit,
    path: &str,
    request: Request<Incoming>,
) -> Response<Body> {
    let Some((id, rest)) = path.split_once('/') else {
        return redirect(&format!("{}/p/{path}/", visit.base));
    };
    // An editor is of one plugin; the answer says nothing about any other.
    if visit.editor.as_deref().is_some_and(|own| own != id) {
        return notice(Notice::OtherPlugin);
    }
    let Some(path) = clean_path(&format!("/{rest}")) else {
        return notice(Notice::BadPath);
    };
    // Without a login only public paths exist: every other request of any id gets the same
    // answer, which says nothing about the installed plugins.
    let logged_in = visit.session.is_some();
    let (plugin, manifest) = match find(core, id, logged_in).await {
        Ok((_, manifest)) if !logged_in && !is_public(&path, &manifest.public) => {
            return log_in(visit, &request);
        }
        Ok(found) => found,
        Err(_) if !logged_in => return log_in(visit, &request),
        Err(response) => return response,
    };
    let user = match entitled(visit, core, &manifest, &path, &request) {
        Ok(user) => user,
        Err(response) => return response,
    };
    let secret = visit
        .session
        .as_ref()
        .filter(|_| user.is_some())
        .map(|(secret, _)| secret.clone());
    let head = Head {
        base: format!("{}/p/{id}", visit.base),
        user,
        path,
        ..head(&request, visit.client)
    };
    let way = Way {
        core: Arc::clone(core),
        plugin,
        manifest,
        head,
        client: visit.client,
        secret,
        app: None,
        revision: 0,
    };
    // A download on the way ends with its login: its body, and the connection of a client that
    // does not take the body.
    let until = way.secret.is_some().then(|| (way.ended(), way.ended()));
    let response = pass(way, request).await;
    match until {
        Some((body_end, connection_end)) => {
            let mut response = response.map(|body| body.until(body_end));
            response.extensions_mut().insert(Login::new(connection_end));
            response
        }
        None => response,
    }
}

/// What a request's head says, whoever asks.
fn head(request: &Request<Incoming>, client: IpAddr) -> Head {
    Head {
        id: LAST_REQUEST.fetch_add(1, Ordering::Relaxed) + 1,
        method: request.method().as_str().to_owned(),
        query: request.uri().query().unwrap_or("").to_owned(),
        headers: headers(request),
        remote: client.to_string(),
        ..Head::default()
    }
}

/// Answers a request that is allowed: from the plugin's folders, or by the plugin.
async fn pass(way: Way, request: Request<Incoming>) -> Response<Body> {
    if let Some(response) = folder::serve(&way, &request).await {
        return response;
    }
    let way = Arc::new(way);
    let most = upload::most(&way, USUAL_BODY);
    let socket = wants_websocket(&request) && request.method() == Method::GET;
    let mut request = request;
    let upgrade = socket.then(|| hyper::upgrade::on(&mut request));
    let key = header_text(&request, "sec-websocket-key").map(str::to_owned);
    match upload::send(&way, request.into_body(), most, PIECE).await {
        Ok((reply, unread)) => answer::answer(way, reply, unread, upgrade.zip(key)).await,
        Err(response) => response,
    }
}
