//! The plugin's side of requests: files, pieces of large uploads and streamed answers. No SDK
//! calls here; `web.rs` connects it to the server.

use std::collections::{BTreeMap, BTreeSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{self, Read};
use std::path::Path;

use soulshale_plugin::warn;

use crate::protocol::{PIECE, Reply};
use crate::request::Request;
use crate::response::{Body, Response, content_type};

/// The most answers being read and uploads being received at once; the oldest is given up.
const MOST: usize = 256;

/// A file that is part of the plugin, with its tag for caches.
pub(crate) struct Asset {
    bytes: &'static [u8],
    tag: String,
}

impl Asset {
    pub(crate) fn new(bytes: &'static [u8]) -> Asset {
        let mut hasher = DefaultHasher::new();
        bytes.hash(&mut hasher);
        Asset {
            bytes,
            tag: format!("\"{:x}-{:x}\"", hasher.finish(), bytes.len()),
        }
    }
}

/// An upload that is not complete.
pub(crate) struct Pending {
    /// Its head, and the body so far unless it is streamed.
    pub(crate) request: Request,
    /// The handler that takes its pieces.
    pub(crate) upload: Option<usize>,
}

#[derive(Default)]
pub(crate) struct Store {
    last: u64,
    pub(crate) pending: BTreeMap<u64, Pending>,
    /// Requests closed while nothing of them was waiting: their handler may still be running.
    closed: BTreeSet<u64>,
    streams: BTreeMap<u64, Box<dyn Read + Send>>,
}

/// Makes room for one more; what was given up for it.
fn make_room<T>(map: &mut BTreeMap<u64, T>) -> Option<T> {
    if map.len() < MOST {
        return None;
    }
    map.pop_first().map(|(_, oldest)| oldest)
}

impl Store {
    /// A request begins: a note left over for its number is stale.
    pub(crate) fn begin(&mut self, id: u64) {
        self.closed.remove(&id);
    }

    /// A request will not be finished; returns what was waiting of it.
    #[must_use]
    pub(crate) fn close(&mut self, id: u64) -> Option<Pending> {
        let pending = self.pending.remove(&id);
        if pending.is_none() {
            if self.closed.len() >= MOST {
                self.closed.pop_first();
            }
            self.closed.insert(id);
        }
        pending
    }

    /// Keeps an upload until its next piece. Returns one that has to be aborted now: this one,
    /// if it was closed while its handler ran, or an older one that had to make room.
    #[must_use]
    pub(crate) fn wait(&mut self, id: u64, pending: Pending) -> Option<Pending> {
        if self.closed.remove(&id) {
            return Some(pending);
        }
        let given_up = make_room(&mut self.pending);
        self.pending.insert(id, pending);
        given_up
    }

    fn keep(&mut self, reader: Box<dyn Read + Send>) -> u64 {
        make_room(&mut self.streams);
        self.last += 1;
        self.streams.insert(self.last, reader);
        self.last
    }

    pub(crate) fn drop_stream(&mut self, stream: u64) {
        self.streams.remove(&stream);
    }

    /// The next piece of a streamed answer and whether more follows.
    pub(crate) fn read(&mut self, stream: u64) -> io::Result<(Vec<u8>, bool)> {
        let reader = self
            .streams
            .get_mut(&stream)
            .ok_or_else(|| io::Error::other("this answer is not being read"))?;
        let piece = piece(reader);
        if !matches!(piece, Ok((_, true))) {
            self.streams.remove(&stream);
        }
        piece
    }

    /// Turns an answer into what goes over the wire; a long body is kept to be read.
    pub(crate) fn reply(&mut self, response: Response) -> Reply {
        let mut reply = Reply {
            status: response.status,
            headers: response.headers,
            ..Reply::default()
        };
        let mut reader: Box<dyn Read + Send> = match response.body {
            Body::Channel(channel) => {
                reply.channel = Some(channel);
                return reply;
            }
            Body::Bytes(bytes) if bytes.len() <= PIECE => {
                reply.body = bytes;
                return reply;
            }
            Body::Bytes(bytes) => Box::new(io::Cursor::new(bytes)),
            Body::File(file, length) => Box::new(file.take(length)),
            Body::Reader(reader) => reader,
        };
        match piece(&mut reader) {
            Ok((body, more)) => {
                reply.body = body;
                reply.stream = more.then(|| self.keep(reader));
            }
            Err(e) => {
                // The reason is for the log, not for the client.
                warn!("an answer cannot be read: {e}");
                reply.status = 500;
                reply.headers.clear();
            }
        }
        reply
    }
}

/// Reads up to one piece; `false` when the end was reached.
fn piece(reader: &mut Box<dyn Read + Send>) -> io::Result<(Vec<u8>, bool)> {
    let mut piece = Vec::new();
    reader.take(PIECE as u64).read_to_end(&mut piece)?;
    let more = piece.len() == PIECE;
    Ok((piece, more))
}

/// The embedded file a `GET` or `HEAD` asks for; a path ending in `/` means its `index.html`.
pub(crate) fn file(files: &BTreeMap<String, Asset>, request: &Request) -> Option<Response> {
    if !matches!(request.method(), "GET" | "HEAD") {
        return None;
    }
    let mut path = request.path().to_owned();
    if path.ends_with('/') || path.is_empty() {
        path.push_str("index.html");
    }
    let asset = files.get(&path)?;
    let response = if request.header("if-none-match") == Some(asset.tag.as_str()) {
        Response::new(304)
    } else {
        Response::bytes(content_type(Path::new(&path)), asset.bytes)
    };
    Some(
        response
            .header("etag", asset.tag.clone())
            .header("cache-control", "no-cache"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::Head;

    fn get(path: &str, tag: Option<&str>) -> Request {
        let head = Head {
            method: "GET".to_owned(),
            path: path.to_owned(),
            headers: tag
                .map(|t| vec![("if-none-match".to_owned(), t.to_owned())])
                .unwrap_or_default(),
            ..Head::default()
        };
        Request::new(head, Vec::new())
    }

    #[test]
    fn files_have_tags_and_an_index() {
        let files = BTreeMap::from([("/index.html".to_owned(), Asset::new(b"<p>hi</p>"))]);
        let page = Store::default().reply(file(&files, &get("/", None)).unwrap());
        assert_eq!((page.status, page.body.len()), (200, 9));
        let tag = &page.headers.iter().find(|h| h.0 == "etag").unwrap().1;
        let again = file(&files, &get("/index.html", Some(tag))).unwrap();
        assert_eq!(Store::default().reply(again).status, 304);
        assert!(file(&files, &get("/other", None)).is_none());
    }

    #[test]
    fn the_oldest_upload_is_given_back_when_there_are_too_many() {
        let mut store = Store::default();
        let pending = |path: &str| Pending {
            request: get(path, None),
            upload: Some(0),
        };
        for id in 0..MOST as u64 {
            assert!(store.wait(id, pending(&format!("/{id}"))).is_none());
        }
        let given_up = store.wait(MOST as u64, pending("/new")).unwrap();
        assert_eq!(given_up.request.path(), "/0");
        assert_eq!(store.pending.len(), MOST);
    }

    #[test]
    fn an_upload_closed_while_its_handler_ran_is_given_back() {
        let mut store = Store::default();
        let pending = || Pending {
            request: get("/upload/a", None),
            upload: Some(0),
        };
        assert!(store.close(7).is_none());
        assert!(store.wait(7, pending()).is_some());
        assert!(store.pending.is_empty());
        // The same number for a new request, after the web server was updated.
        assert!(store.close(8).is_none());
        store.begin(8);
        assert!(store.wait(8, pending()).is_none());
        assert!(store.close(8).is_some());
    }

    #[test]
    fn a_long_body_is_read_in_pieces() {
        let mut store = Store::default();
        let body: Vec<u8> = (0..PIECE * 2).map(|i| (i % 251) as u8).collect();
        let reply = store.reply(Response::bytes("x/y", body.clone()));
        let stream = reply.stream.unwrap();
        let mut got = reply.body;
        loop {
            let (piece, more) = store.read(stream).unwrap();
            got.extend(piece);
            if !more {
                break;
            }
        }
        assert_eq!(got, body);
        assert!(store.read(stream).is_err());
    }
}
