//! Where the data and the settings are.

use std::path::{Component, Path, PathBuf};

use sx_application::{AppError, Result};

/// What the command line may change.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PathOverrides {
    /// `--data-dir`: use this folder instead of the classic app's data.
    pub data_dir: Option<PathBuf>,
    /// Read the classic app's settings from this folder. Needed only with a
    /// custom data folder, which otherwise gets no classic settings.
    pub classic_config_dir: Option<PathBuf>,
}

/// The folders this program works with.
///
/// The classic desktop app keeps its data in `$XDG_DATA_HOME/simplex` and its
/// settings in `$XDG_CONFIG_HOME/simplex` (`Platform.desktop.kt`); this
/// program shares the data, reads those settings and keeps its own in
/// `$XDG_CONFIG_HOME/simplex-lite`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DataPaths {
    data_dir: PathBuf,
    classic_data_dir: PathBuf,
    classic_config_dir: Option<PathBuf>,
    own_config_dir: PathBuf,
}

impl DataPaths {
    /// Works the folders out from an environment lookup (`HOME`,
    /// `XDG_DATA_HOME`, `XDG_CONFIG_HOME`) and the overrides. Changes no file.
    ///
    /// With a data folder override the classic settings are not used unless a
    /// folder for them is given too: settings of the user's real profile (a
    /// stored passphrase, a proxy) do not belong to other data. The exception
    /// is an override that names the classic data folder itself, by any path.
    pub fn resolve(env: &dyn Fn(&str) -> Option<String>, overrides: PathOverrides) -> Result<Self> {
        let home = env("HOME")
            .filter(|value| !value.is_empty())
            .map(PathBuf::from);
        let base = |variable: &str, fallback: &str| -> Result<PathBuf> {
            // An empty or relative value counts as not set (XDG base directory rules).
            match env(variable)
                .map(PathBuf::from)
                .filter(|path| path.is_absolute())
            {
                Some(path) => Ok(path),
                None => home
                    .as_ref()
                    .map(|home| home.join(fallback))
                    .ok_or_else(|| AppError::Io(format!("Neither {variable} nor HOME is set"))),
            }
        };
        let config_home = base("XDG_CONFIG_HOME", ".config")?;
        let classic_data_dir = base("XDG_DATA_HOME", ".local/share")?.join("simplex");
        let default_classic_config = config_home.join("simplex");

        let (data_dir, classic_config_dir) = match overrides.data_dir {
            None => (
                classic_data_dir.clone(),
                Some(
                    overrides
                        .classic_config_dir
                        .unwrap_or(default_classic_config),
                ),
            ),
            Some(custom) if same_folder(&custom, &classic_data_dir) => (
                classic_data_dir.clone(),
                Some(
                    overrides
                        .classic_config_dir
                        .unwrap_or(default_classic_config),
                ),
            ),
            Some(custom) => (custom, overrides.classic_config_dir),
        };
        Ok(Self {
            data_dir,
            classic_data_dir,
            classic_config_dir,
            own_config_dir: config_home.join("simplex-lite"),
        })
    }

    /// [`DataPaths::resolve`] on the real environment.
    pub fn from_process_env(overrides: PathOverrides) -> Result<Self> {
        Self::resolve(&crate::tools::process_env, overrides)
    }

    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    /// Whether the data folder is the classic app's, whatever it is called.
    pub fn uses_classic_data(&self) -> bool {
        same_folder(&self.data_dir, &self.classic_data_dir)
    }

    /// What the core takes as the database name: `<data>/simplex_v1`, to which
    /// it adds `_chat.db` and `_agent.db`.
    pub fn database_prefix(&self) -> PathBuf {
        self.data_dir.join("simplex_v1")
    }

    /// Received and sent files.
    pub fn files_dir(&self) -> PathBuf {
        self.data_dir.join("simplex_v1_files")
    }

    /// The core's folder for unfinished transfers.
    pub fn core_tmp_dir(&self) -> PathBuf {
        self.data_dir.join("tmp")
    }

    /// The parent of the wallpapers folder, as the core wants it.
    pub fn assets_dir(&self) -> PathBuf {
        self.data_dir.join("simplex_v1_assets")
    }

    pub fn remote_hosts_dir(&self) -> PathBuf {
        self.data_dir.join("remote_hosts")
    }

    /// This program's lock file.
    pub fn lock_file(&self) -> PathBuf {
        self.data_dir.join("simplex-lite.lock")
    }

    /// The file the classic app locks while it runs (`SingleInstance.kt`).
    pub fn classic_lock_file(&self) -> PathBuf {
        self.data_dir.join("simplex.started")
    }

