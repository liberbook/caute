//! How the gateway is set up, decided once at the composition root.

use std::path::{Path, PathBuf};

use caute_ffi::RtsOptions;

use crate::network::NetworkConfig;

/// Everything the gateway needs to know before the core is started.
#[derive(Debug, Clone, PartialEq)]
pub struct GatewayConfig {
    /// The `libsimplex.so` to load.
    pub core_lib: PathBuf,
    /// The folder with the databases and files (`~/.local/share/simplex` for
    /// the classic app's data).
    pub data_dir: PathBuf,
    /// Memory settings of the Haskell runtime; fixed once the core is loaded.
    pub rts: RtsOptions,
    /// Network settings pushed to the core before it connects. `None` leaves
    /// the core's own defaults.
    pub network: Option<NetworkConfig>,
    /// Store received and sent files encrypted, as the classic app does by default.
    pub encrypt_local_files: bool,
    /// Receive files from file servers the user does not use even when no
    /// proxy hides the IP address from them. Off as in the classic app, which
    /// asks first; the ports have no way to ask yet.
    pub approve_unknown_file_relays: bool,
    /// Download small pictures, videos and voice messages as they arrive,
    /// without being asked (the classic app's "auto-accept images", on by default).
    pub auto_receive_media: bool,
    /// Keep the latest raw commands and events for the developer console.
    /// Off by default: recording copies every answer of the core.
    pub record_console: bool,
    /// `ffmpeg`, when it is installed: it gives the preview picture a video
    /// message needs. Without it a video is sent as a plain file.
    pub video_tool: Option<PathBuf>,
}

impl GatewayConfig {
    /// The installed official app's core.
    pub const DEFAULT_CORE_LIB: &'static str = "/opt/simplex/lib/app/resources/libsimplex.so";

    /// A configuration with the classic app's defaults for the given data folder.
    pub fn new(data_dir: impl Into<PathBuf>) -> Self {
        Self {
            core_lib: PathBuf::from(Self::DEFAULT_CORE_LIB),
            data_dir: data_dir.into(),
            rts: RtsOptions::CLASSIC,
            network: None,
            encrypt_local_files: true,
            approve_unknown_file_relays: false,
            auto_receive_media: true,
            record_console: false,
            video_tool: None,
        }
    }
}

/// The folders of one data directory, named as the classic app names them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Folders {
    /// `<data>/simplex_v1`: the prefix of `_chat.db` and `_agent.db`.
    pub database_prefix: PathBuf,
    pub files: PathBuf,
    pub temp: PathBuf,
    pub assets: PathBuf,
    pub remote_hosts: PathBuf,
}

impl Folders {
    pub fn of(data_dir: &Path) -> Self {
        Self {
            database_prefix: data_dir.join("simplex_v1"),
            files: data_dir.join("simplex_v1_files"),
            temp: data_dir.join("tmp"),
            assets: data_dir.join("simplex_v1_assets"),
            remote_hosts: data_dir.join("remote_hosts"),
        }
    }

    /// The folders the core expects to exist.
    pub fn all(&self) -> [&Path; 4] {
        [&self.files, &self.temp, &self.assets, &self.remote_hosts]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_follow_the_classic_layout() {
        let folders = Folders::of(Path::new("/data"));
        assert_eq!(folders.database_prefix, Path::new("/data/simplex_v1"));
        assert_eq!(folders.files, Path::new("/data/simplex_v1_files"));
        assert_eq!(folders.temp, Path::new("/data/tmp"));
        assert_eq!(folders.assets, Path::new("/data/simplex_v1_assets"));
        assert_eq!(folders.remote_hosts, Path::new("/data/remote_hosts"));
    }

    #[test]
    fn defaults_are_the_classic_apps() {
        let config = GatewayConfig::new("/data");
        assert!(config.encrypt_local_files && !config.approve_unknown_file_relays && config.network.is_none());
        assert_eq!(config.core_lib, Path::new(GatewayConfig::DEFAULT_CORE_LIB));
    }
}
