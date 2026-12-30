//! The folders of this computer ([`Folders`]).

use std::path::{Path, PathBuf};

use caute_application::ports::{FolderEntry, Folders};

/// Reads the local file system; the home folder is `$HOME` (or `/`).
#[derive(Debug, Default, Clone, Copy)]
pub struct LocalFolders;

impl Folders for LocalFolders {
    fn list(&self, dir: &Path) -> Result<Vec<FolderEntry>, String> {
        let entries = std::fs::read_dir(dir).map_err(|error| format!("{} cannot be read: {error}", dir.display()))?;
        Ok(entries
            .filter_map(std::result::Result::ok)
            .map(|entry| {
                // `metadata` follows links, so a link to a folder can be entered.
                let meta = std::fs::metadata(entry.path()).ok();
                let is_dir = meta.as_ref().is_some_and(std::fs::Metadata::is_dir);
                FolderEntry {
                    name: entry.file_name().to_string_lossy().into_owned(),
                    is_dir,
                    size: if is_dir { 0 } else { meta.map_or(0, |m| m.len()) },
                }
            })
            .collect())
    }

    fn home(&self) -> PathBuf {
        std::env::var_os("HOME").map_or_else(|| PathBuf::from("/"), PathBuf::from)
    }

    fn is_dir(&self, path: &Path) -> bool {
        path.is_dir()
    }

    fn is_file(&self, path: &Path) -> bool {
        path.is_file()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_a_folder_with_kinds_and_sizes() {
        let dir = std::env::temp_dir().join(format!("caute-folders-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::write(dir.join("a.txt"), b"hello").unwrap();
        let mut entries = LocalFolders.list(&dir).unwrap();
        entries.sort_by(|a, b| a.name.cmp(&b.name));
        assert_eq!(
            entries,
            vec![
                FolderEntry { name: "a.txt".into(), is_dir: false, size: 5 },
                FolderEntry { name: "sub".into(), is_dir: true, size: 0 },
            ]
        );
        assert!(LocalFolders.is_file(&dir.join("a.txt")) && LocalFolders.is_dir(&dir));
        assert!(LocalFolders.list(&dir.join("missing")).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
