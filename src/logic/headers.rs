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

/// Whether a `Content-Type` names JSON; parameters such as a charset may follow. A form of any
/// page can send a body that reads as JSON, but not under this type: that takes a script, and a
/// browser asks first before a script sends it to another origin.
pub fn is_json(content_type: &str) -> bool {
    let kind = content_type.split(';').next().unwrap_or_default();
    kind.trim().eq_ignore_ascii_case("application/json")
}

/// The policy of a plugin's answer that brings none: nothing from elsewhere, no inline scripts.
pub const PLUGIN_POLICY: &str = "default-src 'self'; script-src 'self'; style-src 'self' \
     'unsafe-inline'; img-src 'self' data: blob:; media-src 'self' blob:; object-src 'none'; \
     base-uri 'self'; frame-ancestors 'self'";

/// What no plugin can take away from its pages below `/p/`, where a script acts as whoever is
/// logged in: only script files served from this address run, no inline script. Sent as a second
/// policy, so a browser holds a page to this and to the plugin's own.
pub const MINIMUM_POLICY: &str = "script-src 'self' 'wasm-unsafe-eval'; worker-src 'self' blob:; \
     object-src 'none'; base-uri 'self'; form-action 'self'; frame-ancestors 'self'";

/// The policy of Soul2Web's own pages.
pub const OWN_POLICY: &str = "default-src 'none'; script-src 'self'; style-src 'self'; \
     img-src 'self' data:; connect-src 'self'; base-uri 'none'; form-action 'self'; \
     frame-ancestors 'none'";

/// Soul2Web's cookie. Cookies are shared by all ports of a host, so the port is in the name.
/// An editor's cookie has a name of its own (and the editor's path), so that it neither
/// replaces nor extends the login the browser already has.
pub fn cookie_name(port: u16, editor: bool) -> String {
    let kind = if editor { "editor_" } else { "" };
    format!("soul2web_{kind}{port}")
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
    // A name that only differs by prefix or case must not slip through. Without a name, a
    // browser could read the value as one.
    if name.trim().is_empty() || name.to_ascii_lowercase().contains("soul2web") {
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

/// Who an answer goes to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reader {
    /// Somebody logged in to Soul2Web: other sites and ports may not load it.
    LoggedIn,
    /// Nobody in particular, on a public path of Soul2Web's address.
    Anonymous,
    /// A visitor of the plugin's own address, which is all the plugin's: no rules of Soul2Web
    /// about what its pages load or who frames them.
    OwnAddress,
}

/// What of a plugin's response headers reaches the browser. `guarded`: the answer is held to
/// [`MINIMUM_POLICY`], whatever the plugin says.
pub fn from_plugin(
    headers: &[(String, String)],
    base: &str,
    reader: Reader,
    guarded: bool,
) -> Vec<(String, String)> {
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
    let defaults: &[(&str, &str)] = match reader {
        Reader::OwnAddress => &[],
        Reader::Anonymous => &[
            ("content-security-policy", PLUGIN_POLICY),
            ("referrer-policy", "same-origin"),
        ],
        Reader::LoggedIn => &[
            ("content-security-policy", PLUGIN_POLICY),
            ("referrer-policy", "same-origin"),
            ("cross-origin-resource-policy", "same-origin"),
        ],
    };
    for &(name, value) in defaults {
        if !has(&out, name) {
            out.push((name.to_owned(), value.to_owned()));
        }
    }
    if guarded {
        let minimum = (
            "content-security-policy".to_owned(),
            MINIMUM_POLICY.to_owned(),
        );
        out.push(minimum);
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
        assert_eq!(cookie_name(80, false), "soul2web_80");
        assert_eq!(
            without_session(&format!("{}=x", cookie_name(80, true))),
            None
        );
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
        assert_eq!(keep("=soul2web_7160=fixed"), None);
        assert_eq!(keep(" =x; Path=/"), None);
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
            Reader::Anonymous,
            false,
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
        let csp = [pair("content-security-policy", "default-src *")];
        let own = from_plugin(&csp, "/p/x", Reader::Anonymous, false);
        assert_eq!(own[0].1, "default-src *");
    }

    #[test]
    fn who_reads_decides_what_is_added() {
        let added = |reader| -> Vec<String> {
            let out = from_plugin(&[], "", reader, false);
            out.into_iter().map(|(name, _)| name).collect()
        };
        assert_eq!(added(Reader::OwnAddress), ["x-content-type-options"]);
        assert_eq!(added(Reader::LoggedIn).len(), 4);
        assert!(added(Reader::LoggedIn).contains(&"cross-origin-resource-policy".to_owned()));
        let cookie = [("set-cookie".to_owned(), "a=1; Path=/x".to_owned())];
        let out = from_plugin(&cookie, "", Reader::OwnAddress, false);
        assert_eq!(out[0].1, "a=1; Path=/x");
    }

    #[test]
    fn a_plugin_cannot_loosen_the_minimum() {
        let pair = |n: &str, v: &str| (n.to_owned(), v.to_owned());
        let loose = "default-src * 'unsafe-inline' 'unsafe-eval'";
        let policies = |sent: &[(String, String)], guarded| -> Vec<String> {
            let out = from_plugin(sent, "/p/x", Reader::LoggedIn, guarded);
            out.into_iter()
                .filter(|(name, _)| name == "content-security-policy")
                .map(|(_, value)| value)
                .collect()
        };
        let sent = [pair("Content-Security-Policy", loose)];
        // A browser holds a page to every policy it gets.
        assert_eq!(policies(&sent, true), [loose, MINIMUM_POLICY]);
        assert_eq!(policies(&sent, false), [loose]);
        assert_eq!(policies(&[], true), [PLUGIN_POLICY, MINIMUM_POLICY]);
        let scripts = MINIMUM_POLICY.split(';').next().unwrap();
        for never in ["'unsafe-inline'", "'unsafe-eval'", "*", "data:", "blob:"] {
            assert!(!scripts.contains(never), "{never}");
        }
    }
}
