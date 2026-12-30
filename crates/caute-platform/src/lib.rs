//! Linux implementations of the application's platform ports.
//!
//! Each type has one job and is built by a binary's `main.rs`:
//!
//! - [`DataPaths`]: where the data and the two configuration folders are.
//! - [`ClassicSettings`]: read-only view of the classic app's `settings.properties`.
//! - [`FilePreferences`]: this program's own settings (`Preferences`).
//! - [`WordFile`]: the words the user added for the spell checker (`PersonalWords`).
//! - [`ScriptDir`] and [`ScriptProcesses`]: the user's own scripts (`ScriptFolder`, `ScriptRunner`).
//! - [`DataLock`]: one program per data folder (`InstanceGuard`).
//! - [`LocalFolders`]: the user's folders, for the file browser (`Folders`).
//! - [`DesktopNotifier`], [`SystemOpener`], [`CommandClipboard`], [`Osc52Clipboard`].
//!
//! Only the standard library and `caute-dbus` are used; external tools are started as processes.
//! The few system calls the standard library lacks are handed in ([`ProcessCalls`]).

mod base64;
mod classic_probe;
mod classic_settings;
mod clipboard;
mod core_log;
mod folders;
mod lock;
mod notifier;
mod opener;
mod paths;
mod preferences;
mod properties;
mod scripts;
mod time_zone;
mod tools;
mod words;

pub use classic_probe::{ClassicAppProbe, ClassicProbes, LockTableProbe, ProcessScan};
pub use classic_settings::{ClassicSettings, StoredPassphrase};
pub use clipboard::{ClipboardTool, CommandClipboard, Osc52Clipboard};
pub use core_log::{core_log_file, trim_core_log, CORE_LOG_LIMIT};
pub use folders::LocalFolders;
pub use lock::DataLock;
pub use notifier::{ActivateHook, DesktopNotifier};
pub use opener::SystemOpener;
pub use paths::{DataPaths, PathOverrides};
pub use preferences::{FilePreferences, RoutedPreferences, GLOBAL_KEY_PREFIXES};
pub use scripts::{ProcessCalls, ScriptDir, ScriptProcesses};
pub use time_zone::utc_offsets;
pub use tools::{find_tool, process_env};
pub use words::WordFile;
