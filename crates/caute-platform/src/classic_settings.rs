//! A read-only view of the classic desktop app's `settings.properties`.
//!
//! Nothing here can write: the type only ever holds text that was read once.
//! Key names and defaults are those of `AppPreferences` in `SimpleXAPI.kt`.

use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::path::Path;

use caute_application::ports::PassphraseSource;
use caute_application::{AppError, Result};

use crate::{base64, properties};

/// What the classic app's settings say about the database passphrase.
#[derive(Clone, PartialEq, Eq)]
pub enum StoredPassphrase {
    /// `StoreDBPassphrase=false`: the user types it at every start.
    AskUser,
    /// Storing is on and this is the passphrase.
    Stored(String),
    /// Storing is on (the default) but no value is there. The classic app
    /// then opens the database with an empty passphrase.
    Missing,
}

// The passphrase must not end up in a log through `{:?}`.
impl std::fmt::Debug for StoredPassphrase {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::AskUser => "AskUser",
            Self::Stored(_) => "Stored(..)",
            Self::Missing => "Missing",
        })
    }
}

/// The classic app's settings as they were when the file was read.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct ClassicSettings {
    values: BTreeMap<String, String>,
}

// Values may hold secrets; only the key names are shown.
impl std::fmt::Debug for ClassicSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ClassicSettings")
            .field("keys", &self.values.keys().collect::<Vec<_>>())
            .finish()
    }
}

impl ClassicSettings {
    /// No settings at all: every getter answers with the classic default.
    pub fn empty() -> Self {
        Self::default()
    }

    /// Reads the file once. A missing file is the same as an empty one (the
    /// classic app treats it so); any other failure is reported, because
    /// running with defaults could silently drop the user's proxy.
    pub fn load(file: &Path) -> Result<Self> {
        match std::fs::read(file) {
            // The classic app writes UTF-8; a stray byte must not hide the rest.
            Ok(bytes) => Ok(Self::parse(&String::from_utf8_lossy(&bytes))),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(Self::empty()),
            Err(error) => Err(AppError::Io(format!(
                "Cannot read {}: {error}",
                file.display()
            ))),
        }
    }

    /// [`ClassicSettings::load`] for an optional file, as
    /// [`crate::DataPaths::classic_settings_file`] gives it.
    pub fn load_optional(file: Option<&Path>) -> Result<Self> {
        file.map_or_else(|| Ok(Self::empty()), Self::load)
    }

    /// Takes the text of a Java properties file.
    pub fn parse(text: &str) -> Self {
        Self {
            values: properties::parse(text),
        }
    }

    pub fn get(&self, key: &str) -> Option<String> {
        self.values.get(key).cloned()
    }

    /// The settings as a function, for code that takes
    /// `&dyn Fn(&str) -> Option<String>`: pass `&settings.lookup()`.
    pub fn lookup(&self) -> impl Fn(&str) -> Option<String> + '_ {
        move |key| self.get(key)
    }

    /// A boolean the way the classic app reads it: only `true` (any letter
    /// case) is true, a missing key takes the default.
    pub fn flag(&self, key: &str, default: bool) -> bool {
        self.values
            .get(key)
            .map_or(default, |value| value.eq_ignore_ascii_case("true"))
    }

    /// `StoreDBPassphrase`, default on.
    pub fn stores_db_passphrase(&self) -> bool {
        self.flag("StoreDBPassphrase", true)
    }

    /// The stored database passphrase, read as `DatabaseUtils.useDatabaseKey`
    /// reads it on desktop: the "keystore" there encrypts nothing, so
    /// `EncryptedDBPassphrase` is plain Base64 of the passphrase. As in the
    /// Kotlin code the value counts only together with
    /// `InitializationVectorDBPassphrase` (which holds the same text).
    pub fn db_passphrase(&self) -> StoredPassphrase {
        if !self.stores_db_passphrase() {
            return StoredPassphrase::AskUser;
        }
        let decoded = |key: &str| self.values.get(key).and_then(|value| base64::decode(value));
        match (
            decoded("EncryptedDBPassphrase"),
            decoded("InitializationVectorDBPassphrase"),
        ) {
            // Java's `String(bytes)` also replaces malformed UTF-8.
            (Some(passphrase), Some(_)) => {
                StoredPassphrase::Stored(String::from_utf8_lossy(&passphrase).into_owned())
            }
            _ => StoredPassphrase::Missing,
        }
    }

    /// `PrivacyEncryptLocalFiles`, default on: goes to the core as
    /// `/_files_encrypt on|off` right after the database is opened.
    pub fn encrypts_local_files(&self) -> bool {
        self.flag("PrivacyEncryptLocalFiles", true)
    }

    /// `ChatStopped`: the user stopped the chat in the classic app, which
    /// then opens the database but does not start the network.
    pub fn chat_stopped(&self) -> bool {
        self.flag("ChatStopped", false)
    }
}

/// Gives a passphrase only when one is really stored. In the
/// [`StoredPassphrase::Missing`] case the answer is `None` too, so the user
/// is asked (and may leave the field empty) instead of an empty passphrase
/// being tried without anyone knowing.
impl PassphraseSource for ClassicSettings {
    fn stored(&self) -> Option<String> {
        match self.db_passphrase() {
            StoredPassphrase::Stored(passphrase) => Some(passphrase),
            StoredPassphrase::AskUser | StoredPassphrase::Missing => None,
        }
    }

