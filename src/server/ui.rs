//! Soul2Web's own pages: everything is inside the plugin, nothing is loaded from elsewhere.

use hyper::{Response, StatusCode};

use super::body::{Body, header, own, text};

/// Path, content type and bytes.
const ASSETS: [(&str, &str, &[u8]); 8] = [
    (
        "/",
        "text/html; charset=utf-8",
        include_bytes!("../../web/index.html"),
    ),
    (
        "/ui/texts.js",
        "text/javascript; charset=utf-8",
        include_bytes!("../../web/texts.js"),
    ),
    (
        "/ui/form.js",
        "text/javascript; charset=utf-8",
        include_bytes!("../../web/form.js"),
    ),
    (
        "/ui/app.js",
        "text/javascript; charset=utf-8",
        include_bytes!("../../web/app.js"),
    ),
    (
        "/ui/style.css",
        "text/css; charset=utf-8",
        include_bytes!("../../web/style.css"),
    ),
    (
        "/ui/plugin.css",
        "text/css; charset=utf-8",
        include_bytes!("../../web/plugin.css"),
    ),
    (
        "/ui/icon.png",
        "image/png",
        include_bytes!("../../docs/images/icon.png"),
    ),
    // Browsers ask for this on pages that name no icon, plugin pages included.
    (
        "/favicon.ico",
        "image/png",
        include_bytes!("../../docs/images/icon.png"),
    ),
];

pub fn asset(path: &str, known: Option<&str>) -> Response<Body> {
    let Some((_, content_type, bytes)) = ASSETS.iter().find(|(p, ..)| *p == path) else {
        return text(StatusCode::NOT_FOUND, "Not found.");
    };
    // Changes with every release.
    let tag = format!("\"{}-{:x}\"", env!("CARGO_PKG_VERSION"), bytes.len());
    let mut response = if known == Some(tag.as_str()) {
        own(StatusCode::NOT_MODIFIED, content_type, Vec::new())
    } else {
        own(StatusCode::OK, content_type, bytes.to_vec())
    };
    response.headers_mut().remove("cache-control");
    header(&mut response, "cache-control", "no-cache");
    header(&mut response, "etag", &tag);
    response
}
