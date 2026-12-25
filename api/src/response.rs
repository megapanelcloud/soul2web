//! What a plugin answers to a request.

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;

use crate::protocol::{Channel, ChannelKind};

pub(crate) enum Body {
    Bytes(Vec<u8>),
    File(File, u64),
    Reader(Box<dyn Read + Send>),
    Channel(Channel),
}

/// An answer: a status, headers and a body that may be of any size.
pub struct Response {
    pub(crate) status: u16,
    pub(crate) headers: Vec<(String, String)>,
    pub(crate) body: Body,
}

impl std::fmt::Debug for Response {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Response({})", self.status)
    }
}

impl Response {
    pub fn new(status: u16) -> Response {
        Response {
            status,
            headers: Vec::new(),
            body: Body::Bytes(Vec::new()),
        }
    }

    /// `200` with a body of a content type.
    pub fn bytes(content_type: &str, body: impl Into<Vec<u8>>) -> Response {
        let mut response = Response::new(200).header("content-type", content_type);
        response.body = Body::Bytes(body.into());
        response
    }

    pub fn text(body: impl Into<String>) -> Response {
        Response::bytes("text/plain; charset=utf-8", body.into())
    }

    /// A page. Escape everything players typed (names, items, signs) with [`Response::escape`].
    pub fn html(body: impl Into<String>) -> Response {
        Response::bytes("text/html; charset=utf-8", body.into())
    }

    /// Text that is JSON already.
    pub fn json(body: impl Into<String>) -> Response {
        Response::bytes("application/json", body.into())
    }

    pub fn not_found() -> Response {
        Response::new(404)
    }

    pub fn redirect(location: &str) -> Response {
        Response::new(303).header("location", location)
    }

    /// A file of any size, sent in pieces, with `Range` support. `404` when it cannot be opened.
    /// Never build the path from what a client sent without checking it.
    pub fn file(path: &Path) -> Response {
        let opened = File::open(path).and_then(|file| {
            let meta = file.metadata()?;
            meta.is_file()
                .then_some((file, meta.len()))
                .ok_or_else(|| io::Error::other("not a file"))
        });
        match opened {
            Ok((file, length)) => {
                let mut response = Response::new(200).header("content-type", content_type(path));
                response.body = Body::File(file, length);
                response
            }
            Err(_) => Response::not_found(),
        }
    }

    /// A body that is read piece by piece while the client takes it.
    pub fn reader(content_type: &str, reader: impl Read + Send + 'static) -> Response {
        let mut response = Response::new(200).header("content-type", content_type);
        response.body = Body::Reader(Box::new(reader));
        response
    }

    fn channel(kind: ChannelKind, name: &str) -> Response {
        let mut response = Response::new(200);
        response.body = Body::Channel(Channel {
            kind,
            name: name.to_owned(),
        });
        response
    }

    /// Server-sent events: what is sent to the channel reaches this client.
    pub fn events(channel: &str) -> Response {
        Response::channel(ChannelKind::Events, channel)
    }

    /// Accepts a WebSocket. Its messages come to the plugin's socket handler, and what is sent to
    /// the channel reaches it.
    pub fn websocket(channel: &str) -> Response {
        Response::channel(ChannelKind::WebSocket, channel)
    }

    /// A chunked answer the plugin writes by sending to the channel, until it closes it.
    pub fn live(content_type: &str, channel: &str) -> Response {
        Response::channel(ChannelKind::Chunks, channel).header("content-type", content_type)
    }

    #[must_use]
    pub fn status(mut self, status: u16) -> Self {
        self.status = status;
        self
    }

    /// Adds a header; `set-cookie` may come several times.
    #[must_use]
    pub fn header(mut self, name: &str, value: impl Into<String>) -> Self {
        self.headers.push((name.to_ascii_lowercase(), value.into()));
        self
    }

    /// Makes text safe between tags and in quoted attributes.
    pub fn escape(text: &str) -> String {
        let mut out = String::with_capacity(text.len());
        for c in text.chars() {
            match c {
                '&' => out.push_str("&amp;"),
                '<' => out.push_str("&lt;"),
                '>' => out.push_str("&gt;"),
                '"' => out.push_str("&quot;"),
                '\'' => out.push_str("&#39;"),
                c => out.push(c),
            }
        }
        out
    }

