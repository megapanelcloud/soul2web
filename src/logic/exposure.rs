//! Whether the web interface can be used without HTTPS from another machine.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Plain {
    /// Only this machine reaches it unencrypted.
    Nowhere,
    /// The links it hands out are plain HTTP.
    Links,
    /// The links are HTTPS, but it answers without it too.
    BesideHttps,
}

/// `https`: `public-url` is an HTTPS address. `bind` is empty without a port of its own.
pub fn plain_http(https: bool, bind: &str, game_port: bool) -> Plain {
    let local = matches!(bind, "" | "127.0.0.1" | "::1" | "localhost");
    match (local && !game_port, https) {
        (true, _) => Plain::Nowhere,
        (false, false) => Plain::Links,
        (false, true) => Plain::BesideHttps,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn https_in_front_does_not_close_the_other_doors() {
        for bind in ["", "127.0.0.1", "::1", "localhost"] {
            assert_eq!(plain_http(false, bind, false), Plain::Nowhere);
            assert_eq!(plain_http(true, bind, false), Plain::Nowhere);
            assert_eq!(plain_http(false, bind, true), Plain::Links);
            assert_eq!(plain_http(true, bind, true), Plain::BesideHttps);
        }
        for bind in ["0.0.0.0", "::", "192.168.1.5"] {
            assert_eq!(plain_http(false, bind, false), Plain::Links);
            assert_eq!(plain_http(true, bind, false), Plain::BesideHttps);
        }
    }
}
