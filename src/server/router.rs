//! Who asks, for what, and whether they may at all.

use std::convert::Infallible;
use std::net::IpAddr;
use std::sync::{Arc, PoisonError};
use std::time::Instant;

use hyper::body::Incoming;
use hyper::header::{self, HeaderName};
use hyper::{Method, Request, Response, StatusCode};
use soulshale_plugin::warn;

use super::apps::{self, Site};
use super::body::{Body, header as add, redirect, text};
use super::{page, proxy, rest, ui};
use crate::core::{Core, GAME_PORT_PATH, USE};
use crate::logic::auth::Session;
use crate::logic::headers::{cookie, cookie_name};
use crate::logic::net::{client_address, editor_path, same_origin, unlisted_proxy};
use crate::logins;

/// Where a connection came in.
#[derive(Clone)]
pub enum Front {
    /// Soul2Web's own port.
    Web,
    /// The Minecraft port.
    Game,
    /// A plugin's own address.
    App(Arc<Site>),
}

/// What is known about a request before it is answered.
pub struct Visit {
    pub client: IpAddr,
    /// The browser speaks HTTPS to a proxy.
    pub secure: bool,
    /// What the browser's path has before Soul2Web's (`""`, `/web`, `/editor/<plugin>`).
    pub base: String,
    /// The plugin whose editor the request is below, `/editor/<plugin>/`. Only a session of
    /// that editor counts there, and it counts nowhere else.
    pub editor: Option<String>,
    /// The valid session and its secret.
    pub session: Option<(String, Session)>,
    /// `Origin` is this web server's own.
    pub origin_ok: bool,
    /// There is a session, but its player is away for too long.
    pub resting: bool,
}

pub fn header_text<'a>(request: &'a Request<Incoming>, name: &str) -> Option<&'a str> {
    let name: HeaderName = name.parse().ok()?;
    request.headers().get(name)?.to_str().ok()
}

/// The session of a request and whether it may be used; `Err(true)` when it only rests
/// because its player is not in the game.
fn session(
    core: &Core,
    editor: Option<&str>,
    request: &Request<Incoming>,
) -> Result<(String, Session), bool> {
    let name = cookie_name(core.port(), editor.is_some());
    let secret = request
        .headers()
        .get_all(header::COOKIE)
        .iter()
        .find_map(|v| cookie(v.to_str().ok()?, &name))
        .ok_or(false)?
        .to_owned();
    let session = core
        .auth()
        .session(&secret, Instant::now(), core.life(), true)
        // Whatever cookie the secret came in: an editor's holds in its own editor only.
        .filter(|s| s.editor.as_deref() == editor)
        .ok_or(false)?;
    // Asked anew with every request: rights may be gone meanwhile.
    if core.allowed(&session.who, USE) {
        if let Some(uuid) = session.who.uuid {
            logins::tell(core, uuid, true);
        }
        Ok((secret, session))
    } else {
        Err(core.resting(&session.who))
    }
}

/// Every line of a header; one that is no text stands for an unknown value.
pub fn lines<'a>(request: &'a Request<Incoming>, name: &str) -> Vec<&'a str> {
    let values = request.headers().get_all(name).iter();
    values.map(|v| v.to_str().unwrap_or("?")).collect()
}

/// Says which proxy is missing in `web.trusted-proxies`.
pub fn note_proxy(core: &Core, peer: IpAddr, forwarded: &[&str]) {
    let Some(proxy) = unlisted_proxy(peer, forwarded, &core.config.trusted_proxies) else {
        return;
    };
    if core.proxy_warnings.first(proxy) {
        warn!(
            "a request from {proxy} carries X-Forwarded-For, but {proxy} is not in \
             web.trusted-proxies: the header is ignored, and all who come through it count as \
             {proxy}. If that is your reverse proxy, set trusted-proxies = [\"{proxy}\"] in \
             config.toml and restart. Only list your own reverse proxy, not a tunnel, NAT or Docker \
             gateway that visitors come through: whoever is listed can claim any address"
        );
    }
}