    pub(crate) fn get_header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }

    /// Answers a `Range` request with the part asked for, for bodies of known length.
    pub(crate) fn ranged(mut self, range: Option<&str>) -> Response {
        let length = match &self.body {
            Body::Bytes(bytes) => bytes.len() as u64,
            Body::File(_, length) => *length,
            _ => return self,
        };
        if self.status != 200 || self.get_header("content-encoding").is_some() {
            return self;
        }
        self = self.header("accept-ranges", "bytes");
        let (start, end) = match range.map_or(Range::Whole, |r| parse_range(r, length)) {
            Range::Whole => return self,
            Range::Part(start, end) => (start, end),
            Range::Outside => {
                let mut refused = Response::new(416);
                refused = refused.header("content-range", format!("bytes */{length}"));
                return refused;
            }
        };
        let count = end - start + 1;
        self.body = match self.body {
            Body::Bytes(bytes) => Body::Bytes(
                bytes
                    .into_iter()
                    .skip(usize::try_from(start).unwrap_or(usize::MAX))
                    .take(usize::try_from(count).unwrap_or(usize::MAX))
                    .collect(),
            ),
            Body::File(mut file, _) => match file.seek(SeekFrom::Start(start)) {
                Ok(_) => Body::Reader(Box::new(file.take(count))),
                Err(_) => return Response::new(500),
            },
            other => other,
        };
        self.status = 206;
        self.header("content-range", format!("bytes {start}-{end}/{length}"))
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Range {
    Whole,
    Part(u64, u64),
    Outside,
}

/// One range of `bytes=`; anything else is answered with the whole body.
fn parse_range(header: &str, length: u64) -> Range {
    let parsed = header
        .strip_prefix("bytes=")
        .and_then(|r| r.split_once('-'));
    let Some((from, to)) = parsed else {
        return Range::Whole;
    };
    let (from, to) = (from.trim(), to.trim());
    let last = length.saturating_sub(1);
    let (start, end) = match (from.parse::<u64>(), to.parse::<u64>()) {
        (Ok(start), Ok(end)) if start <= end => (start, end.min(last)),
        (Ok(start), Err(_)) if to.is_empty() => (start, last),
        (Err(_), Ok(count)) if from.is_empty() && count > 0 => (length.saturating_sub(count), last),
        _ => return Range::Whole,
    };
    if start >= length {
        Range::Outside
    } else {
        Range::Part(start, end)
    }
}

/// The content type of a file name.
pub fn content_type(path: &Path) -> &'static str {
    let extension = path.extension().and_then(|e| e.to_str()).unwrap_or("");
    match extension.to_ascii_lowercase().as_str() {
        "html" | "htm" => "text/html; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "json" => "application/json",
        "txt" | "log" | "md" => "text/plain; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "ico" => "image/x-icon",
        "woff2" => "font/woff2",
        "woff" => "font/woff",
        "ttf" => "font/ttf",
        "webmanifest" => "application/manifest+json",
        "wasm" => "application/wasm",
        "mp4" => "video/mp4",
        "ogg" => "audio/ogg",
        "zip" => "application/zip",
        "pdf" => "application/pdf",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(range: &str) -> (u16, Vec<u8>) {
        let response = Response::bytes("text/plain", "0123456789").ranged(Some(range));
        let Body::Bytes(body) = response.body else {
            return (response.status, Vec::new());
        };
        (response.status, body)
    }

    #[test]
    fn ranges() {
        assert_eq!(part("bytes=2-4"), (206, b"234".to_vec()));
        assert_eq!(part("bytes=8-"), (206, b"89".to_vec()));
        assert_eq!(part("bytes=-3"), (206, b"789".to_vec()));
        assert_eq!(part("bytes=5-999"), (206, b"56789".to_vec()));
        assert_eq!(part("bytes=10-"), (416, Vec::new()));
        assert_eq!(part("bytes=4-2"), (200, b"0123456789".to_vec()));
        assert_eq!(part("items=1-2"), (200, b"0123456789".to_vec()));
    }

    #[test]
    fn text_is_made_safe() {
        assert_eq!(
            Response::escape("<img src=\"x\" onerror='1'>&"),
            "&lt;img src=&quot;x&quot; onerror=&#39;1&#39;&gt;&amp;"
        );
    }
}
