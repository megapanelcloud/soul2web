//! Requests for files of a plugin's folders, answered without the plugin.

use std::sync::Arc;

use hyper::body::Incoming;
use hyper::{Method, Request, Response, StatusCode};
use tokio::sync::Semaphore;

use super::{Way, header_text};
use crate::logic::folders::{accepts_gzip, mount};
use crate::logic::headers::from_plugin;
use crate::server::body::{Body, header};
use crate::server::files::{self, Asked};

/// The answer from a folder; `None` when the plugin has to answer.
pub async fn serve(way: &Way, request: &Request<Incoming>) -> Option<Response<Body>> {
    let head_only = request.method() == Method::HEAD;
    if !head_only && request.method() != Method::GET {
        return None;
    }
    // A sandboxed plugin may not read files; it must not have them read for it.
    if way.plugin.sandboxed {
        return None;
    }
    let (folder, rest) = mount(&way.manifest.folders, &way.head.path)?;
    let asked = Asked {
        head_only,
        known: header_text(request, "if-none-match").map(str::to_owned),
        gzip: header_text(request, "accept-encoding").is_some_and(accepts_gzip),
    };
    let reads: &Arc<Semaphore> = way.app.as_ref().map_or(&way.core.reads, |s| &s.reads);
    let served = files::serve(folder, rest, asked, reads).await?;
    let mut response = Response::new(served.body);
    *response.status_mut() =
        StatusCode::from_u16(served.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    let sent = from_plugin(&served.headers, &way.head.base, way.reader(), way.guarded());
    for (name, value) in sent {
        header(&mut response, &name, &value);
    }
    // What a plugin may not set, the length, is known here.
    let length = served.headers.iter().find(|(n, _)| n == "content-length");
    if let Some((name, value)) = length {
        header(&mut response, name, value);
    }
    Some(response)
}
