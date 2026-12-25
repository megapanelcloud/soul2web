//! Opening a file of a folder a plugin released. Nothing outside the folder is ever read, also
//! not through links.

use std::fs::{File, Metadata};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

pub struct Opened {
    pub file: File,
    pub length: u64,
    pub modified_nanos: u128,
}

/// Where an open file really is. On Linux asked of the file itself, so that a link that is
/// changed meanwhile changes nothing.
fn real(file: &File, path: &Path) -> Option<PathBuf> {
    #[cfg(target_os = "linux")]
    {
        use std::os::fd::AsRawFd;
        let opened = std::fs::read_link(format!("/proc/self/fd/{}", file.as_raw_fd()));
        if let Ok(real) = opened {
            return Some(real);
        }
    }
    let _ = file;
    path.canonicalize().ok()
}

/// The file `rest` names below the folder `root`; with an empty `rest`, `root` is the file.
/// `None` for anything that is not there, no file or somewhere else.
pub fn open_below(root: &Path, rest: &str) -> Option<Opened> {
    let (folder, rest) = if rest.is_empty() {
        (root.parent()?, Path::new(root.file_name()?))
    } else {
        (root, Path::new(rest))
    };
    let folder = if folder.as_os_str().is_empty() {
        Path::new(".")
    } else {
        folder
    };
    let folder = folder.canonicalize().ok()?;
    let path = folder.join(rest);
    // What is no file is not opened: a pipe would wait for its writer.
    if !std::fs::metadata(&path).ok()?.is_file() {
        return None;
    }
    let file = File::open(&path).ok()?;
    if !real(&file, &path)?.starts_with(&folder) {
        return None;
    }
    let metadata = file.metadata().ok().filter(Metadata::is_file)?;
    let modified = metadata.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
    Some(Opened {
        length: metadata.len(),
        modified_nanos: modified.as_nanos(),
        file,
    })
}

#[cfg(all(test, unix))]
mod tests {
    use std::io::Read;
    use std::os::unix::fs::symlink;

    use super::*;

    fn read(root: &Path, rest: &str) -> Option<String> {
        let mut text = String::new();
        open_below(root, rest)?
            .file
            .read_to_string(&mut text)
            .ok()?;
        Some(text)
    }

    #[test]
    fn nothing_outside_the_folder_is_read_also_not_through_links() {
        let dir = std::env::temp_dir().join(format!("soul2web-folder-{}", std::process::id()));
        let root = dir.join("root");
        std::fs::create_dir_all(root.join("sub")).unwrap();
        std::fs::write(dir.join("secret"), "secret").unwrap();
        std::fs::write(root.join("sub/a"), "a").unwrap();
        symlink(dir.join("secret"), root.join("file-out")).unwrap();
        symlink(&dir, root.join("folder-out")).unwrap();
        symlink(root.join("sub/a"), root.join("inside")).unwrap();
        symlink(&root, dir.join("linked-root")).unwrap();

        assert_eq!(read(&root, "sub/a").as_deref(), Some("a"));
        assert_eq!(read(&root, "inside").as_deref(), Some("a"));
        assert_eq!(
            read(&dir.join("linked-root"), "sub/a").as_deref(),
            Some("a")
        );
        assert_eq!(read(&root.join("sub/a"), "").as_deref(), Some("a"));
        for outside in [
            "file-out",
            "folder-out/secret",
            "../secret",
            "sub",
            "nothing",
        ] {
            assert_eq!(read(&root, outside), None, "{outside}");
        }
        // A single file that is a link out of its folder.
        assert_eq!(read(&root.join("file-out"), ""), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
