//! A request on a plugin's own address: nobody is logged in, and only what the address allows
//! reaches the plugin.

use std::net::IpAddr;
use std::sync::Arc;
use std::time::Duration;

use hyper::body::Incoming;
use hyper::{Method, Request, Response, StatusCode};
use soul2web_api::protocol::Head;

use super::{Way, failed, head, pass, plain_page, wants_websocket};
use crate::core::Core;
use crate::logic::apps::Wanted;
use crate::logic::net::{clean_path, is_public};
use crate::server::apps::Site;
use crate::server::body::{Body, header};
use crate::server::rest::PATIENCE;

fn under(path: &str, prefixes: &[String]) -> bool {
    prefixes.iter().any(|p| path.starts_with(p.as_str()))
}

/// Why the address does not pass a request on, whatever the plugin would say.
fn refused(rules: &Wanted, path: &str, request: &Request<Incoming>) -> Option<Response<Body>> {
    if !rules.only.is_empty() && !is_public(path, &rules.only) {
        return Some(plain_page(StatusCode::NOT_FOUND, "Not found."));
    }
    let reads = matches!(
        *request.method(),
        Method::GET | Method::HEAD | Method::OPTIONS
    );
    if !rules.interactive && (!reads || wants_websocket(request)) {
        let mut response = plain_page(StatusCode::METHOD_NOT_ALLOWED, "Not allowed.");
        header(&mut response, "allow", "GET, HEAD, OPTIONS");
        return Some(response);
    }
    None
}

pub async fn app(
    core: &Arc<Core>,
    site: &Arc<Site>,
    client: IpAddr,
    path: &str,
    request: Request<Incoming>,
) -> Response<Body> {
    let Some(path) = clean_path(path) else {
        return plain_page(StatusCode::BAD_REQUEST, "Bad path.");
    };
    let rules = site.rules();
    if let Some(response) = refused(&rules, &path, &request) {
        return response;
    }
    let Some(plugin) = core.directory.get(&site.plugin) else {
        return plain_page(StatusCode::SERVICE_UNAVAILABLE, "Not there right now.");
    };
    let wait = Duration::from_secs(core.config.limits.call_timeout_seconds);
    let manifest = match plugin.manifest_soon(PATIENCE, wait).await {
        Ok(manifest) => manifest,
        Err(e) => return failed(&e),
    };
    // An upload the plugin takes for its own people is not one for everybody.
    let closed = under(&path, &manifest.uploads) && !under(&path, &rules.uploads);
    if !manifest.web || closed || !core.trusted(&plugin.id, plugin.sandboxed) {
        return plain_page(StatusCode::NOT_FOUND, "Not found.");
    }
    let head = Head {
        base: rules.base().to_owned(),
        path,
        own_address: true,
        ..head(&request, client)
    };
    let way = Way {
        core: Arc::clone(core),
        plugin,
        manifest,
        head,
        client,
        secret: None,
        app: Some(Arc::clone(site)),
    };
    pass(way, request).await
}
