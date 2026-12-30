//! File transfers, the local copies of files, and markdown.

use std::path::{Path, PathBuf};

use caute_application::ports::{FileTransfers, LocalFiles, Markdown};
use caute_application::{AppError, Result};
use caute_domain::{FileId, FileTransfer, FormattedText};
use caute_wire::commands;
use caute_wire::responses::Response;

use crate::errors;
use crate::gateway::CoreGateway;
use crate::map;
use crate::picture::{self, Picture};
use crate::session::unexpected;

impl FileTransfers for CoreGateway {
    fn receive(&self, file: FileId) -> Result<()> {
        let command =
            commands::receive_file(file.0, self.config.approve_unknown_file_relays, self.encrypts_local_files(), None);
        match self.request(&command)? {
            Response::RcvFileAcceptedSndCancelled { .. } => {
                Err(AppError::NotAllowed("The sender cancelled this file.".to_owned()))
            }
            // The item now says where the file will be: tell the application.
            accepted @ Response::RcvFileAccepted { .. } => {
                self.announce_response(accepted);
                Ok(())
            }
            other => Err(unexpected(&command, &other)),
        }
    }

    fn cancel(&self, file: FileId) -> Result<()> {
        let response = self.request(&commands::cancel_file(file.0))?;
        self.announce_response(response);
        Ok(())
    }
}

impl CoreGateway {
    /// Where the stored copy of a file is.
    fn stored_path(&self, file: &FileTransfer) -> Result<PathBuf> {
        let local = file.local_path.as_deref().ok_or_else(|| AppError::NotFound("The local copy of the file".to_owned()))?;
        // Received files are named relative to the files folder; a file sent
        // by an older version may be recorded with its full path.
        let path = self.folders.files.join(local);
        if path.is_file() {
            Ok(path)
        } else {
            Err(AppError::NotFound("The local copy of the file".to_owned()))
        }
    }

    fn decrypt(&self, stored: &Path, key: &str, nonce: &str, destination: &Path) -> Result<()> {
        self.runtime()?.decrypt_file(stored, key, nonce, destination).map_err(|error| errors::ffi_error(&error))
    }
}

/// The start of the name of each folder holding a decrypted copy.
const DECRYPTED_PREFIX: &str = "open-";

impl CoreGateway {
    /// Removes every decrypted copy of an encrypted local file that
    /// [`LocalFiles::readable`] made. Call it when a session opens and when
    /// it stops (or the profile or chat that showed them is closed); best
    /// effort, as nothing can be done about a copy that cannot be removed.
    pub fn remove_decrypted_copies(&self) {
        self.remove_copies(|_| true);
    }

    /// Removes the private folders whose name, after the prefix, is `wanted`.
    fn remove_copies(&self, wanted: impl Fn(&str) -> bool) {
        let Ok(entries) = std::fs::read_dir(&self.folders.temp) else { return };
        for entry in entries.flatten() {
            let is_copy = entry.file_name().to_str().and_then(|name| name.strip_prefix(DECRYPTED_PREFIX)).is_some_and(&wanted);
            // `file_type` does not follow links: a link is removed, not its target.
            if is_copy && entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                let _ = std::fs::remove_dir_all(entry.path());
            }
        }
    }
}

/// An empty folder at `path` that only this user can enter.
fn private_folder(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() => std::fs::remove_dir_all(path)?,
        Ok(_) => std::fs::remove_file(path)?,
        Err(_) => {}
    }
    std::fs::DirBuilder::new().mode(0o700).create(path)?;
    // The umask can only take permissions away, never add any; set it plainly anyway.
    set_mode(path, 0o700)
}

fn set_mode(path: &Path, mode: u32) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
}

impl LocalFiles for CoreGateway {
    fn readable(&self, file: &FileTransfer) -> Result<PathBuf> {
        let stored = self.stored_path(file)?;
        let Some((key, nonce)) = &file.encryption else {
            return Ok(stored);
        };
        // A decrypted copy in a folder of its own in the temp folder; the
        // file id keeps two files of the same name apart. The folder is made
        // afresh and private before anything is decrypted into it, so the
        // plain text is never readable by other users, whatever the umask;
        // `remove_decrypted_copies` takes it away again.
        let folder = self.folders.temp.join(format!("{DECRYPTED_PREFIX}{}", file.id));
        private_folder(&folder).map_err(|error| errors::io_error("The temporary folder", &error))?;
        let copy = folder.join(caute_domain::sanitize::file_name(&file.name));
        self.decrypt(&stored, key, nonce, &copy)?;
        set_mode(&copy, 0o600).map_err(|error| errors::io_error("The temporary copy", &error))?;
        Ok(copy)
    }

    fn read(&self, file: &FileTransfer) -> Result<Vec<u8>> {
        let stored = self.stored_path(file)?;
        match &file.encryption {
            // Decrypted in memory by the core: no plain copy is written.
            Some((key, nonce)) => self.runtime()?.read_file(&stored, key, nonce).map_err(|error| errors::ffi_error(&error)),
            None => std::fs::read(&stored).map_err(|error| errors::io_error("The file", &error)),
        }
    }

