//! Addresses, origins and paths: who a client is and what it may ask for.

use std::net::{IpAddr, Ipv6Addr};
use std::sync::atomic::{AtomicBool, Ordering};

/// An address or a network such as `10.0.0.0/8`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Network {
    address: IpAddr,
    bits: u8,
}

/// `::ffff:127.0.0.1` is 127.0.0.1.
pub fn canonical(address: IpAddr) -> IpAddr {
    address.to_canonical()
}

impl Network {
    pub fn parse(text: &str) -> Option<Network> {
        let (address, bits) = match text.trim().split_once('/') {
            Some((address, bits)) => (address, Some(bits.parse::<u8>().ok()?)),
            None => (text.trim(), None),
        };
        let address: IpAddr = address.parse().ok()?;
        let width = if address.is_ipv4() { 32 } else { 128 };
        let bits = bits.unwrap_or(width);
        (bits <= width).then_some(Network { address, bits })
    }

    pub fn contains(&self, other: IpAddr) -> bool {
        fn number(address: IpAddr) -> (u128, u32) {
            match address {
                IpAddr::V4(a) => (u128::from(u32::from(a)), 32),
                IpAddr::V6(a) => (u128::from(a), 128),
            }
        }
        let (mine, width) = number(self.address);
        let (theirs, other_width) = number(canonical(other));
        let shift = width - u32::from(self.bits);
        width == other_width
            && mine.checked_shr(shift).unwrap_or(0) == theirs.checked_shr(shift).unwrap_or(0)
    }
}

/// This machine and local networks: a reverse proxy there has all its visitors from one address.
pub fn is_local(address: IpAddr) -> bool {
    match canonical(address) {
        IpAddr::V4(a) => a.is_loopback() || a.is_private() || a.is_link_local(),
        IpAddr::V6(a) => a.is_loopback() || a.is_unique_local() || a.is_unicast_link_local(),
    }
}

/// What the limits per address count together: an IPv6 connection usually has a whole /64.
pub fn limit_group(address: IpAddr) -> IpAddr {
    match canonical(address) {
        IpAddr::V6(a) => IpAddr::V6(Ipv6Addr::from(u128::from(a) & !u128::from(u64::MAX))),
        v4 => v4,
    }
}

/// The client's address: `X-Forwarded-For` counts only from a trusted proxy, and only as far as
/// trusted proxies added to it. `forwarded` holds every such header line in order: some proxies
/// add a line of their own instead of extending the client's.
pub fn client_address(peer: IpAddr, forwarded: &[&str], trusted: &[Network]) -> IpAddr {
    let peer = canonical(peer);
    let is_trusted = |a: IpAddr| trusted.iter().any(|n| n.contains(a));
    let mut client = peer;
    if !is_trusted(peer) {
        return client;
    }
    for hop in forwarded.iter().rev().flat_map(|line| line.rsplit(',')) {
        let Ok(address) = hop.trim().parse::<IpAddr>() else {
            break;
        };
        client = canonical(address);
        if !is_trusted(client) {
            break;
        }
    }
    client
}

/// Who sends `X-Forwarded-For` without being listed as a proxy: a proxy that was forgotten, or
/// somebody who tries it.
pub fn unlisted_proxy(peer: IpAddr, forwarded: &[&str], trusted: &[Network]) -> Option<IpAddr> {
    let peer = canonical(peer);
    let listed = trusted.iter().any(|n| n.contains(peer));
    (!forwarded.is_empty() && !listed).then_some(peer)
}

/// Lets one warning pass for a proxy on this machine or a local network and one for one
/// elsewhere, so that requests cannot fill the log, and strangers cannot use up the warning
/// about the owner's own proxy next door.
#[derive(Default)]
pub struct ProxyWarnings {
    local: AtomicBool,
    remote: AtomicBool,
}

impl ProxyWarnings {
    pub fn first(&self, peer: IpAddr) -> bool {
        let said = if is_local(peer) {
            &self.local
        } else {
            &self.remote
        };
        !said.swap(true, Ordering::Relaxed)
    }
}

/// The `public-url` setting, taken apart.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PublicUrl {
    pub secure: bool,
    /// Host and port.
    pub authority: String,
    /// The sub-path, empty or starting with `/`, without a trailing one.
    pub path: String,
}

