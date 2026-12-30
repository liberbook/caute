//! A small made-up home folder, so the file browser has something to show
//! and nothing on the real disk is read.

use std::path::{Path, PathBuf};

use super::FakeBackend;
use crate::ports::{FolderEntry, Folders};

const HOME: &str = "/home/demo";

/// `(folder, entries)`; a name ending in `/` is a folder.
const TREE: &[(&str, &[(&str, u64)])] = &[
    (HOME, &[("Documents/", 0), ("Downloads/", 0), ("Pictures/", 0), ("notes.txt", 1_204)]),
    ("/home/demo/Documents", &[("report.pdf", 482_113), ("plan.odt", 21_870)]),
    ("/home/demo/Downloads", &[]),
    ("/home/demo/Pictures", &[("garden.png", 214_550)]),
];

fn entries(dir: &Path) -> Option<&'static [(&'static str, u64)]> {
    TREE.iter().find(|(name, _)| Path::new(name) == dir).map(|(_, entries)| *entries)
}

impl Folders for FakeBackend {
    fn list(&self, dir: &Path) -> Result<Vec<FolderEntry>, String> {
        let entries = entries(dir).ok_or_else(|| format!("{} cannot be read: not found", dir.display()))?;
        Ok(entries
            .iter()
            .map(|(name, size)| FolderEntry {
                name: name.trim_end_matches('/').to_owned(),
                is_dir: name.ends_with('/'),
                size: *size,
            })
            .collect())
    }

    fn home(&self) -> PathBuf {
        PathBuf::from(HOME)
    }

    // Outside the made-up home, a path is a real one (a file dropped on the
    // demo window, a test's temporary file): asked of the disk, read-only.
    fn is_dir(&self, path: &Path) -> bool {
        if path.starts_with(HOME) {
            return entries(path).is_some();
        }
        path.is_dir()
    }

    fn is_file(&self, path: &Path) -> bool {
        if !path.starts_with(HOME) {
            return path.is_file();
        }
        let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else { return false };
        entries(parent).is_some_and(|entries| entries.iter().any(|(entry, _)| !entry.ends_with('/') && Path::new(entry) == name))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_made_up_tree_answers_like_a_disk() {
        let backend = FakeBackend::seeded();
        let home = backend.home();
        assert!(backend.list(&home).unwrap().iter().any(|e| e.name == "Documents" && e.is_dir));
        assert!(backend.is_dir(&home.join("Pictures")) && !backend.is_dir(&home.join("notes.txt")));
        assert!(backend.is_file(&home.join("notes.txt")) && !backend.is_file(&home.join("Documents")));
        assert!(backend.list(Path::new("/nowhere")).is_err());
    }
}
