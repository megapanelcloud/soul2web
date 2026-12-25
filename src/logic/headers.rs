//! Which headers pass between a browser and a plugin.

/// Response headers a plugin may not set: they reach beyond its own pages, or the server sets
/// them.
const DROPPED: [&str; 9] = [
    "connection",
    "content-length",
    "transfer-encoding",
    "upgrade",
    "keep-alive",
    "service-worker-allowed",
    "clear-site-data",
    "strict-transport-security",
    "access-control-allow-credentials",
];

/// The policy of a plugin's answer that brings none: nothing from elsewhere, no inline scripts.
pub const PLUGIN_POLICY: &str = "default-src 'self'; script-src 'self'; style-src 'self' \
     'unsafe-inline'; img-src 'self' data: blob:; media-src 'self' blob:; object-src 'none'; \
     base-uri 'self'; frame-ancestors 'self'";

/// The policy of Soul2Web's own pages.
pub const OWN_POLICY: &str = "default-src 'none'; script-src 'self'; style-src 'self'; \
     img-src 'self' data:; connect-src 'self'; base-uri 'none'; form-action 'self'; \
     frame-ancestors 'none'";

/// Soul2Web's cookie. Cookies are shared by all ports of a host, so the port is in the name.
pub fn cookie_name(port: u16) -> String {
    format!("soul2web_{port}")
}

/// The value of a cookie in a `Cookie` header.
pub fn cookie<'a>(header: &'a str, name: &str) -> Option<&'a str> {
    header
        .split(';')
        .filter_map(|pair| pair.trim().split_once('='))
        .find(|(n, _)| *n == name)
        .map(|(_, v)| v)
}

/// A `Cookie` header without Soul2Web's cookies; `None` when nothing is left.
pub fn without_session(header: &str) -> Option<String> {
    let kept: Vec<&str> = header
        .split(';')
        .map(str::trim)
        .filter(|pair| !pair.is_empty() && !pair.starts_with("soul2web_"))
        .collect();
    (!kept.is_empty()).then(|| kept.join("; "))
}

/// A plugin's `Set-Cookie`, kept below its own path; `None` for one that names Soul2Web's.
pub fn plugin_cookie(value: &str, base: &str) -> Option<String> {
    let mut parts = value.split(';').map(str::trim);
    let pair = parts.next()?;
    let (name, _) = pair.split_once('=')?;
    // A name that only differs by prefix or case must not slip through.
    if name.trim().to_ascii_lowercase().contains("soul2web") {
        return None;
    }
    let own = format!("{base}/");
    let mut out = vec![pair.to_owned()];
    let mut path = None;
    for part in parts.filter(|p| !p.is_empty()) {
        let (key, value) = part.split_once('=').unwrap_or((part, ""));
        match key.to_ascii_lowercase().as_str() {
            "path" => path = Some(value.to_owned()),
            "domain" => {}
            _ => out.push(part.to_owned()),
        }
    }
    let inside = |p: &String| p.starts_with(&own) && !p.contains("..");
    out.push(format!("Path={}", path.filter(inside).unwrap_or(own)));
    Some(out.join("; "))
}

/// What of a plugin's response headers reaches the browser.
pub fn from_plugin(headers: &[(String, String)], base: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = headers
        .iter()
        .map(|(name, value)| (name.to_ascii_lowercase(), value.clone()))
        .filter(|(name, _)| !DROPPED.contains(&name.as_str()))
        .filter_map(|(name, value)| {
            if name == "set-cookie" {
                plugin_cookie(&value, base).map(|v| (name, v))
            } else {
                Some((name, value))
            }
        })
        .collect();
    let has = |out: &[(String, String)], name: &str| out.iter().any(|(n, _)| n == name);
    for (name, value) in [
        ("content-security-policy", PLUGIN_POLICY),
        ("referrer-policy", "same-origin"),
    ] {
        if !has(&out, name) {
            out.push((name.to_owned(), value.to_owned()));
        }
    }
    out.retain(|(name, _)| name != "x-content-type-options");
    out.push(("x-content-type-options".to_owned(), "nosniff".to_owned()));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_session_cookie_never_reaches_a_plugin() {
        let header = "a=1; soul2web_7160=secret; b=2";
        assert_eq!(without_session(header).as_deref(), Some("a=1; b=2"));
        assert_eq!(without_session("soul2web_80=x"), None);
        assert_eq!(cookie(header, "soul2web_7160"), Some("secret"));
        assert_eq!(cookie(header, "soul2web_1"), None);
    }

    #[test]
    fn plugin_cookies_stay_below_the_plugin() {
        let keep = |v| plugin_cookie(v, "/p/shop");
        assert_eq!(
            keep("a=1; Path=/; Domain=x.com; HttpOnly").unwrap(),
            "a=1; HttpOnly; Path=/p/shop/"
        );
        assert_eq!(keep("a=1; path=/p/shop/x").unwrap(), "a=1; Path=/p/shop/x");
        assert_eq!(keep("a=1; Path=/p/shop/../").unwrap(), "a=1; Path=/p/shop/");
        assert_eq!(keep("soul2web_7160=fixed"), None);
        assert_eq!(keep("__Host-Soul2Web_1=fixed"), None);
        assert_eq!(keep("novalue"), None);
    }

    #[test]
    fn headers_that_reach_further_are_dropped() {
        let pair = |n: &str, v: &str| (n.to_owned(), v.to_owned());
        let out = from_plugin(
            &[
                pair("Service-Worker-Allowed", "/"),
                pair("Content-Type", "text/html"),
                pair("X-Content-Type-Options", "sniff"),
                pair("Content-Length", "3"),
            ],
            "/p/x",
        );
        let names: Vec<&str> = out.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(
            names,
            [
                "content-type",
                "content-security-policy",
                "referrer-policy",
                "x-content-type-options"
            ]
        );
        let own = from_plugin(&[pair("content-security-policy", "default-src *")], "/p/x");
        assert_eq!(own[0].1, "default-src *");
    }
}