    fn stage(&self, name: &str, bytes: &[u8]) -> Result<PathBuf> {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        // In a private folder of its own, like the decrypted copies, and
        // removed with them when the session ends.
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |time| time.as_nanos());
        let folder = self.folders.temp.join(format!("{DECRYPTED_PREFIX}pasted-{stamp}"));
        private_folder(&folder).map_err(|error| errors::io_error("The temporary folder", &error))?;
        let path = folder.join(caute_domain::sanitize::file_name(name));
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)
            .map_err(|error| errors::io_error("The pasted picture", &error))?;
        file.write_all(bytes).map_err(|error| errors::io_error("The pasted picture", &error))?;
        Ok(path)
    }

    fn forget_copies(&self) {
        // Named by the file's id; a staged picture's folder is not.
        self.remove_copies(|name| name.parse::<i64>().is_ok());
    }

    fn export(&self, file: &FileTransfer, destination: &Path) -> Result<()> {
        let stored = self.stored_path(file)?;
        // Checked here, with the destination named: the core's decryption
        // reports any failure as one about the file it reads.
        check_writable(destination)?;
        match &file.encryption {
            // The destination was just found writable, so what fails here is
            // reading or decrypting the stored copy; the core's own text
            // names only a path, which reads as if the destination were at fault.
            Some((key, nonce)) => self
                .runtime()?
                .decrypt_file(&stored, key, nonce, destination)
                .map_err(|error| AppError::Io(format!("Cannot decrypt the stored file {}: {}", stored.display(), ffi_reason(&error)))),
            None => copy(&stored, destination),
        }
    }

    fn thumbnail(&self, image: &Path) -> Result<String> {
        let picture = Picture::open(image).map_err(|error| AppError::Io(error.0))?;
        picture.preview(picture::MAX_PREVIEW_CHARS).map_err(|error| AppError::Io(error.0))
    }
}

/// The core's own words about a file failure, without this program's prefix.
fn ffi_reason(error: &caute_ffi::FfiError) -> String {
    match error {
        caute_ffi::FfiError::File(reason) => reason.clone(),
        other => other.to_string(),
    }
}

/// Copies a file, saying which side failed.
fn copy(stored: &Path, destination: &Path) -> Result<()> {
    let mut source =
        std::fs::File::open(stored).map_err(|error| AppError::Io(format!("Cannot read the stored file {}: {error}", stored.display())))?;
    let mut target = std::fs::File::create(destination)
        .map_err(|error| AppError::Io(format!("Cannot write to {}: {error}", destination.display())))?;
    std::io::copy(&mut source, &mut target)
        .map(|_| ())
        .map_err(|error| AppError::Io(format!("Cannot write to {}: {error}", destination.display())))
}

/// Makes sure a file can be created at `destination`, without leaving one
/// behind and without touching a file that is already there.
fn check_writable(destination: &Path) -> Result<()> {
    let refuse = |why: &dyn std::fmt::Display| AppError::Io(format!("Cannot write to {}: {why}", destination.display()));
    if destination.is_dir() {
        return Err(refuse(&"it is a folder"));
    }
    let existed = destination.exists();
    match std::fs::OpenOptions::new().write(true).create(true).truncate(false).open(destination) {
        Ok(_) => {
            if !existed {
                let _ = std::fs::remove_file(destination);
            }
            Ok(())
        }
        Err(error) => Err(refuse(&error)),
    }
}

impl Markdown for CoreGateway {
    fn parse(&self, text: &str) -> FormattedText {
        // Formatting is decoration: on any failure the text is shown plain.
        self.runtime()
            .ok()
            .and_then(|runtime| runtime.parse_markdown(text).ok())
            .map_or_else(|| FormattedText::plain(text), |json| map::text::parsed(&json, text))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::GatewayConfig;
    use std::os::unix::fs::PermissionsExt;

    fn data_folder(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("caute-gateway-files-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        folder
    }

    #[test]
    fn the_folder_of_a_decrypted_copy_is_private_and_fresh() {
        let folder = data_folder("private").join("tmp").join("open-7");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("old"), b"left over").unwrap();
        set_mode(&folder, 0o755).unwrap();
        private_folder(&folder).unwrap();
        assert_eq!(std::fs::metadata(&folder).unwrap().permissions().mode() & 0o777, 0o700);
        assert!(!folder.join("old").exists());
        let _ = std::fs::remove_dir_all(folder.parent().unwrap().parent().unwrap());
    }

    // review app-1
    #[test]
    fn forgetting_copies_leaves_a_pasted_picture_that_waits_to_be_sent() {
        let data = data_folder("forget");
        let gateway = CoreGateway::new(GatewayConfig::new(&data));
        let pasted = gateway.stage("pasted.png", b"picture").unwrap();
        let copy = data.join("tmp").join("open-7");
        std::fs::create_dir_all(&copy).unwrap();
        std::fs::write(copy.join("secret.txt"), b"plain").unwrap();
        gateway.forget_copies();
        assert!(!copy.exists() && pasted.exists());
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn decrypted_copies_are_removed_and_nothing_else() {
        let data = data_folder("sweep");
        let gateway = CoreGateway::new(GatewayConfig::new(&data));
        let temp = data.join("tmp");
        for name in ["open-1", "open-2"] {
            std::fs::create_dir_all(temp.join(name)).unwrap();
            std::fs::write(temp.join(name).join("secret.txt"), b"plain").unwrap();
        }
        std::fs::create_dir_all(temp.join("other")).unwrap();
        std::fs::write(temp.join("open-file"), b"not a folder").unwrap();
        gateway.remove_decrypted_copies();
        assert!(!temp.join("open-1").exists() && !temp.join("open-2").exists());
        assert!(temp.join("other").exists() && temp.join("open-file").exists());
        let _ = std::fs::remove_dir_all(&data);
    }
}
