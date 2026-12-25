//! Files of a folder a plugin released, served without a call into the plugin.

use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use bytes::Bytes;
use soul2web_api::content_type;
use soul2web_api::protocol::{Folder, Missing};
use tokio::sync::{Semaphore, mpsc};

use super::body::Body;
use super::unpack::{self, BROKEN, Unpacking};
use crate::logic::folders::{is_known, is_plain, tag};
use crate::storage::{Opened, open_below};

/// Files up to this size are read at once; larger ones as fast as the client takes them.
const AT_ONCE: u64 = 256 * 1024;
const PIECE: usize = 256 * 1024;

/// What the request says that matters for a file.
pub struct Asked {
    pub head_only: bool,
    /// `If-None-Match`.
    pub known: Option<String>,
    /// The client reads gzip.
    pub gzip: bool,
}

pub struct Served {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Body,
}

enum Content {
    None,
    Bytes(Vec<u8>),
    Rest(std::fs::File, u64),
    /// The first piece of a packed file, and what unpacks the others.
    Unpacked(Vec<u8>, Box<Unpacking>),
}

struct Loaded {
    status: u16,
    headers: Vec<(String, String)>,
    content: Content,
}

impl Loaded {
    fn new(status: u16, headers: Vec<(String, String)>, content: Content) -> Loaded {
        Loaded {
            status,
            headers,
            content,
        }
    }

    fn text(status: u16, message: &str) -> Loaded {
        let kind = (
            "content-type".to_owned(),
            "text/plain; charset=utf-8".to_owned(),
        );
        Loaded::new(status, vec![kind], Content::Bytes(message.into()))
    }
}

fn pair(name: &str, value: impl Into<String>) -> (String, String) {
    (name.to_owned(), value.into())
}

/// `path` or a file below it.
fn below(folder: &Folder, name: &str) -> Option<Opened> {
    open_below(Path::new(&folder.path), name)
}

/// The packed sibling `<name>.gz`.
fn packed(folder: &Folder, name: &str) -> Option<Opened> {
    if !folder.precompressed {
        return None;
    }
    if name.is_empty() {
        let mut path = PathBuf::from(&folder.path).into_os_string();
        path.push(".gz");
        open_below(Path::new(&path), "")
    } else {
        below(folder, &format!("{name}.gz"))
    }
}

/// The file to send, and whether it goes out packed or has to be unpacked.
fn find(folder: &Folder, name: &str, gzip: bool) -> Option<(Opened, bool, bool)> {
    match packed(folder, name) {
        Some(file) if gzip => Some((file, true, false)),
        Some(file) => match below(folder, name) {
            Some(plain) => Some((plain, false, false)),
            None => Some((file, false, true)),
        },
        None => Some((below(folder, name)?, false, false)),
    }
}

/// Unpacks the first piece: a broken file is seen before the answer begins, and a small one is
/// sent whole.
fn unpack(file: std::fs::File) -> io::Result<Content> {
    let mut from = Unpacking::new(file);
    let first = from.piece()?;
    Ok(if first.len() < unpack::PIECE {
        Content::Bytes(first)
    } else {
        Content::Unpacked(first, Box::new(from))
    })
}

fn missing(folder: &Folder) -> Option<Loaded> {
    match folder.missing {
        Missing::NotFound => Some(Loaded::text(404, "Not found.")),
        Missing::Empty => {
            let cache = pair("cache-control", "no-cache");
            Some(Loaded::new(204, vec![cache], Content::None))
        }
        Missing::Plugin => None,
    }
}