    /// The classic app's `settings.properties`, when its settings apply.
    pub fn classic_settings_file(&self) -> Option<PathBuf> {
        self.classic_config_dir
            .as_ref()
            .map(|dir| dir.join("settings.properties"))
    }

    pub fn own_config_dir(&self) -> &Path {
        &self.own_config_dir
    }

    /// This program's own settings file.
    pub fn preferences_file(&self) -> PathBuf {
        self.own_config_dir.join("preferences.properties")
    }

    /// The words the user added for the spell checker.
    pub fn words_file(&self) -> PathBuf {
        self.own_config_dir.join("words.txt")
    }

    /// The user's own scripts for the text being written.
    pub fn scripts_dir(&self) -> PathBuf {
        self.own_config_dir.join("scripts")
    }

    /// This program's settings for the data folder in use
    /// (`<config>/data/<hash of the folder's full path>.properties`). Kept in
    /// this program's configuration folder, not in the data folder, which
    /// belongs to the classic app as well.
    pub fn data_preferences_file(&self) -> PathBuf {
        let folder = std::fs::canonicalize(&self.data_dir)
            .or_else(|_| std::path::absolute(&self.data_dir))
            .unwrap_or_else(|_| self.data_dir.clone());
        let folder: PathBuf = folder.components().collect();
        let name = format!("{:016x}.properties", fnv1a(folder.as_os_str().as_encoded_bytes()));
        self.own_config_dir.join("data").join(name)
    }
}

/// A stable 64-bit hash (FNV-1a): the same folder gets the same file in
/// every version of the program.
fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3))
}

/// Whether two paths name one folder. Besides comparing the names this
/// follows relative paths and symbolic links, so it looks at the file system.
fn same_folder(one: &Path, other: &Path) -> bool {
    if normalized(one) == normalized(other) {
        return true;
    }
    match (std::fs::canonicalize(one), std::fs::canonicalize(other)) {
        (Ok(one), Ok(other)) => one == other,
        _ => false,
    }
}

