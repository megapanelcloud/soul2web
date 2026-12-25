//! Addresses, origins and paths: who a client is and what it may ask for.

use std::net::IpAddr;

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

/// The client's address: `X-Forwarded-For` counts only from a trusted proxy, and only as far as
/// trusted proxies added to it.
pub fn client_address(peer: IpAddr, forwarded: Option<&str>, trusted: &[Network]) -> IpAddr {
    let peer = canonical(peer);
    let is_trusted = |a: IpAddr| trusted.iter().any(|n| n.contains(a));
    let mut client = peer;
    let Some(forwarded) = forwarded.filter(|_| is_trusted(peer)) else {
        return client;
    };
    for hop in forwarded.rsplit(',') {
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

    pub fn url(&self) -> String {
        let scheme = if self.secure { "https" } else { "http" };
        format!("{scheme}://{}{}", self.authority, self.path)
    }
}

/// Whether a state-changing request or a WebSocket comes from a page of this web server:
/// browsers send `Origin` with both, and it cannot be set by a script.
pub fn same_origin(origin: Option<&str>, host: Option<&str>, public: Option<&PublicUrl>) -> bool {
    let Some(origin) = origin else {
        return false;
    };
    let Some((scheme, authority)) = origin.split_once("://") else {
        return false;
    };
    if host.is_some_and(|host| host.eq_ignore_ascii_case(authority)) {
        return true;
    }
    public.is_some_and(|p| {
        let expected = if p.secure { "https" } else { "http" };
        scheme == expected && p.authority.eq_ignore_ascii_case(authority)
    })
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

    fn ip(text: &str) -> IpAddr {
        text.parse().unwrap()
    }

    fn networks(list: &[&str]) -> Vec<Network> {
        list.iter().map(|t| Network::parse(t).unwrap()).collect()
    }

    #[test]
    fn only_trusted_proxies_say_who_the_client_is() {
        let trusted = networks(&["127.0.0.1", "10.0.0.0/8"]);
        let chain = Some("6.6.6.6, 203.0.113.7, 10.1.2.3");
        assert_eq!(
            client_address(ip("127.0.0.1"), chain, &trusted),
            ip("203.0.113.7")
        );
        assert_eq!(
            client_address(ip("198.51.100.1"), chain, &trusted),
            ip("198.51.100.1")
        );
        assert_eq!(
            client_address(ip("::ffff:127.0.0.1"), Some("nonsense"), &trusted),
            ip("127.0.0.1")
        );
        assert_eq!(
            client_address(ip("10.0.0.1"), None, &trusted),
            ip("10.0.0.1")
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
}