/// Reads what is asked for; `None` when the plugin has to answer. Blocks.
fn load(folder: &Folder, rest: &str, asked: &Asked) -> Option<Loaded> {
    let name = if !folder.at.ends_with('/') {
        String::new()
    } else if rest.is_empty() || rest.ends_with('/') {
        format!("{rest}index.html")
    } else {
        rest.to_owned()
    };
    if !name.is_empty() && !is_plain(&name) {
        return missing(folder);
    }
    let Some((file, is_packed, unpacked)) = find(folder, &name, asked.gzip) else {
        return missing(folder);
    };
    let kind = if name.is_empty() { &folder.path } else { &name };
    let mut etag = tag(file.modified_nanos, file.length);
    if unpacked {
        etag.insert_str(etag.len() - 1, "-u");
    }
    let cache = if folder.cache.is_empty() {
        "no-cache"
    } else {
        &folder.cache
    };
    let mut headers = vec![pair("etag", etag.clone()), pair("cache-control", cache)];
    if folder.precompressed {
        headers.push(pair("vary", "accept-encoding"));
    }
    if is_known(asked.known.as_deref(), &etag) {
        return Some(Loaded::new(304, headers, Content::None));
    }
    headers.push(pair("content-type", content_type(Path::new(kind))));
    if is_packed {
        headers.push(pair("content-encoding", "gzip"));
    }
    let length = file.length;
    let content = if unpacked {
        unpack(file.file)
    } else if length <= AT_ONCE {
        let mut bytes = Vec::new();
        let read = file.file.take(length).read_to_end(&mut bytes);
        read.map(|_| Content::Bytes(bytes))
    } else {
        Ok(Content::Rest(file.file, length))
    };
    Some(match content {
        Ok(content) => Loaded::new(200, headers, content),
        Err(e) => {
            if BROKEN.due(Instant::now()) {
                soulshale_plugin::warn!("{kind} of the folder {} cannot be read: {e}", folder.at);
            }
            Loaded::text(500, "The file cannot be read.")
        }
    })
}

/// Sends a large file piece by piece.
async fn pump(mut file: std::fs::File, mut left: u64, pieces: mpsc::Sender<io::Result<Bytes>>) {
    while left > 0 {
        // Waits here while the client is behind.
        let Ok(room) = pieces.reserve().await else {
            return;
        };
        let size = usize::try_from(left).map_or(PIECE, |left| left.min(PIECE));
        let read = tokio::task::spawn_blocking(move || {
            let mut piece = vec![0; size];
            file.read_exact(&mut piece).map(|()| (file, piece))
        });
        match read.await {
            Ok(Ok((next, piece))) => {
                file = next;
                left -= piece.len() as u64;
                room.send(Ok(Bytes::from(piece)));
            }
            // Shorter than it was: a cut-off body must not look complete.
            _ => return room.send(Err(io::Error::other("the file cannot be read"))),
        }
    }
}

/// The answer for `rest` of a folder; `None` when the plugin has to answer. `busy` limits the
/// reads at once.
pub async fn serve(
    folder: &Folder,
    rest: &str,
    asked: Asked,
    busy: &Arc<Semaphore>,
) -> Option<Served> {
    let _reading = busy.acquire().await.ok()?;
    let head_only = asked.head_only;
    let (folder, rest) = (folder.clone(), rest.to_owned());
    let name = format!("{rest} of the folder {}", folder.at);
    let loaded = tokio::task::block_in_place(move || load(&folder, &rest, &asked))?;
    let mut headers = loaded.headers;
    let body = match loaded.content {
        Content::None => Body::empty(),
        Content::Bytes(bytes) if !head_only => Body::from(bytes),
        Content::Bytes(bytes) => {
            headers.push(pair("content-length", bytes.len().to_string()));
            Body::empty()
        }
        Content::Rest(file, length) => {
            headers.push(pair("content-length", length.to_string()));
            if head_only {
                Body::empty()
            } else {
                let (pieces, body) = mpsc::channel(1);
                tokio::spawn(pump(file, length, pieces));
                Body::Pieces(body)
            }
        }
        // The length is not known before it is unpacked.
        Content::Unpacked(first, from) => {
            let (pieces, body) = mpsc::channel(1);
            if !head_only {
                let _ = pieces.try_send(Ok(Bytes::from(first)));
                tokio::spawn(unpack::pump(*from, name, pieces));
            }
            Body::Pieces(body)
        }
    };
    Some(Served {
        status: loaded.status,
        headers,
        body,
    })
}
