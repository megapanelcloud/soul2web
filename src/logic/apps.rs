//! Addresses of their own: what a plugin asks for, what the server's owner says about it, and
//! what is opened in the end.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};

use bytes::Bytes;
use serde::Deserialize;
use soul2web_api::protocol::{Address, AddressLimits};

use super::net::PublicUrl;

/// The most bytes of a page for visitors who come while it is busy.
const BUSY_PAGE: usize = 64 * 1024;

/// `[address.<plugin>]` in Soul2Web's config: the owner's word about a plugin's address.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(default, rename_all = "kebab-case", deny_unknown_fields)]
pub struct Override {
    /// `false`: never opened.
    pub enabled: Option<bool>,
    pub bind: Option<String>,
    pub port: Option<u16>,
    pub public_url: Option<String>,
    pub connections: Option<u32>,
    pub connections_per_address: Option<u32>,
    pub requests_per_second: Option<u32>,
    pub requests_per_second_per_address: Option<u32>,
    pub live_connections: Option<u32>,
    pub limit_local: Option<bool>,
}

/// An address to listen on, with its rules.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wanted {
    pub socket: SocketAddr,
    pub public: Option<PublicUrl>,
    pub only: Vec<String>,
    pub interactive: bool,
    pub uploads: Vec<String>,
    pub busy_page: Bytes,
    pub limits: AddressLimits,
}

impl Wanted {
    /// The address visitors open, without a trailing slash.
    pub fn url(&self) -> String {
        if let Some(public) = &self.public {
            return public.url();
        }
        let port = self.socket.port();
        match self.socket.ip() {
            ip if ip.is_unspecified() || ip == IpAddr::V4(Ipv4Addr::LOCALHOST) => {
                format!("http://localhost:{port}")
            }
            _ => format!("http://{}", self.socket),
        }
    }

    /// What a browser's path has before the app's.
    pub fn base(&self) -> &str {
        self.public.as_ref().map_or("", |p| &p.path)
    }
}

fn limits(declared: AddressLimits, over: &Override) -> AddressLimits {
    AddressLimits {
        connections: over
            .connections
            .unwrap_or(declared.connections)
            .clamp(1, 10_000),
        connections_per_address: over
            .connections_per_address
            .unwrap_or(declared.connections_per_address),
        requests_per_second: over
            .requests_per_second
            .unwrap_or(declared.requests_per_second),
        requests_per_second_per_address: over
            .requests_per_second_per_address
            .unwrap_or(declared.requests_per_second_per_address),
        live_connections: over
            .live_connections
            .unwrap_or(declared.live_connections)
            .min(100_000),
        limit_local: over.limit_local.unwrap_or(declared.limit_local),
    }
}

/// What to open for a plugin's request; `Ok(None)` when the owner closed it.
pub fn wanted(declared: &Address, over: Option<&Override>) -> Result<Option<Wanted>, String> {
    let usual = Override::default();
    let over = over.unwrap_or(&usual);
    if over.enabled == Some(false) {
        return Ok(None);
    }
    let bind = over.bind.as_deref().unwrap_or(&declared.bind).trim();
    let ip: IpAddr = match bind {
        "localhost" => Ipv4Addr::LOCALHOST.into(),
        text => text
            .parse()
            .map_err(|_| format!("{text:?} is no IP address"))?,
    };
    let port = over.port.unwrap_or(declared.port);
    if port == 0 {
        return Err("port 0 is no port".to_owned());
    }
    let url = over.public_url.as_deref().unwrap_or(&declared.public_url);
    let public = match url.trim() {
        "" => None,
        url => Some(
            PublicUrl::parse(url).ok_or_else(|| format!("{url:?} is not an http or https URL"))?,
        ),
    };
    if declared.busy_page.len() > BUSY_PAGE {
        return Err("the busy page is larger than 64 KiB".to_owned());
    }
    let mut paths = declared.only.iter().chain(&declared.uploads);
    if let Some(path) = paths.find(|p| !p.starts_with('/')) {
        return Err(format!("the path {path:?} does not start with \"/\""));
    }
    Ok(Some(Wanted {
        socket: SocketAddr::new(ip, port),
        public,
        only: declared.only.clone(),
        interactive: declared.interactive,
        uploads: declared.uploads.clone(),
        busy_page: Bytes::from(declared.busy_page.clone()),
        limits: limits(declared.limits, over),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opened(declared: &Address, over: &Override) -> Wanted {
        wanted(declared, Some(over)).unwrap().unwrap()
    }

    #[test]
    fn the_owner_has_the_last_word() {
        let declared = Address::new("0.0.0.0", 8100).public_url("https://map.example.org/x/");
        let as_asked = wanted(&declared, None).unwrap().unwrap();
        assert_eq!(as_asked.socket, "0.0.0.0:8100".parse().unwrap());
        assert_eq!(as_asked.url(), "https://map.example.org/x");
        assert_eq!(as_asked.base(), "/x");
        let over = Override {
            bind: Some("127.0.0.1".to_owned()),
            port: Some(9000),
            public_url: Some(String::new()),
            requests_per_second: Some(5),
            connections: Some(0),
            ..Override::default()
        };
        let moved = opened(&declared, &over);
        assert_eq!(moved.url(), "http://localhost:9000");
        assert_eq!(moved.limits.requests_per_second, 5);
        assert_eq!(moved.limits.connections, 1);
        assert_eq!(moved.limits.requests_per_second_per_address, 500);
        let closed = Override {
            enabled: Some(false),
            ..Override::default()
        };
        assert_eq!(wanted(&declared, Some(&closed)), Ok(None));
    }

    #[test]
    fn what_is_no_address_is_refused() {
        for bad in [
            Address::new("example.org", 80),
            Address::new("0.0.0.0", 0),
            Address::new("::", 80).public_url("map.example.org"),
            Address::new("::", 80).only("view/"),
            Address::new("::", 80).busy_page("x".repeat(BUSY_PAGE + 1)),
        ] {
            assert!(wanted(&bad, None).is_err(), "{bad:?}");
        }
        let v6 = opened(&Address::new("2001:db8::1", 80), &Override::default());
        assert_eq!(v6.url(), "http://[2001:db8::1]:80");
    }
}
