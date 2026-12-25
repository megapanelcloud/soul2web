//! A request to a plugin's pages and routes.

use crate::protocol::{Head, User};

/// A request below `/p/<plugin>/`.
#[derive(Clone, Debug, Default)]
pub struct Request {
    pub(crate) head: Head,
    pub(crate) body: Vec<u8>,
}

impl Request {
    pub fn new(head: Head, body: Vec<u8>) -> Request {
        Request { head, body }
    }

    /// Whether it came to the plugin's own [`Address`](crate::Address): nobody is logged in
    /// there.
    pub fn own_address(&self) -> bool {
        self.head.own_address
    }

    /// The number of this request: the pieces of one upload share it.
    pub fn id(&self) -> u64 {
        self.head.id
    }

    pub fn method(&self) -> &str {
        &self.head.method
    }

    /// The path below the plugin, decoded, starting with `/`.
    pub fn path(&self) -> &str {
        &self.head.path
    }

    /// Whether method and path are these.
    pub fn is(&self, method: &str, path: &str) -> bool {
        self.head.method == method && self.head.path == path
    }

    /// The query as sent, without `?`.
    pub fn query_string(&self) -> &str {
        &self.head.query
    }

    /// The first value of a query parameter, decoded.
    pub fn query(&self, name: &str) -> Option<String> {
        parameter(&self.head.query, name)
    }

    /// The first value of a field of an `application/x-www-form-urlencoded` body.
    pub fn form(&self, name: &str) -> Option<String> {
        parameter(std::str::from_utf8(&self.body).ok()?, name)
    }

    /// The first header of this name, in any case.
    pub fn header(&self, name: &str) -> Option<&str> {
        self.head
            .headers
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    pub fn headers(&self) -> &[(String, String)] {
        &self.head.headers
    }

    /// A cookie the plugin set. Soul2Web's own session cookie is never passed on.
    pub fn cookie(&self, name: &str) -> Option<&str> {
        self.head
            .headers
            .iter()
            .filter(|(n, _)| n.eq_ignore_ascii_case("cookie"))
            .flat_map(|(_, v)| v.split(';'))
            .filter_map(|pair| pair.trim().split_once('='))
            .find(|(n, _)| *n == name)
            .map(|(_, v)| v)
    }

    /// The whole body; empty for requests that are streamed.
    pub fn body(&self) -> &[u8] {
        &self.body
    }

    /// Who is logged in; `None` on a public path without a login.
    pub fn user(&self) -> Option<&User> {
        self.head.user.as_ref()
    }

    /// The client's IP address.
    pub fn remote(&self) -> &str {
        &self.head.remote
    }

    /// What the browser's URL has before the path (`/p/shop`). Relative URLs need it rarely.
    pub fn base(&self) -> &str {
        &self.head.base
    }
}

fn parameter(query: &str, name: &str) -> Option<String> {
    query.split('&').find_map(|pair| {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        (decode(key) == name).then(|| decode(value))
    })
}

/// Decodes `%xx` and `+` of a query or a form.
fn decode(text: &str) -> String {
    let mut out = Vec::with_capacity(text.len());
    let mut bytes = text.bytes();
    while let Some(byte) = bytes.next() {
        match byte {
            b'+' => out.push(b' '),
            b'%' => {
                let rest = bytes.clone();
                let digit = |b: Option<u8>| b.and_then(|b| char::from(b).to_digit(16));
                match (digit(bytes.next()), digit(bytes.next())) {
                    (Some(high), Some(low)) => {
                        out.push(u8::try_from(high * 16 + low).unwrap_or(b'?'));
                    }
                    _ => {
                        out.push(b'%');
                        bytes = rest;
                    }
                }
            }
            other => out.push(other),
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parameters_headers_and_cookies() {
        let request = Request::new(
            Head {
                query: "q=a+b%21&bad=%zz&flag".to_owned(),
                headers: vec![("cookie".to_owned(), "a=1; theme=dark".to_owned())],
                ..Head::default()
            },
            b"name=J%C3%B6rg".to_vec(),
        );
        assert_eq!(request.query("q").as_deref(), Some("a b!"));
        assert_eq!(request.query("bad").as_deref(), Some("%zz"));
        assert_eq!(request.query("flag").as_deref(), Some(""));
        assert_eq!(request.query("no"), None);
        assert_eq!(request.form("name").as_deref(), Some("Jörg"));
        assert_eq!(request.cookie("theme"), Some("dark"));
        assert_eq!(request.header("Cookie"), Some("a=1; theme=dark"));
    }
}
