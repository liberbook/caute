//! The database as a thing on disk, and stopping and closing the core.

use std::path::Path;

use serde_json::Value;

use sx_application::ports::{CoreControl, DataReset, Database, Session, StorageUsage};
use sx_application::{AppError, Result};
use sx_wire::commands;

use crate::errors;
use crate::gateway::CoreGateway;

/// What an archive could not hold or restore, as texts.
fn archive_problems(result: &Value) -> Vec<String> {
    let problems = result["archiveErrors"].as_array().into_iter().flatten();
    problems
        .map(|problem| {
            let what = problem["type"].as_str().unwrap_or("problem");
            let file = problem["file"].as_str().map(|file| format!(" {file}")).unwrap_or_default();
            let why = problem["importError"].as_str().or_else(|| problem["exportError"].as_str()).unwrap_or_default();
            format!("{what}{file}: {why}").trim_end_matches([':', ' ']).to_owned()
        })
        .collect()
}

fn folder_usage(folder: &Path) -> std::io::Result<StorageUsage> {
    let mut usage = StorageUsage::default();
    for entry in std::fs::read_dir(folder)? {
        let meta = entry?.metadata()?;
        if meta.is_file() {
            usage.files += 1;
            usage.bytes += meta.len();
        }
    }
    Ok(usage)
}

impl Database for CoreGateway {
    fn exists(&self) -> bool {
        let mut chat_db = self.folders.database_prefix.clone().into_os_string();
        chat_db.push("_chat.db");
        Path::new(&chat_db).exists()
    }

    fn change_passphrase(&self, current: &str, new: &str) -> Result<()> {
        // The command holds both keys: wiped once sent.
        let command = sx_domain::Secret::new(commands::storage_encryption(current, new));
        let answer = self.ask(command.expose())?;
        match answer {
            Ok(_) => Ok(()),
            // Told apart for the user; in both cases nothing was changed.
            Err(error) if error.has_tag("errorNotADatabase") => {
                Err(AppError::NotAllowed("The current passphrase is wrong.".to_owned()))
            }
            Err(error) if error.has_tag("errorPlaintext") => {
                Err(AppError::NotAllowed("The database is not encrypted: leave the current passphrase empty.".to_owned()))
            }
            Err(error) if error.has_tag("errorEncrypted") => {
                Err(AppError::NotAllowed("The database is encrypted: the current passphrase is needed.".to_owned()))
            }
            Err(error) => Err(errors::chat_error(&error)),
        }
    }

    fn export(&self, archive: &Path) -> Result<Vec<String>> {
        // The core lists this folder and fails when it is missing; the
        // classic app creates it at start.
        let wallpapers = self.folders.assets.join("wallpapers");
        std::fs::create_dir_all(&wallpapers).map_err(|error| errors::io_error("The assets folder", &error))?;
        if let Some(folder) = archive.parent().filter(|folder| !folder.as_os_str().is_empty() && !folder.is_dir()) {
            return Err(AppError::Io(format!("Cannot write to {}: the folder {} does not exist", archive.display(), folder.display())));
        }
        Ok(archive_problems(&self.value(&commands::export_archive(&archive.to_string_lossy()))?))
    }

    fn import(&self, archive: &Path) -> Result<Vec<String>> {
        if !archive.is_file() {
            return Err(AppError::Io(format!("Cannot read the archive {}", archive.display())));
        }
        Ok(archive_problems(&self.value(&commands::import_archive(&archive.to_string_lossy()))?))
    }

    fn files_usage(&self) -> Result<StorageUsage> {
        if !self.folders.files.is_dir() {
            return Ok(StorageUsage::default());
        }
        folder_usage(&self.folders.files).map_err(|error| errors::io_error("The files folder", &error))
    }

    fn delete_files(&self) -> Result<StorageUsage> {
        let mut freed = StorageUsage::default();
        if !self.folders.files.is_dir() {
            return Ok(freed);
        }
        let entries = std::fs::read_dir(&self.folders.files).map_err(|error| errors::io_error("The files folder", &error))?;
        for entry in entries.flatten() {
            let Ok(meta) = entry.metadata() else { continue };
            // Only the files themselves: nothing else lives in this folder,
            // and a folder someone put there is not this program's to delete.
            if meta.is_file() && std::fs::remove_file(entry.path()).is_ok() {
                freed.files += 1;
                freed.bytes += meta.len();
            }
        }
        Ok(freed)
    }
}

impl DataReset for CoreGateway {
    fn delete_all(&self) -> Result<()> {
        match self.ask(&commands::delete_storage())? {
            Ok(_) => {}
            Err(error) if error.reason() == "chatNotStopped" => {
                return Err(AppError::NotAllowed("Stop the chat before deleting its data.".to_owned()));
            }
            Err(error) => return Err(errors::chat_error(&error)),
        }
        // The core closed its stores and removed the databases and its
        // folders. Its handle is of no use any more; closing what is closed
        // already may be refused, which changes nothing.
        if let Some(core) = self.set_core(None) {
            let _ = core.close_store();
        }
        self.forget_session();
        // What the core leaves behind, as the classic app clears it: backups
        // of the databases, and whatever is left in the folders.
        for suffix in ["_chat.db", "_agent.db", "_chat.db.bak", "_agent.db.bak"] {
            let mut file = self.folders.database_prefix.clone().into_os_string();
            file.push(suffix);
            match std::fs::remove_file(&file) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(errors::io_error("The database file", &error)),
            }
        }
        for folder in [&self.folders.files, &self.folders.temp, &self.folders.assets] {
            match std::fs::remove_dir_all(folder) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(errors::io_error("A folder of the chat", &error)),
            }
        }
        Ok(())
    }
}

impl CoreControl for CoreGateway {
    fn stop_chat(&self) -> Result<()> {
        match self.ask(&commands::stop_chat())? {
            Ok(_) => Ok(()),
            Err(error) if error.reason() == "chatNotStarted" => Ok(()),
            Err(error) => Err(errors::chat_error(&error)),
        }
    }

    fn close(&self) -> Result<()> {
        Session::stop(self)
    }

    fn is_running(&self) -> Result<bool> {
        if !self.is_open() {
            return Ok(false);
        }
        Ok(self.value(&commands::check_chat_running())?["type"].as_str() == Some("chatRunning"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn archive_problems_read_as_text() {
        let result = json!({"type": "archiveImported", "archiveErrors": [
            {"type": "import", "importError": "no file"},
            {"type": "fileError", "file": "a.jpg", "importError": "bad zip"},
            {"type": "odd"}]});
        assert_eq!(archive_problems(&result), ["import: no file", "fileError a.jpg: bad zip", "odd"]);
        assert!(archive_problems(&json!({"type": "archiveExported", "archiveErrors": []})).is_empty());
    }

    #[test]
    fn usage_counts_files_only() {
        let folder = std::env::temp_dir().join(format!("sx-gateway-usage-{}", std::process::id()));
        std::fs::create_dir_all(folder.join("sub")).unwrap();
        std::fs::write(folder.join("a"), b"12345").unwrap();
        std::fs::write(folder.join("b"), b"123").unwrap();
        std::fs::write(folder.join("sub/c"), b"1").unwrap();
        assert_eq!(folder_usage(&folder).unwrap(), StorageUsage { files: 2, bytes: 8 });
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
