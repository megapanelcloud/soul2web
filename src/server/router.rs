//! Who asks, for what, and whether they may at all.

use std::convert::Infallible;
use std::net::IpAddr;
use std::sync::{Arc, PoisonError};
use std::time::Instant;

use hyper::body::Incoming;
use hyper::header::{self, HeaderName};
use hyper::{Method, Request, Response, StatusCode};

use super::apps::{self, Site};
use super::body::{Body, header as add, redirect, text};
use super::{proxy, rest, ui};
use crate::core::{Core, GAME_PORT_PATH, USE};
use crate::logic::auth::Session;
use crate::logic::headers::{cookie, cookie_name};
use crate::logic::net::{client_address, same_origin};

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
    /// What the browser's path has before Soul2Web's (`""`, `/web`).
    pub base: String,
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
fn session(core: &Core, request: &Request<Incoming>) -> Result<(String, Session), bool> {
    let name = cookie_name(core.port());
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
        .ok_or(false)?;
    // Asked anew with every request: rights may be gone meanwhile.
    if core.allowed(&session.who, USE) {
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

fn visit(
    core: &Core,
    peer: IpAddr,
    client: IpAddr,
    base: &str,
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
    let session = session(core, request);
    Visit {
        client,
        secure,
        base: base.to_owned(),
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
    Ok(match front {
        Front::Web => route(core, peer, false, request).await,
        Front::Game => route(core, peer, true, request).await,
        Front::App(site) => apps::handle(core, site, peer, request).await,
    })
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
    let visit = visit(&core, peer, client, &base, &request);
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