    /// `InitialRandomDBPassphrase`: set when the classic app made the
    /// passphrase itself, cleared when the user set one there.
    fn is_initial_random(&self) -> bool {
        self.flag("InitialRandomDBPassphrase", false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::testing::scratch_dir;

    // "correct horse" and a 32-byte-key-like text, both synthetic.
    const STORED: &str = "StoreDBPassphrase=true\nEncryptedDBPassphrase=Y29ycmVjdCBob3JzZQ\\=\\=\nInitializationVectorDBPassphrase=Y29ycmVjdCBob3JzZQ\\=\\=\n";

    #[test]
    fn stored_passphrase_is_base64_of_the_text() {
        let settings = ClassicSettings::parse(STORED);
        assert_eq!(
            settings.db_passphrase(),
            StoredPassphrase::Stored("correct horse".to_owned())
        );
        assert_eq!(settings.stored().as_deref(), Some("correct horse"));
    }

    #[test]
    fn storing_is_the_default_when_the_flag_is_absent() {
        let settings = ClassicSettings::parse(
            "EncryptedDBPassphrase=cGFzcw==\nInitializationVectorDBPassphrase=cGFzcw==\n",
        );
        assert_eq!(settings.stored().as_deref(), Some("pass"));
    }

    #[test]
    fn a_random_key_is_stored_as_base64_of_its_base64_text() {
        // The classic app makes 32 random bytes, uses their Base64 text as
        // the passphrase, and stores the Base64 of that text.
        let passphrase = base64::encode(&[7u8; 32]);
        let stored = base64::encode(passphrase.as_bytes());
        let text = format!("EncryptedDBPassphrase={stored}\nInitializationVectorDBPassphrase={stored}\nInitialRandomDBPassphrase=true\n");
        let settings = ClassicSettings::parse(&text);
        assert_eq!(settings.stored(), Some(passphrase));
        // review F3: whether the user knows it.
        assert!(settings.is_initial_random());
        assert!(!ClassicSettings::parse(STORED).is_initial_random());
    }

    #[test]
    fn not_stored_means_ask_the_user() {
        let text = STORED.replace("StoreDBPassphrase=true", "StoreDBPassphrase=false");
        let settings = ClassicSettings::parse(&text);
        assert_eq!(settings.db_passphrase(), StoredPassphrase::AskUser);
        assert_eq!(settings.stored(), None);
    }

    #[test]
    fn a_missing_or_unreadable_value_is_not_a_passphrase() {
        assert_eq!(
            ClassicSettings::empty().db_passphrase(),
            StoredPassphrase::Missing
        );
        assert_eq!(ClassicSettings::empty().stored(), None);
        // The Kotlin code needs both keys.
        let only_one = ClassicSettings::parse("EncryptedDBPassphrase=cGFzcw==\n");
        assert_eq!(only_one.db_passphrase(), StoredPassphrase::Missing);
        let broken = ClassicSettings::parse(
            "EncryptedDBPassphrase=***\nInitializationVectorDBPassphrase=***\n",
        );
        assert_eq!(broken.db_passphrase(), StoredPassphrase::Missing);
    }

    #[test]
    fn typed_getters_use_the_classic_defaults() {
        let none = ClassicSettings::empty();
        assert!(none.stores_db_passphrase());
        assert!(none.encrypts_local_files());
        assert!(!none.chat_stopped());

        let set = ClassicSettings::parse(
            "PrivacyEncryptLocalFiles=false\nChatStopped=TRUE\nDeveloperTools=true\nConfirmDBUpgrades=true\nNetworkUseSocksProxy=true\n",
        );
        assert!(!set.encrypts_local_files());
        assert!(set.chat_stopped());
        // Anything but "true" is false, as with Kotlin's `toBoolean`.
        assert!(!ClassicSettings::parse("ChatStopped=yes").chat_stopped());
    }

    #[test]
    fn lookup_fits_a_dyn_fn_parameter() {
        fn proxy(lookup: &dyn Fn(&str) -> Option<String>) -> Option<String> {
            lookup("NetworkProxyHostPort")
        }
        let settings = ClassicSettings::parse(
            "NetworkProxyHostPort={\"host\"\\:\"localhost\",\"port\"\\:9050}\n",
        );
        assert_eq!(
            proxy(&settings.lookup()).as_deref(),
            Some("{\"host\":\"localhost\",\"port\":9050}")
        );
        assert_eq!(settings.get("Absent"), None);
    }

    #[test]
    fn debug_output_shows_no_values() {
        let settings = ClassicSettings::parse(STORED);
        let shown = format!("{settings:?} {:?}", settings.db_passphrase());
        assert!(shown.contains("EncryptedDBPassphrase"));
        assert!(!shown.contains("Y29y") && !shown.contains("correct horse"));
    }

    #[test]
    fn loading_reads_without_changing_the_file() {
        let dir = scratch_dir("classic-settings");
        let file = dir.join("settings.properties");
        std::fs::write(&file, STORED).unwrap();
        let before = std::fs::metadata(&file).unwrap().modified().unwrap();

        let settings = ClassicSettings::load(&file).unwrap();
        assert_eq!(settings.stored().as_deref(), Some("correct horse"));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), STORED);
        assert_eq!(
            std::fs::metadata(&file).unwrap().modified().unwrap(),
            before
        );
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
    }

    #[test]
    fn a_missing_file_is_empty_and_other_failures_are_errors() {
        let dir = scratch_dir("classic-settings-missing");
        assert_eq!(
            ClassicSettings::load(&dir.join("absent.properties")).unwrap(),
            ClassicSettings::empty()
        );
        assert_eq!(
            ClassicSettings::load_optional(None).unwrap(),
            ClassicSettings::empty()
        );
        // A folder cannot be read as a file.
        assert!(matches!(ClassicSettings::load(&dir), Err(AppError::Io(_))));
    }
}
