//! This program's own settings in a small text file.

use std::collections::BTreeMap;
use std::fs::{File, OpenOptions};
use std::io::{ErrorKind, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use sx_application::ports::Preferences;
use sx_application::{AppError, Result};

use crate::properties;

/// `key=value` lines (properties syntax, UTF-8) in this program's own
/// configuration folder. The folder and the file appear at the first `set`.
/// Every `set` replaces the file in one step, so a crash never leaves half a
/// file behind.
#[derive(Debug)]
pub struct FilePreferences {
    file: PathBuf,
    values: Mutex<BTreeMap<String, String>>,
}

impl FilePreferences {
    /// Reads the file if it exists. Creates nothing.
    pub fn open(file: impl Into<PathBuf>) -> Result<Self> {
        let file = file.into();
        let values = match std::fs::read(&file) {
            Ok(bytes) => properties::parse(&String::from_utf8_lossy(&bytes)),
            Err(error) if error.kind() == ErrorKind::NotFound => BTreeMap::new(),
            Err(error) => return Err(io_error("read", &file, &error)),
        };
        Ok(Self {
            file,
            values: Mutex::new(values),
        })
    }

    fn save(&self, values: &BTreeMap<String, String>) -> Result<()> {
        let mut text = String::new();
        for (key, value) in values {
            properties::write_entry(&mut text, key, value);
        }
        replace_private(&self.file, text.as_bytes())
    }
}

/// Replaces a file in one step with one only the user can read, creating
/// its folder first when needed.
pub(crate) fn replace_private(file: &Path, bytes: &[u8]) -> Result<()> {
    let dir = file.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir).map_err(|error| io_error("create", dir, &error))?;

    // The temporary file is in the same folder, so the rename cannot
    // cross file systems and is atomic.
    let mut name = file.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".{}.tmp", std::process::id()));
    let temporary = file.with_file_name(name);
    let written = write_private(&temporary, bytes).and_then(|()| std::fs::rename(&temporary, file));
    written.map_err(|error| {
        let _ = std::fs::remove_file(&temporary);
        io_error("write", file, &error)
    })
}

/// Writes a file only the user can read, and waits until it is on disk.
fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut file: File = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

/// Keys that only change how this program looks and where its dialogs
/// start; they are the same for every data folder. Everything else (network,
/// privacy, console, anything that changes how the core is started or what
/// it stores) belongs to one data folder.
pub const GLOBAL_KEY_PREFIXES: [&str; 3] = ["gui.", "files.", "window."];

/// The program's preferences as one [`Preferences`]: the keys of
/// [`GLOBAL_KEY_PREFIXES`] go to the global file, all others to the file of
/// the data folder in use. So a setting changed while running on a scratch
/// folder never applies to the real data, and the other way round.
pub struct RoutedPreferences {
    global: Box<dyn Preferences>,
    data: Box<dyn Preferences>,
}

impl std::fmt::Debug for RoutedPreferences {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RoutedPreferences").finish_non_exhaustive()
    }
}

impl RoutedPreferences {
    pub fn new(global: Box<dyn Preferences>, data: Box<dyn Preferences>) -> Self {
        Self { global, data }
    }

    fn of(&self, key: &str) -> &dyn Preferences {
        if GLOBAL_KEY_PREFIXES.iter().any(|prefix| key.starts_with(prefix)) {
            &*self.global
        } else {
            &*self.data
        }
    }
}

impl Preferences for RoutedPreferences {
    fn get(&self, key: &str) -> Option<String> {
        self.of(key).get(key)
    }

    fn set(&self, key: &str, value: &str) -> Result<()> {
        self.of(key).set(key, value)
    }
}

pub(crate) fn io_error(action: &str, path: &Path, error: &std::io::Error) -> AppError {
    AppError::Io(format!("Cannot {action} {}: {error}", path.display()))
}

impl Preferences for FilePreferences {
    fn get(&self, key: &str) -> Option<String> {
        self.values
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(key)
            .cloned()
    }

