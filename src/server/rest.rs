//! The JSON API of Soul2Web's own pages: login, sessions, plugins and their settings.

use std::sync::{Arc, PoisonError};
use std::time::Instant;

use hyper::body::Incoming;
use hyper::{Method, Request, Response, StatusCode};
use serde_json::{Value as Json, json};
use soul2web_api::User;

use super::body::{Body, header, json as reply, refuse};
use super::router::{Visit, header_text};
use crate::core::{ADMIN, Core, USE};
use crate::logic::auth::{Session, Who};
use crate::logic::headers::{cookie_name, is_json};
use crate::logic::net::editor_may;
use crate::logins;

mod plugins;
#[cfg(test)]
mod tests;

use plugins::Asking;
pub use plugins::PATIENCE;

/// The largest body of the API: a settings form.
const MOST: usize = 1 << 20;

/// Who is logged in; for an editor also the command that handed out its link.
fn who_json(core: &Core, who: &Who, command: &str, visit: &Visit) -> Json {
    json!({
        "user": {
            "name": who.name,
            "console": who.uuid.is_none(),
            "admin": core.allowed(who, ADMIN),
        },
        "editor": visit.editor,
        "command": command,
        "secure": visit.secure,
        "version": env!("CARGO_PKG_VERSION"),
    })
}

fn set_cookie(response: &mut Response<Body>, core: &Core, visit: &Visit, value: &str, age: u64) {
    let secure = if visit.secure { "; Secure" } else { "" };
    let cookie = format!(
        "{}={value}; Path={}/; Max-Age={age}; HttpOnly; SameSite=Strict{secure}",
        cookie_name(core.port(), visit.editor.is_some()),
        visit.base,
    );
    header(response, "set-cookie", &cookie);
}

/// The next frame of a body; `None` at its end.
pub async fn frame(body: &mut Incoming) -> Option<Result<bytes::Bytes, hyper::Error>> {
    loop {
        let next = std::future::poll_fn(|cx| {
            hyper::body::Body::poll_frame(std::pin::Pin::new(&mut *body), cx)
        });
        match next.await? {
            // Trailers carry nothing that matters here.
            Ok(frame) => {
                if let Ok(data) = frame.into_data() {
                    return Some(Ok(data));
                }
            }
            Err(e) => return Some(Err(e)),
        }
    }
}

async fn read_json(request: Request<Incoming>) -> Result<Json, Response<Body>> {
    let mut body = request.into_body();
    let mut bytes = Vec::new();
    let read = async {
        while let Some(piece) = frame(&mut body).await {
            let piece = piece.map_err(|_| "bad-request")?;
            if bytes.len() + piece.len() > MOST {
                return Err("too-large");
            }
            bytes.extend_from_slice(&piece);
        }
        Ok(())
    };
    match tokio::time::timeout(std::time::Duration::from_secs(30), read).await {
        Ok(Ok(())) => serde_json::from_slice(&bytes)
            .map_err(|_| refuse(StatusCode::BAD_REQUEST, "bad-request")),
        Ok(Err("too-large")) => Err(refuse(StatusCode::PAYLOAD_TOO_LARGE, "too-large")),
        _ => Err(refuse(StatusCode::BAD_REQUEST, "bad-request")),
    }
}

async fn login(core: &Core, visit: &Visit, request: Request<Incoming>) -> Response<Body> {
    let allowed = core
        .logins
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .allow(visit.client, Instant::now());
    if !allowed {
        return refuse(StatusCode::TOO_MANY_REQUESTS, "slow-down");
    }
    let agent = header_text(&request, "user-agent").unwrap_or("").to_owned();
    let body = match read_json(request).await {
        Ok(body) => body,
        Err(response) => return response,
    };
    let token = body.get("token").and_then(Json::as_str).unwrap_or_default();
    let life = core.life();
    let address = visit.client.to_string();
    let editor = visit.editor.as_deref();
    let redeemed = core
        .auth()
        .redeem(token, editor, Instant::now(), life, &address, &agent);
    let Some((secret, session, path)) = redeemed else {
        return refuse(StatusCode::UNAUTHORIZED, "link-spent");
    };
    let Session { who, command, .. } = session;
    let age = core.config.session_hours * 3600;
    let age = age.max(7 * 24 * 3600);
    // Also without the right to it now: the link is spent and the session is there.
    logins::opened(core, &who, editor, &address, &agent);
    // Without the right the session is there, but holds only once the right is back.
    if !core.allowed(&who, USE) {
        let why = if core.resting(&who) {
            "resting"
        } else {
            "login"
        };
        let mut response = refuse(StatusCode::UNAUTHORIZED, why);
        set_cookie(&mut response, core, visit, &secret, age);
        return response;
    }
    let mut answer = who_json(core, &who, &command, visit);
    if let Json::Object(fields) = &mut answer {
        fields.insert("path".to_owned(), json!(path));
    }
    let mut response = reply(StatusCode::OK, &answer);
    set_cookie(&mut response, core, visit, &secret, age);
    response
}

