//! The database as a thing on disk, and stopping and closing the core.

use std::path::{Path, PathBuf};

use serde_json::Value;

use caute_application::ports::{CoreControl, DataReset, Database, Session, StorageUsage};
use caute_application::{AppError, Result};
use caute_wire::commands;

use crate::config::Folders;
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

/// Runs `import`, which has the core put the content of `archive` in place
/// of the data, and deletes what the core leaves of the old data: backups of
/// the databases, files the archive did not replace, unfinished transfers.
///
/// Nothing is deleted unless everything was imported, and nothing outside
/// the data folder: a folder that is a link to another place is left alone.
/// Returns the problems, with what was kept.
fn replace_data(folders: &Folders, archive: &Path, import: impl FnOnce() -> Result<Vec<String>>) -> Result<Vec<String>> {
    let kept = [folders.files.clone(), folders.assets.join("wallpapers")];
    let old: Vec<(PathBuf, FileState)> = kept.iter().filter(|folder| is_inside(folder, folders)).flat_map(|folder| file_states(folder)).collect();
    let mut problems = import()?;
    if !problems.is_empty() {
        // An old file may be the only copy of one that was not restored.
        problems.push("the old files and database backups were kept".to_owned());
        return Ok(problems);
    }
    let archive = std::fs::canonicalize(archive).unwrap_or_else(|_| archive.to_owned());
    let mut failed = |path: &Path, result: std::io::Result<()>| match result {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => problems.push(format!("old data was kept in {}: {error}", path.display())),
        _ => {}
    };
    for database in ["_chat.db.bak", "_agent.db.bak"] {
        let mut backup = folders.database_prefix.clone().into_os_string();
        backup.push(database);
        failed(Path::new(&backup), std::fs::remove_file(&backup));
    }
    for (file, state) in old {
        // The core replaced the files that are in the archive.
        let untouched = file_state(&file) == Some(state);
        if untouched && std::fs::canonicalize(&file).is_ok_and(|file| file != archive) {
            failed(&file, std::fs::remove_file(&file));
        }
    }
    if is_inside(&folders.temp, folders) && std::fs::canonicalize(&folders.temp).is_ok_and(|temp| !archive.starts_with(temp)) {
        failed(&folders.temp, std::fs::remove_dir_all(&folders.temp));
    }
    for folder in kept.iter().chain([&folders.temp]).filter(|folder| folder.exists() && !is_inside(folder, folders)) {
        problems.push(format!("old files were kept in {}: it is a link to another folder", folder.display()));
    }
    Ok(problems)
}

/// Whether this folder is there and really lies in the data folder.
fn is_inside(folder: &Path, folders: &Folders) -> bool {
    let data = folders.database_prefix.parent().and_then(|data| std::fs::canonicalize(data).ok());
    let folder = std::fs::canonicalize(folder).ok();
    data.zip(folder).is_some_and(|(data, folder)| folder != data && folder.starts_with(data))
}

/// Which file a name stands for and when it was last changed: different
/// after the core put another one in its place.
type FileState = (u64, i64, i64);

fn file_state(file: &Path) -> Option<FileState> {
    use std::os::unix::fs::MetadataExt;
    // Links are not followed: neither they nor their targets are deleted.
    let meta = std::fs::symlink_metadata(file).ok().filter(std::fs::Metadata::is_file)?;
    Some((meta.ino(), meta.ctime(), meta.ctime_nsec()))
}

/// The files (no folders) in a folder.
fn file_states(folder: &Path) -> Vec<(PathBuf, FileState)> {
    let entries = std::fs::read_dir(folder).into_iter().flatten().flatten();
    entries.filter_map(|entry| file_state(&entry.path()).map(|state| (entry.path(), state))).collect()
}

impl Database for CoreGateway {
    fn exists(&self) -> bool {
        let mut chat_db = self.folders.database_prefix.clone().into_os_string();
        chat_db.push("_chat.db");
        Path::new(&chat_db).exists()
    }

    fn change_passphrase(&self, current: &str, new: &str) -> Result<()> {
        // The command holds both keys: wiped once sent.
        let command = caute_domain::Secret::new(commands::storage_encryption(current, new));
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
        replace_data(&self.folders, archive, || Ok(archive_problems(&self.value(&commands::import_archive(&archive.to_string_lossy()))?)))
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
        let folder = std::env::temp_dir().join(format!("caute-gateway-usage-{}", std::process::id()));
        std::fs::create_dir_all(folder.join("sub")).unwrap();
        std::fs::write(folder.join("a"), b"12345").unwrap();
        std::fs::write(folder.join("b"), b"123").unwrap();
        std::fs::write(folder.join("sub/c"), b"1").unwrap();
        assert_eq!(folder_usage(&folder).unwrap(), StorageUsage { files: 2, bytes: 8 });
        std::fs::remove_dir_all(&folder).unwrap();
    }

