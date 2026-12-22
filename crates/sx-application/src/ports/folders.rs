//! Looking around the user's own folders, for choosing a file to send or a
//! place to save one. Only names, kinds and sizes: reading and writing the
//! files themselves goes through [`super::LocalFiles`] and the core.

use std::path::{Path, PathBuf};

/// One entry of a folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderEntry {
    pub name: String,
    pub is_dir: bool,
    /// Size in bytes; 0 for folders.
    pub size: u64,
}

/// Reading folders of this computer.
pub trait Folders: Send + Sync {
    /// The entries of a folder, in any order. The error is text for the user.
    fn list(&self, dir: &Path) -> Result<Vec<FolderEntry>, String>;
    /// The user's home folder.
    fn home(&self) -> PathBuf;
    fn is_dir(&self, path: &Path) -> bool;
    fn is_file(&self, path: &Path) -> bool;
}
