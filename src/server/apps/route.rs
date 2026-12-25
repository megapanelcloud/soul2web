//! A request on a plugin's own address: its limits, then the plugin. Nothing of Soul2Web's own
//! is served there and no login is looked at.

use std::net::IpAddr;
use std::sync::Arc;

use hyper::body::Incoming;
use hyper::{Method, Request, Response, StatusCode};

use super::Site;
use crate::core::Core;
use crate::logic::apps::Wanted;
use crate::logic::headers::MINIMUM_POLICY;
use crate::logic::net::client_address;
use crate::server::body::{Body, header, redirect, text};
use crate::server::proxy;
use crate::server::router::{below, header_text, lines, note_proxy};

/// Too many requests. A person who opens a page gets the app's page for this, which asks again.
/// `guarded`: it is held to the minimum policy like the plugin's other pages.
fn busy(rules: &Wanted, guarded: bool, request: &Request<Incoming>) -> Response<Body> {
    let page = request.method() == Method::GET
        && !rules.busy_page.is_empty()
        && header_text(request, "accept").is_some_and(|a| a.contains("text/html"));
    let mut response = if page {
        let mut response = Response::new(Body::Full(Some(rules.busy_page.clone())));
        *response.status_mut() = StatusCode::TOO_MANY_REQUESTS;
        for (name, value) in [
            ("content-type", "text/html; charset=utf-8"),
            ("cache-control", "no-store"),
            ("x-content-type-options", "nosniff"),
            ("refresh", "3"),
        ] {
            header(&mut response, name, value);
        }
        if guarded {
            header(&mut response, "content-security-policy", MINIMUM_POLICY);
        }
        response
    } else {
        text(StatusCode::TOO_MANY_REQUESTS, "Too many requests.")
    };
    header(&mut response, "retry-after", "1");
    response
}

pub async fn handle(
    core: Arc<Core>,
    site: Arc<Site>,
    peer: IpAddr,
    request: Request<Incoming>,
) -> Response<Body> {
    let forwarded = lines(&request, "x-forwarded-for");
    note_proxy(&core, peer, &forwarded);
    let client = client_address(peer, &forwarded, &core.config.trusted_proxies);
    let rules = site.rules();
    if !site.allow(client) {
        let guarded = proxy::guarded(&core, &site.plugin, Some(&site));
        return busy(&rules, guarded, &request);
    }
    let base = rules.base();
    let Some(path) = below(request.uri().path(), base).map(str::to_owned) else {
        return redirect(&format!("{base}/"));
    };
    proxy::app(&core, &site, client, &path, request).await
}