    /// A data folder in use, in a temporary folder of its own.
    fn old_data(name: &str) -> (PathBuf, Folders) {
        let root = std::env::temp_dir().join(format!("caute-gateway-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let data = root.join("data");
        let folders = Folders::of(&data);
        for file in [
            "simplex_v1_chat.db", "simplex_v1_agent.db", "simplex_v1_files/old.jpg", "simplex_v1_files/both.jpg",
            "simplex_v1_files/sub/kept", "simplex_v1_assets/wallpapers/old.png", "tmp/rcv.xftp/chunk", "simplex.started", "mine.txt",
        ] {
            write(&data.join(file), "old");
        }
        (root, folders)
    }

    fn write(file: &Path, text: &str) {
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    }

    /// What `importArchive` of core 7.0.4 does with the data folder: the old
    /// databases become backups, the archive's files are put beside the old
    /// ones. Its `copyFile` writes a new file and renames it into place.
    fn import(data: &Path) {
        let put = |file: &str| {
            write(&data.join("new"), "new");
            std::fs::rename(data.join("new"), data.join(file)).unwrap();
        };
        for database in ["simplex_v1_chat.db", "simplex_v1_agent.db"] {
            std::fs::copy(data.join(database), data.join(format!("{database}.bak"))).unwrap();
            put(database);
        }
        put("simplex_v1_files/both.jpg");
        put("simplex_v1_files/new.jpg");
    }

    /// Every file below `folder` with its text, in order.
    fn files(folder: &Path) -> Vec<String> {
        let mut found = Vec::new();
        for entry in std::fs::read_dir(folder).unwrap().flatten() {
            let name = entry.file_name().into_string().unwrap();
            if entry.path().is_dir() {
                found.extend(files(&entry.path()).into_iter().map(|file| format!("{name}/{file}")));
            } else {
                found.push(format!("{name}={}", std::fs::read_to_string(entry.path()).unwrap()));
            }
        }
        found.sort();
        found
    }

    // review: database.rs:81
    #[test]
    fn an_import_leaves_nothing_of_the_old_data() {
        let (root, folders) = old_data("import");
        let data = root.join("data");
        // The archive lies among the files, as one received in a chat does.
        let archive = data.join("simplex_v1_files/backup.zip");
        write(&archive, "zip");
        let problems = replace_data(&folders, &archive, || {
            import(&data);
            Ok(Vec::new())
        });
        assert_eq!(problems, Ok(Vec::new()));
        assert_eq!(
            files(&data),
            [
                "mine.txt=old", "simplex.started=old", "simplex_v1_agent.db=new", "simplex_v1_chat.db=new",
                "simplex_v1_files/backup.zip=zip", "simplex_v1_files/both.jpg=new", "simplex_v1_files/new.jpg=new",
                "simplex_v1_files/sub/kept=old",
            ]
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn an_import_that_failed_deletes_nothing() {
        let (root, folders) = old_data("import-failed");
        let data = root.join("data");
        let before = files(&data);
        let archive = root.join("backup.zip");
        assert!(replace_data(&folders, &archive, || Err(AppError::Core("not a zip".into()))).is_err());
        assert_eq!(files(&data), before);
        // Not everything could be restored: what is there may be all there is.
        let problems = replace_data(&folders, &archive, || {
            import(&data);
            Ok(vec!["fileError both.jpg".to_owned()])
        })
        .unwrap();
        assert_eq!(problems, ["fileError both.jpg", "the old files and database backups were kept"]);
        assert!(files(&data).contains(&"simplex_v1_files/old.jpg=old".to_owned()) && data.join("simplex_v1_chat.db.bak").exists());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn an_import_deletes_nothing_outside_the_data_folder() {
        let (root, folders) = old_data("import-link");
        let data = root.join("data");
        // The user moved the files folder to another place and linked it.
        std::fs::rename(&folders.files, root.join("elsewhere")).unwrap();
        std::os::unix::fs::symlink(root.join("elsewhere"), &folders.files).unwrap();
        let problems = replace_data(&folders, &root.join("backup.zip"), || {
            import(&data);
            Ok(Vec::new())
        })
        .unwrap();
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(problems[0].contains("simplex_v1_files") && root.join("elsewhere/old.jpg").exists());
        assert!(!data.join("simplex_v1_chat.db.bak").exists());
        std::fs::remove_dir_all(&root).unwrap();
    }
}