/// The path without `.` parts and trailing separators, for comparing names.
fn normalized(path: &Path) -> PathBuf {
    path.components()
        .filter(|part| !matches!(part, Component::CurDir))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
        move |name| {
            pairs
                .iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| (*value).to_owned())
        }
    }

    #[test]
    fn defaults_follow_home() {
        let paths =
            DataPaths::resolve(&env(&[("HOME", "/home/u")]), PathOverrides::default()).unwrap();
        assert_eq!(paths.data_dir(), Path::new("/home/u/.local/share/simplex"));
        assert_eq!(
            paths.classic_settings_file(),
            Some(PathBuf::from("/home/u/.config/simplex/settings.properties"))
        );
        assert_eq!(
            paths.own_config_dir(),
            Path::new("/home/u/.config/simplex-lite")
        );
        assert_eq!(
            paths.preferences_file(),
            PathBuf::from("/home/u/.config/simplex-lite/preferences.properties")
        );
        assert_eq!(
            paths.database_prefix(),
            PathBuf::from("/home/u/.local/share/simplex/simplex_v1")
        );
        assert_eq!(
            paths.files_dir(),
            PathBuf::from("/home/u/.local/share/simplex/simplex_v1_files")
        );
        assert_eq!(
            paths.core_tmp_dir(),
            PathBuf::from("/home/u/.local/share/simplex/tmp")
        );
        assert_eq!(
            paths.lock_file(),
            PathBuf::from("/home/u/.local/share/simplex/simplex-lite.lock")
        );
        assert_eq!(
            paths.classic_lock_file(),
            PathBuf::from("/home/u/.local/share/simplex/simplex.started")
        );
        assert!(paths.uses_classic_data());
    }

    #[test]
    fn every_data_folder_has_its_own_settings_file() {
        let at = |data: &str| {
            let overrides = PathOverrides { data_dir: Some(data.into()), ..PathOverrides::default() };
            DataPaths::resolve(&|name| (name == "HOME").then(|| "/home/u".to_owned()), overrides).unwrap().data_preferences_file()
        };
        assert_eq!(at("/nonexistent/a"), at("/nonexistent/a/"));
        assert_ne!(at("/nonexistent/a"), at("/nonexistent/b"));
        assert!(at("/nonexistent/a").starts_with("/home/u/.config/simplex-lite/data"));
        assert_eq!(fnv1a(b""), 0xcbf2_9ce4_8422_2325);
    }

    #[test]
    fn xdg_variables_win_over_home() {
        let vars = [
            ("HOME", "/home/u"),
            ("XDG_DATA_HOME", "/d"),
            ("XDG_CONFIG_HOME", "/c"),
        ];
        let paths = DataPaths::resolve(&env(&vars), PathOverrides::default()).unwrap();
        assert_eq!(paths.data_dir(), Path::new("/d/simplex"));
        assert_eq!(
            paths.classic_settings_file(),
            Some(PathBuf::from("/c/simplex/settings.properties"))
        );
        assert_eq!(paths.own_config_dir(), Path::new("/c/simplex-lite"));
    }

    #[test]
    fn empty_or_relative_xdg_values_count_as_unset() {
        let vars = [
            ("HOME", "/home/u"),
            ("XDG_DATA_HOME", ""),
            ("XDG_CONFIG_HOME", "relative"),
        ];
        let paths = DataPaths::resolve(&env(&vars), PathOverrides::default()).unwrap();
        assert_eq!(paths.data_dir(), Path::new("/home/u/.local/share/simplex"));
        assert_eq!(
            paths.own_config_dir(),
            Path::new("/home/u/.config/simplex-lite")
        );
    }

    #[test]
    fn xdg_variables_are_enough_without_home() {
        let vars = [("XDG_DATA_HOME", "/d"), ("XDG_CONFIG_HOME", "/c")];
        assert!(DataPaths::resolve(&env(&vars), PathOverrides::default()).is_ok());
        assert!(matches!(
            DataPaths::resolve(&env(&[]), PathOverrides::default()),
            Err(AppError::Io(_))
        ));
    }

    #[test]
    fn a_custom_data_dir_gets_no_classic_settings() {
        let overrides = PathOverrides {
            data_dir: Some("/tmp/x/data".into()),
            classic_config_dir: None,
        };
        let paths = DataPaths::resolve(&env(&[("HOME", "/home/u")]), overrides).unwrap();
        assert_eq!(paths.data_dir(), Path::new("/tmp/x/data"));
        assert_eq!(paths.classic_settings_file(), None);
        assert!(!paths.uses_classic_data());
        // Its own settings stay where they are.
        assert_eq!(
            paths.own_config_dir(),
            Path::new("/home/u/.config/simplex-lite")
        );
        assert_eq!(
            paths.lock_file(),
            PathBuf::from("/tmp/x/data/simplex-lite.lock")
        );
    }

    #[test]
    fn a_custom_data_dir_reads_classic_settings_only_when_told() {
        let overrides = PathOverrides {
            data_dir: Some("/tmp/x/data".into()),
            classic_config_dir: Some("/tmp/x/config".into()),
        };
        let paths = DataPaths::resolve(&env(&[("HOME", "/home/u")]), overrides).unwrap();
        assert_eq!(
            paths.classic_settings_file(),
            Some(PathBuf::from("/tmp/x/config/settings.properties"))
        );
    }

    #[test]
    fn naming_the_classic_folder_explicitly_is_not_a_custom_folder() {
        let overrides = PathOverrides {
            data_dir: Some("/home/u/.local/share/./simplex/".into()),
            classic_config_dir: None,
        };
        let paths = DataPaths::resolve(&env(&[("HOME", "/home/u")]), overrides).unwrap();
        assert!(paths.uses_classic_data());
        assert_eq!(
            paths.classic_settings_file(),
            Some(PathBuf::from("/home/u/.config/simplex/settings.properties"))
        );
    }

    // review: paths.rs:69
    #[test]
    fn the_classic_folder_is_known_by_any_of_its_names() {
        let root = std::env::temp_dir().join(format!("sx-platform-paths-{}", std::process::id()));
        let up: PathBuf = std::env::current_dir().unwrap().components().skip(1).map(|_| "..").collect();
        let relative = up.join(root.strip_prefix("/").unwrap());
        let classic = root.join("data/simplex");
        std::fs::create_dir_all(&classic).unwrap();
        std::os::unix::fs::symlink(&classic, root.join("link")).unwrap();
        std::fs::create_dir_all(root.join("other")).unwrap();
        let (data, config) = (root.join("data"), root.join("config"));
        let resolve = |named: PathBuf| {
            let env = |name: &str| match name {
                "XDG_DATA_HOME" => Some(data.to_str().unwrap().to_owned()),
                "XDG_CONFIG_HOME" => Some(config.to_str().unwrap().to_owned()),
                _ => None,
            };
            DataPaths::resolve(&env, PathOverrides { data_dir: Some(named), classic_config_dir: None }).unwrap()
        };
        let named = [relative.join("data/simplex"), root.join("link"), root.join("other/../data/simplex")].map(resolve);
        let other = resolve(root.join("other"));
        std::fs::remove_dir_all(&root).unwrap();
        for paths in named {
            assert_eq!(paths.classic_settings_file(), Some(config.join("simplex/settings.properties")));
            assert_eq!(paths.data_dir(), classic);
        }
        assert_eq!(other.classic_settings_file(), None);
    }
}