impl PublicUrl {
    pub fn parse(text: &str) -> Option<PublicUrl> {
        let (scheme, rest) = text.trim().split_once("://")?;
        let secure = match scheme {
            "http" => false,
            "https" => true,
            _ => return None,
        };
        let (authority, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
        let plain = |c: char| c.is_ascii_alphanumeric() || "-._:[]".contains(c);
        let path = path.trim_end_matches('/');
        let path_ok = |c: char| c.is_ascii_alphanumeric() || "-._~/".contains(c);
        (!authority.is_empty() && authority.chars().all(plain) && path.chars().all(path_ok)).then(
            || PublicUrl {
                secure,
                authority: authority.to_ascii_lowercase(),
                path: path.to_owned(),
            },
        )
    }

    /// Whether browsers take both for one origin.
    pub fn same_origin_as(&self, other: &PublicUrl) -> bool {
        self.secure == other.secure
            && bare(&self.authority, self.secure) == bare(&other.authority, other.secure)
    }

    pub fn url(&self) -> String {
        let scheme = if self.secure { "https" } else { "http" };
        format!("{scheme}://{}{}", self.authority, self.path)
    }
}

/// Host and port without the scheme's own port: browsers leave it out, a setting or a proxy may
/// name it.
fn bare(authority: &str, secure: bool) -> String {
    let port = if secure { ":443" } else { ":80" };
    let authority = authority.to_ascii_lowercase();
    authority
        .strip_suffix(port)
        .map_or(authority.clone(), str::to_owned)
}

/// Whether a state-changing request or a WebSocket comes from a page of this web server:
/// browsers send `Origin` with both, and it cannot be set by a script.
pub fn same_origin(origin: Option<&str>, host: Option<&str>, public: Option<&PublicUrl>) -> bool {
    let Some((scheme, authority)) = origin.and_then(|o| o.split_once("://")) else {
        return false;
    };
    if let Some(public) = public {
        let theirs = bare(authority, public.secure);
        if theirs == bare(&public.authority, public.secure) {
            // Also when `Host` matches: an HTTP page of an HTTPS address is somebody else's.
            let expected = if public.secure { "https" } else { "http" };
            return scheme == expected
                || (!public.secure && host.is_some_and(|h| h.eq_ignore_ascii_case(authority)));
        }
    }
    host.is_some_and(|host| host.eq_ignore_ascii_case(authority))
}

/// Decodes `%xx`; `None` for broken escapes and bytes that are no text.
fn decode(segment: &str) -> Option<String> {
    let mut out = Vec::with_capacity(segment.len());
    let mut bytes = segment.bytes();
    while let Some(byte) = bytes.next() {
        if byte != b'%' {
            out.push(byte);
            continue;
        }
        let mut digit = || char::from(bytes.next()?).to_digit(16);
        let value = digit()? * 16 + digit()?;
        out.push(u8::try_from(value).ok()?);
    }
    String::from_utf8(out).ok()
}

/// The path of a request, decoded. `None` for anything that could leave a folder or mean two
/// things: `.` and `..`, encoded slashes, backslashes, control characters, empty segments.
pub fn clean_path(path: &str) -> Option<String> {
    let rest = path.strip_prefix('/')?;
    let mut out = String::from("/");
    let mut segments = rest.split('/').peekable();
    while let Some(segment) = segments.next() {
        let last = segments.peek().is_none();
        if segment.is_empty() {
            if last {
                break;
            }
            return None;
        }
        let segment = decode(segment)?;
        let bad = |c: char| c == '/' || c == '\\' || c.is_control();
        if segment == "." || segment == ".." || segment.contains(bad) {
            return None;
        }
        out.push_str(&segment);
        if !last {
            out.push('/');
        }
    }
    Some(out)
}

/// Percent-encodes all but letters, digits, `-._~` and the bytes in `keep`.
fn encode(text: &str, keep: &[u8]) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) || keep.contains(&byte) {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// A plugin's link to one of its pages, as it goes into a URL: the path is checked and encoded
/// again, so that a browser reads what was checked. Query and fragment are kept.
pub fn page_link(plugin: &str, path: &str) -> Option<String> {
    let path = path.trim_start_matches('/');
    let (path, rest) = path.split_at(path.find(['?', '#']).unwrap_or(path.len()));
    let path = clean_path(&format!("/p/{plugin}/{path}"))?;
    let path = encode(&path, b"/!$&'()*+,;=:@");
    Some(path + &encode(rest, b"/!$&'()*+,;=:@?#%"))
}

/// A path below `/editor/`: the plugin and the path in its editor, `None` for the latter when
/// the trailing slash is missing. `None` at all for no plugin id.
pub fn editor_path(rest: &str) -> Option<(&str, Option<&str>)> {
    let (id, below) = match rest.find('/') {
        Some(at) => (rest.get(..at)?, rest.get(at..)),
        None => (rest, None),
    };
    is_id(id).then_some((id, below))
}

/// Whether a text can be the id of a plugin, as a part of a path.
pub fn is_id(id: &str) -> bool {
    let plain = |c: char| c.is_ascii_alphanumeric() || "-_.".contains(c);
    !id.is_empty() && id.chars().all(plain) && id.chars().any(|c| c != '.')
}

/// Whether an editor of `plugin` may ask Soul2Web's own API for `path`: who it is, its
/// plugin's settings, and to disconnect. No overview, no sessions, no other plugin.
pub fn editor_may(plugin: &str, path: &str, get: bool) -> bool {
    match (path, get) {
        ("session", true) | ("logout", false) => true,
        _ => path.strip_prefix("plugins/") == Some(plugin),
    }
}

/// Whether a path needs no login: an exact entry, or below an entry that ends in `/`.
pub fn is_public(path: &str, public: &[String]) -> bool {
    public
        .iter()
        .any(|p| path == p || (p.ends_with('/') && path.starts_with(p.as_str())))
}

/// The host of `host:port`, without the port.
pub fn host_of(authority: &str) -> &str {
    match authority.rsplit_once(':') {
        Some((host, port))
            if port.parse::<u16>().is_ok() && (!host.contains(':') || host.ends_with(']')) =>
        {
            host
        }
        _ => authority,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_forgotten_proxy_is_named_once() {
        let trusted = [Network::parse("10.0.0.1").unwrap()];
        let at = |a: &str| a.parse::<IpAddr>().unwrap();
        let sent = ["203.0.113.9"];
        let who = |peer: &str, lines: &[&str]| unlisted_proxy(at(peer), lines, &trusted);
        assert_eq!(who("10.0.0.1", &sent), None);
        assert_eq!(who("10.0.0.2", &[]), None);
        assert_eq!(who("::ffff:10.0.0.2", &sent), Some(at("10.0.0.2")));
        let warnings = ProxyWarnings::default();
        assert!(warnings.first(at("198.51.100.7")));
        assert!(!warnings.first(at("198.51.100.8")));
        assert!(warnings.first(at("127.0.0.1")));
        assert!(!warnings.first(at("192.168.1.2")));
    }

    #[test]
    fn a_named_default_port_is_the_same_origin() {
        let url = |text| PublicUrl::parse(text).unwrap();
        assert!(url("https://a.example").same_origin_as(&url("https://A.example:443/map")));
        assert!(url("http://a.example:80").same_origin_as(&url("http://a.example")));
        assert!(!url("https://a.example").same_origin_as(&url("http://a.example")));
        assert!(!url("https://a.example").same_origin_as(&url("https://a.example:8443")));
    }

    #[test]
    fn local_networks_are_told_from_the_internet() {
        for local in [
            "127.0.0.1",
            "172.17.0.1",
            "192.168.1.5",
            "::1",
            "fd00::5",
            "::ffff:10.0.0.1",
        ] {
            assert!(is_local(local.parse().unwrap()), "{local}");
        }
        for far in ["203.0.113.5", "2001:db8::1", "::ffff:8.8.8.8"] {
            assert!(!is_local(far.parse().unwrap()), "{far}");
        }
    }

    fn ip(text: &str) -> IpAddr {
        text.parse().unwrap()
    }

    fn networks(list: &[&str]) -> Vec<Network> {
        list.iter().map(|t| Network::parse(t).unwrap()).collect()
    }

    #[test]
    fn only_trusted_proxies_say_who_the_client_is() {
        let trusted = networks(&["127.0.0.1", "10.0.0.0/8"]);
        let chain = &["6.6.6.6, 203.0.113.7, 10.1.2.3"];
        assert_eq!(
            client_address(ip("127.0.0.1"), chain, &trusted),
            ip("203.0.113.7")
        );
        assert_eq!(
            client_address(ip("198.51.100.1"), chain, &trusted),
            ip("198.51.100.1")
        );
        assert_eq!(
            client_address(ip("::ffff:127.0.0.1"), &["nonsense"], &trusted),
            ip("127.0.0.1")
        );
        assert_eq!(
            client_address(ip("10.0.0.1"), &[], &trusted),
            ip("10.0.0.1")
        );
        // A proxy that adds its own line: what the client wrote counts for nothing.
        assert_eq!(
            client_address(ip("127.0.0.1"), &["6.6.6.6", "203.0.113.7"], &trusted),
            ip("203.0.113.7")
        );
        assert!(Network::parse("10.0.0.0/33").is_none());
        assert!(Network::parse("::/0").unwrap().contains(ip("fe80::1")));
        assert!(!Network::parse("0.0.0.0/0").unwrap().contains(ip("fe80::1")));
    }

    #[test]
    fn public_urls() {
        let url = PublicUrl::parse("https://Example.com:8443/map/web/").unwrap();
        assert_eq!(url.url(), "https://example.com:8443/map/web");
        assert!(url.secure);
        assert_eq!(PublicUrl::parse("http://a").unwrap().path, "");
        for bad in [
            "example.com",
            "ftp://a",
            "http://",
            "http://a b",
            "http://a@b",
            "http://a/?x",
        ] {
            assert_eq!(PublicUrl::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn other_origins_are_refused() {
        let public = PublicUrl::parse("https://mc.example.com/web");
        let host = Some("127.0.0.1:7160");
        let same = |origin| same_origin(origin, host, public.as_ref());
        assert!(same(Some("http://127.0.0.1:7160")));
        assert!(same(Some("https://mc.example.com")));
        assert!(!same(Some("http://mc.example.com")));
        assert!(!same(Some("http://127.0.0.1:7150")));
        assert!(!same(Some("https://evil.example")));
        assert!(!same(Some("null")));
        assert!(!same(None));
    }

    #[test]
    fn an_https_address_is_not_the_same_over_http() {
        let public = PublicUrl::parse("https://mc.example.com");
        for host in ["mc.example.com", "mc.example.com:443"] {
            let same = |origin| same_origin(Some(origin), Some(host), public.as_ref());
            assert!(same("https://mc.example.com"), "{host}");
            assert!(!same("http://mc.example.com"), "{host}");
        }
        // Another port of the host is its own address: the port without a proxy.
        let direct = Some("mc.example.com:7160");
        assert!(same_origin(
            Some("http://mc.example.com:7160"),
            direct,
            public.as_ref()
        ));
    }

    #[test]
    fn ipv6_counts_by_network() {
        assert_eq!(
            limit_group(ip("2001:db8:1:2:3:4:5:6")),
            ip("2001:db8:1:2::")
        );
        assert_eq!(limit_group(ip("::ffff:192.0.2.7")), ip("192.0.2.7"));
    }

    #[test]
    fn links_stay_in_their_plugin() {
        let link = |path| page_link("plain", path);
        assert_eq!(link("").as_deref(), Some("/p/plain/"));
        // Encoded twice: the browser must not read dots or a fragment out of it.
        assert_eq!(
            link("%252e%252e/%252e%252e/%23/plugin/raw").as_deref(),
            Some("/p/plain/%252e%252e/%252e%252e/%23/plugin/raw")
        );
        assert_eq!(
            link("/a%23b/c%3Fd e?x=1&y=%20#top").as_deref(),
            Some("/p/plain/a%23b/c%3Fd%20e?x=1&y=%20#top")
        );
        for bad in ["..", "a/../..", "%2e%2e/x", "a%2fb", "a\\b"] {
            assert_eq!(link(bad), None, "{bad}");
        }
    }

    #[test]
    fn paths_cannot_leave_their_folder() {
        assert_eq!(clean_path("/").as_deref(), Some("/"));
        assert_eq!(clean_path("/a/b%20c/").as_deref(), Some("/a/b c/"));
        for bad in [
            "a",
            "//",
            "/a//b",
            "/..",
            "/a/../b",
            "/%2e%2e/x",
            "/a%2fb",
            "/a%5cb",
            "/a\\b",
            "/%00",
            "/%zz",
            "/%2",
            "/%ff",
        ] {
            assert_eq!(clean_path(bad), None, "{bad}");
        }
    }

    #[test]
    fn public_paths_and_hosts() {
        let public = vec!["/map/".to_owned(), "/status".to_owned()];
        assert!(is_public("/map/1.png", &public));
        assert!(is_public("/status", &public));
        assert!(!is_public("/statusx", &public));
        assert!(!is_public("/map", &public));
        assert_eq!(host_of("mc.example.com:25565"), "mc.example.com");
        assert_eq!(host_of("mc.example.com"), "mc.example.com");
        assert_eq!(host_of("[::1]:25565"), "[::1]");
        assert_eq!(host_of("[::1]"), "[::1]");
    }

    #[test]
    fn paths_of_editors() {
        assert_eq!(editor_path("shop/"), Some(("shop", Some("/"))));
        assert_eq!(
            editor_path("shop/api/session"),
            Some(("shop", Some("/api/session")))
        );
        assert_eq!(editor_path("shop"), Some(("shop", None)));
        for bad in ["", "/x", "../x", "./", "a b/", "a%2fb/"] {
            assert_eq!(editor_path(bad), None, "{bad:?}");
        }
        assert!(is_id("soul-map_2.x"));
        for bad in ["", ".", "..", "a b", "a/b", "ü"] {
            assert!(!is_id(bad), "{bad:?}");
        }
    }

    #[test]
    fn what_an_editor_may_ask_soul2web() {
        for (path, get) in [
            ("session", true),
            ("logout", false),
            ("plugins/shop", true),
            ("plugins/shop", false),
        ] {
            assert!(editor_may("shop", path, get), "{path}");
        }
        for path in [
            "plugins",
            "sessions",
            "sessions/end",
            "plugins/bans",
            "plugins/shop/x",
            "plugins/",
            "login/x",
        ] {
            for get in [true, false] {
                assert!(!editor_may("shop", path, get), "{path}");
            }
        }
    }
}
