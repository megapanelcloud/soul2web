//! Level 3: uploads of any size, written as they arrive, and downloads with `Range`.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use soul2web_api::prelude::*;
use soulshale_plugin::{Error, Result};

/// A name that stays inside the folder.
pub fn safe_name(name: &str) -> Option<&str> {
    let plain = |c: char| c.is_alphanumeric() || "-_. ".contains(c);
    (!name.is_empty() && name.len() <= 100 && !name.starts_with('.') && name.chars().all(plain))
        .then_some(name)
}

fn part(folder: &Path, request: &Request) -> PathBuf {
    folder.join(format!(".upload-{}", request.id()))
}

/// `POST upload/<name>` with the file as the body.
pub fn upload(folder: &Path, request: &Request, piece: Piece<'_>) -> Result<Option<Response>> {
    let part = part(folder, request);
    let name = request.path().strip_prefix("/upload/").and_then(safe_name);
    let Some(name) = name.filter(|_| request.method() == "POST") else {
        return Ok(Some(Response::new(400)));
    };
    let append = |data: &[u8]| {
        let open = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&part);
        open.and_then(|mut file| file.write_all(data))
            .map_err(|e| Error::msg(format!("the upload cannot be written: {e}")))
    };
    match piece {
        Piece::Data(data) => append(data).map(|()| None),
        Piece::Last(data) => {
            append(data)?;
            std::fs::rename(&part, folder.join(name)).map_err(|e| Error::msg(e.to_string()))?;
            Ok(Some(Response::new(201)))
        }
        Piece::Aborted => {
            let _ = std::fs::remove_file(part);
            Ok(None)
        }
    }
}

/// The uploaded files as JSON: name and size.
pub fn list(folder: &Path) -> Response {
    let mut files: Vec<(String, u64)> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            safe_name(&name)?;
            Some((name, entry.metadata().ok()?.len()))
        })
        .collect();
    files.sort();
    Response::json(serde_json::json!(files).to_string())
}

/// A file of the folder, sent as a download.
pub fn download(folder: &Path, name: &str) -> Response {
    let Some(name) = safe_name(name) else {
        return Response::not_found();
    };
    Response::file(&folder.join(name))
        .header("content-type", "application/octet-stream")
        .header("content-disposition", "attachment")
}

/// A report that is made while it is downloaded: nothing of it is held in memory.
struct Lines {
    next: u64,
    last: u64,
    pending: Vec<u8>,
}

impl Read for Lines {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        while self.pending.len() < out.len() && self.next < self.last {
            self.next += 1;
            writeln!(self.pending, "line {:>10}", self.next)?;
        }
        let count = out.len().min(self.pending.len());
        for (to, from) in out.iter_mut().zip(self.pending.drain(..count)) {
            *to = from;
        }
        Ok(count)
    }
}

/// `GET report?lines=1000000`.
pub fn report(request: &Request) -> Response {
    let lines = request
        .query("lines")
        .and_then(|l| l.parse().ok())
        .unwrap_or(1000);
    let report = Lines {
        next: 0,
        last: lines.min(20_000_000),
        pending: Vec::new(),
    };
    Response::reader("text/plain; charset=utf-8", report)
        .header("content-disposition", "attachment; filename=report.txt")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_stay_in_the_folder() {
        assert_eq!(safe_name("map 1.png"), Some("map 1.png"));
        for bad in ["", ".hidden", "..", "a/b", "a\\b", "a\nb"] {
            assert_eq!(safe_name(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn the_report_has_its_lines() {
        let mut text = String::new();
        let mut lines = Lines {
            next: 0,
            last: 3,
            pending: Vec::new(),
        };
        lines.read_to_string(&mut text).unwrap();
        assert_eq!(text.lines().count(), 3);
    }
}