fn visit(
    core: &Core,
    peer: IpAddr,
    client: IpAddr,
    base: String,
    editor: Option<String>,
    request: &Request<Incoming>,
) -> Visit {
    let config = &core.config;
    let trusted = config.trusted_proxies.iter().any(|n| n.contains(peer));
    let host = header_text(request, "host");
    let public = config.public.as_ref();
    // The last line is the proxy's own.
    let proto = lines(request, "x-forwarded-proto").pop();
    let secure = (trusted && proto == Some("https"))
        || public.is_some_and(|p| {
            p.secure && host.is_some_and(|h| h.eq_ignore_ascii_case(&p.authority))
        });
    let origin = header_text(request, "origin");
    let session = session(core, editor.as_deref(), request);
    Visit {
        client,
        secure,
        base,
        editor,
        resting: session.as_ref().is_err_and(|resting| *resting),
        session: session.ok(),
        origin_ok: same_origin(origin, host, public),
    }
}

/// The path below the base; `None` for the base itself, which needs its trailing slash.
pub fn below<'a>(path: &'a str, base: &str) -> Option<&'a str> {
    match path.strip_prefix(base) {
        Some("") => None,
        Some(rest) if rest.starts_with('/') => Some(rest),
        // A proxy that strips the sub-path.
        _ => Some(path),
    }
}

pub async fn handle(
    core: Arc<Core>,
    peer: IpAddr,
    front: Front,
    request: Request<Incoming>,
) -> Result<Response<Body>, Infallible> {
    // Read first: a page that says why there is none is made for who asked.
    let own = |name| header_text(&request, name).map(str::to_owned);
    let (accept, language) = (own("accept"), own("accept-language"));
    let response = match front {
        Front::Web => route(core, peer, false, request).await,
        Front::Game => route(core, peer, true, request).await,
        Front::App(site) => apps::handle(core, site, peer, request).await,
    };
    Ok(page::dress(
        response,
        accept.as_deref(),
        language.as_deref(),
    ))
}

async fn route(
    core: Arc<Core>,
    peer: IpAddr,
    game_port: bool,
    request: Request<Incoming>,
) -> Response<Body> {
    let public_path = core.config.public.as_ref().map_or("", |p| p.path.as_str());
    let base = match public_path {
        "" if game_port => GAME_PORT_PATH,
        path => path,
    }
    .to_owned();
    let forwarded = lines(&request, "x-forwarded-for");
    note_proxy(&core, peer, &forwarded);
    let client = client_address(peer, &forwarded, &core.config.trusted_proxies);
    let allowed = core
        .rates
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .allow(client, Instant::now());
    if !allowed {
        let mut response = text(StatusCode::TOO_MANY_REQUESTS, "Too many requests.");
        add(&mut response, "retry-after", "1");
        return response;
    }
    let Some(path) = below(request.uri().path(), &base).map(str::to_owned) else {
        return redirect(&format!("{base}/"));
    };
    let (editor, base, path) = match path.strip_prefix("/editor/") {
        None => (None, base, path),
        Some(rest) => match editor_path(rest) {
            Some((id, Some(below))) => (
                Some(id.to_owned()),
                format!("{base}/editor/{id}"),
                below.to_owned(),
            ),
            Some((id, None)) => return redirect(&format!("{base}/editor/{id}/")),
            None => return text(StatusCode::NOT_FOUND, "Not found."),
        },
    };
    let visit = visit(&core, peer, client, base, editor, &request);
    if let Some(api) = path.strip_prefix("/api/") {
        return rest::handle(&core, &visit, api, request).await;
    }
    if let Some(plugin) = path.strip_prefix("/p/") {
        return proxy::handle(&core, &visit, plugin, request).await;
    }
    if !matches!(*request.method(), Method::GET | Method::HEAD) {
        return text(StatusCode::METHOD_NOT_ALLOWED, "Not allowed.");
    }
    ui::asset(&path, header_text(&request, "if-none-match"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_below_a_sub_path() {
        assert_eq!(below("/web", "/web"), None);
        assert_eq!(below("/web/api/x", "/web"), Some("/api/x"));
        assert_eq!(below("/api/x", "/web"), Some("/api/x"));
        assert_eq!(below("/webx", "/web"), Some("/webx"));
        assert_eq!(below("/", ""), Some("/"));
    }
}
