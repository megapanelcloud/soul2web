//! Which of a plugin's folders a path belongs to, and how its files are sent.

use soul2web_api::protocol::Folder;

/// The folder or file that serves a path, and the path below the folder (`""` for a file).
/// The most specific one wins.
pub fn mount<'a, 'p>(folders: &'a [Folder], path: &'p str) -> Option<(&'a Folder, &'p str)> {
    folders
        .iter()
        .filter_map(|folder| {
            if folder.at.ends_with('/') {
                let rest = path.strip_prefix(folder.at.as_str())?;
                Some((folder, rest))
            } else {
                (path == folder.at).then_some((folder, ""))
            }
        })
        .max_by_key(|(folder, _)| folder.at.len())
}

/// Whether a path below a folder may name a file there: no hidden files, nothing a file system
/// reads as something else.
pub fn is_plain(rest: &str) -> bool {
    rest.split('/')
        .all(|part| !part.is_empty() && !part.starts_with('.') && !part.contains(['\\', ':', '\0']))
}

/// The tag of a file: changed when it was written again.
pub fn tag(modified_nanos: u128, length: u64) -> String {
    format!("\"{modified_nanos:x}-{length:x}\"")
}

/// Whether `If-None-Match` names the tag.
pub fn is_known(known: Option<&str>, tag: &str) -> bool {
    known.is_some_and(|known| {
        known
            .split(',')
            .any(|t| t.trim().trim_start_matches("W/") == tag)
    })
}

/// Whether `Accept-Encoding` allows gzip.
pub fn accepts_gzip(value: &str) -> bool {
    let allowed = |coding: &str| {
        let mut parts = coding.split(';').skip(1).map(str::trim);
        let q = parts.find_map(|p| p.strip_prefix("q=").or_else(|| p.strip_prefix("Q=")));
        q.is_none_or(|q| q.parse::<f32>().is_ok_and(|q| q > 0.0))
    };
    let named = |name: &str| {
        value.split(',').find(|coding| {
            let first = coding.split(';').next().unwrap_or("").trim();
            first.eq_ignore_ascii_case(name)
        })
    };
    named("gzip").or_else(|| named("*")).is_some_and(allowed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_most_specific_mount_wins() {
        let folders = [
            Folder::new("/", "web"),
            Folder::new("/a/tiles/", "tiles"),
            Folder::new("/a/data.json", "data.json"),
        ];
        let found =
            |path: &str| mount(&folders, path).map(|(f, rest)| (f.path.clone(), rest.to_owned()));
        let pair = |a: &str, b: &str| Some((a.to_owned(), b.to_owned()));
        assert_eq!(found("/a/tiles/0/x.png"), pair("tiles", "0/x.png"));
        assert_eq!(found("/a/data.json"), pair("data.json", ""));
        assert_eq!(found("/a/data.json/x"), pair("web", "a/data.json/x"));
        assert_eq!(found("/"), pair("web", ""));
        assert_eq!(mount(&folders[1..], "/b"), None);
    }

    #[test]
    fn hidden_and_odd_names_are_not_plain() {
        assert!(is_plain("a/b.png"));
        for bad in [".htaccess", "a/.git/x", "a//b", "c:\\x", "a\0", "a:b"] {
            assert!(!is_plain(bad), "{bad:?}");
        }
    }

    #[test]
    fn tags_and_gzip_are_read() {
        let tag = tag(255, 16);
        assert_eq!(tag, "\"ff-10\"");
        assert!(is_known(Some("\"a\", W/\"ff-10\""), &tag));
        assert!(!is_known(Some("\"ff\""), &tag) && !is_known(None, &tag));
        for (value, wanted) in [
            ("gzip", true),
            ("deflate, GZIP;q=0.5", true),
            ("*", true),
            ("gzip;q=0", false),
            ("*, gzip;q=0", false),
            ("br", false),
            ("", false),
        ] {
            assert_eq!(accepts_gzip(value), wanted, "{value}");
        }
    }
}