fn sessions(core: &Core, secret: &str, session: &Session) -> Response<Body> {
    let now = Instant::now();
    let admin = core.allowed(&session.who, ADMIN);
    let only = (!admin).then_some(&session.who);
    let own = core.auth().session(secret, now, core.life(), false);
    let list: Vec<Json> = core
        .auth()
        .sessions(only, now, core.life())
        .iter()
        .map(|s| {
            json!({
                "id": s.id,
                "name": s.who.name,
                "editor": s.editor,
                "address": s.address,
                "agent": s.agent,
                "age": now.saturating_duration_since(s.created).as_secs(),
                "idle": now.saturating_duration_since(s.used).as_secs(),
                "current": own.as_ref().is_some_and(|o| o.id == s.id),
            })
        })
        .collect();
    reply(StatusCode::OK, &json!({ "sessions": list }))
}

/// The body of a request that changes something. It may take long to arrive: the login is
/// asked again after it.
async fn read_change(
    core: &Core,
    secret: &str,
    request: Request<Incoming>,
) -> Result<Json, Response<Body>> {
    let body = read_json(request).await?;
    if !core.holds(secret, USE) {
        return Err(refuse(StatusCode::UNAUTHORIZED, "login"));
    }
    Ok(body)
}

async fn end_session(core: &Core, who: &Who, body: &Json) -> Response<Body> {
    let id = body.get("id").and_then(Json::as_u64);
    let admin = core.allowed(who, ADMIN);
    let ended = core
        .auth()
        .revoke(|s| Some(s.id) == id && (admin || s.who.uuid == who.uuid));
    reply(StatusCode::OK, &json!({ "ended": ended }))
}

pub async fn handle(
    core: &Arc<Core>,
    visit: &Visit,
    path: &str,
    request: Request<Incoming>,
) -> Response<Body> {
    let get = request.method() == Method::GET;
    // Asked first: an editor learns nothing about what else there is.
    let outside = visit
        .editor
        .as_deref()
        .is_some_and(|own| path != "login" && !editor_may(own, path, get));
    if !get && request.method() != Method::POST {
        return refuse(StatusCode::METHOD_NOT_ALLOWED, "not-allowed");
    }
    // Changes only from Soul2Web's own pages, also the login.
    if !get && !visit.origin_ok {
        return refuse(StatusCode::FORBIDDEN, "origin");
    }
    // A plugin's page has that origin too, and its forms need no script. Also without a body.
    if !get && !header_text(&request, "content-type").is_some_and(is_json) {
        return refuse(StatusCode::UNSUPPORTED_MEDIA_TYPE, "content-type");
    }
    if path == "login" && !get {
        return login(core, visit, request).await;
    }
    let Some((secret, session)) = &visit.session else {
        let why = if visit.resting { "resting" } else { "login" };
        return refuse(StatusCode::UNAUTHORIZED, why);
    };
    if outside {
        return refuse(StatusCode::FORBIDDEN, "editor-only");
    }
    let language = request
        .uri()
        .query()
        .and_then(|q| q.split('&').find_map(|p| p.strip_prefix("lang=")))
        .map_or("en", |l| if l == "de" { "de" } else { "en" });
    let user = User {
        uuid: session.who.uuid.map(soulshale_plugin::Uuid::from_u128),
        name: session.who.name.clone(),
    };
    match (path, get) {
        ("session", true) => {
            let answer = who_json(core, &session.who, &session.command, visit);
            reply(StatusCode::OK, &answer)
        }
        ("sessions", true) => sessions(core, secret, session),
        ("sessions/end", false) => match read_change(core, secret, request).await {
            Ok(body) => end_session(core, &session.who, &body).await,
            Err(response) => response,
        },
        ("logout", false) => {
            let mut auth = core.auth();
            // Logging out takes the links that were not used; disconnecting an editor only
            // its own.
            match &session.editor {
                Some(plugin) => {
                    auth.revoke_editor(session.who.uuid, plugin);
                }
                None => {
                    auth.revoke(|s| s.id == session.id);
                    auth.drop_links(session.who.uuid);
                }
            }
            drop(auth);
            let mut response = reply(StatusCode::OK, &json!({}));
            set_cookie(&mut response, core, visit, "", 0);
            response
        }
        ("plugins", true) => plugins::list(core, &session.who, language).await,
        _ => match path.strip_prefix("plugins/") {
            Some(id) if get => plugins::settings(core, &session.who, &user, id, language).await,
            Some(id) => match read_change(core, secret, request).await {
                Ok(body) => {
                    let asking = Asking {
                        who: &session.who,
                        secret,
                        user: &user,
                        lang: language,
                    };
                    plugins::save(core, &asking, id, &body).await
                }
                Err(response) => response,
            },
            None => refuse(StatusCode::NOT_FOUND, "unknown"),
        },
    }
}