    fn set(&self, key: &str, value: &str) -> Result<()> {
        // The lock is held over the write so that two threads cannot rename
        // their files in the wrong order.
        let mut values = self
            .values
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if values.get(key).map(String::as_str) == Some(value) {
            return Ok(());
        }
        let previous = values.insert(key.to_owned(), value.to_owned());
        let saved = self.save(&values);
        if saved.is_err() {
            // Memory must not claim what the disk does not have.
            match previous {
                Some(old) => values.insert(key.to_owned(), old),
                None => values.remove(key),
            };
        }
        saved
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::testing::scratch_dir;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn data_settings_stay_with_their_data_folder() {
        let dir = scratch_dir("prefs-routed");
        let routed = |data: &str| {
            RoutedPreferences::new(
                Box::new(FilePreferences::open(dir.join("global.properties")).unwrap()),
                Box::new(FilePreferences::open(dir.join(data)).unwrap()),
            )
        };
        let scratch = routed("scratch.properties");
        scratch.set("network.NetworkUseSocksProxy", "false").unwrap();
        scratch.set("privacy.encryptLocalFiles", "false").unwrap();
        scratch.set("gui.theme", "dark").unwrap();
        let real = routed("real.properties");
        assert_eq!(real.get("network.NetworkUseSocksProxy"), None);
        assert_eq!(real.get("privacy.encryptLocalFiles"), None);
        assert_eq!(real.get("gui.theme").as_deref(), Some("dark"));
        assert_eq!(routed("scratch.properties").get("network.NetworkUseSocksProxy").as_deref(), Some("false"));
    }

    #[test]
    fn nothing_is_created_until_the_first_set() {
        let dir = scratch_dir("prefs-lazy");
        let file = dir.join("config/simplex-lite/preferences.properties");
        let prefs = FilePreferences::open(&file).unwrap();
        assert_eq!(prefs.get("theme"), None);
        assert!(!dir.join("config").exists());

        prefs.set("theme", "dark").unwrap();
        assert!(file.is_file());
        assert_eq!(
            std::fs::metadata(&file).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }

    #[test]
    fn values_survive_reopening() {
        let dir = scratch_dir("prefs-round-trip");
        let file = dir.join("preferences.properties");
        let cases = [
            ("theme", "dark"),
            ("draft.chat 1", " two\nlines = with : signs \\ and a tab\t"),
            ("имя", "Жанна 😀"),
            ("empty", ""),
            ("#odd=key!", "#value"),
        ];
        {
            let prefs = FilePreferences::open(&file).unwrap();
            for (key, value) in cases {
                prefs.set(key, value).unwrap();
                assert_eq!(prefs.get(key).as_deref(), Some(value));
            }
            prefs.set("theme", "light").unwrap();
        }
        let prefs = FilePreferences::open(&file).unwrap();
        assert_eq!(prefs.get("theme").as_deref(), Some("light"));
        for (key, value) in &cases[1..] {
            assert_eq!(prefs.get(key).as_deref(), Some(*value), "key {key:?}");
        }
    }

    #[test]
    fn no_temporary_file_is_left_behind() {
        let dir = scratch_dir("prefs-atomic");
        let file = dir.join("preferences.properties");
        let prefs = FilePreferences::open(&file).unwrap();
        prefs.set("a", "1").unwrap();
        prefs.set("b", "2").unwrap();
        let names: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(names, ["preferences.properties"]);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "a=1\nb=2\n");
    }

    #[test]
    fn a_failed_write_is_an_error_and_keeps_the_old_value() {
        let dir = scratch_dir("prefs-fail");
        // The parent "folder" is a file, so nothing can be created in it.
        std::fs::write(dir.join("blocker"), "x").unwrap();
        let prefs = FilePreferences::open(dir.join("blocker/preferences.properties"));
        // Opening may already fail (ENOTDIR); if it does not, setting must.
        if let Ok(prefs) = prefs {
            assert!(matches!(prefs.set("a", "1"), Err(AppError::Io(_))));
            assert_eq!(prefs.get("a"), None);
        }
    }

    #[test]
    fn concurrent_sets_all_land() {
        let dir = scratch_dir("prefs-threads");
        let file = dir.join("preferences.properties");
        let prefs = std::sync::Arc::new(FilePreferences::open(&file).unwrap());
        let threads: Vec<_> = (0..8)
            .map(|n| {
                let prefs = prefs.clone();
                std::thread::spawn(move || prefs.set(&format!("k{n}"), &n.to_string()).unwrap())
            })
            .collect();
        for thread in threads {
            thread.join().unwrap();
        }
        let reopened = FilePreferences::open(&file).unwrap();
        for n in 0..8 {
            assert_eq!(reopened.get(&format!("k{n}")), Some(n.to_string()));
        }
    }
}
