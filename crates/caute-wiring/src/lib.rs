//! The composition root shared by the terminal and the window front ends.
//!
//! This is the one place that names concrete adapters: the chat-core gateway
//! and the Linux platform adapters. A front end passes what the user asked
//! for and the clipboard it prefers, and gets the application's [`Ports`].

mod guard;
mod hooks;
mod output;
mod settings;

use std::path::PathBuf;
use std::sync::Arc;

use caute_application::ports::{settings_keys, Clipboard, DictionarySource, InstanceGuard, NoCalls, Notifier, Preferences, SystemLanguages};
use caute_application::Ports;
use caute_gateway::{CoreGateway, GatewayConfig};

pub use guard::SharedDataGuard;
pub use hooks::{Hook, Hooks};
/// For the window front end's instance socket: who is on the other end.
pub use caute_ffi::{own_uid, peer_uid};
pub use output::{capture_core_output, CoreOutput};
/// For the clock of the front ends (`TimeZone::new`).
pub use caute_platform::utc_offsets;
use caute_platform::{
    ClassicProbes, ClassicSettings, CommandClipboard, DataLock, DataPaths, DesktopNotifier, FilePreferences, LocalFolders,
    Osc52Clipboard, PathOverrides, ProcessCalls, RoutedPreferences, ScriptDir, ScriptProcesses, SystemOpener, WordFile,
};
use caute_spell::{HunspellFolders, SessionLanguages};

/// What the user asked for on the command line.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Options {
    /// Folder with the chat databases; the classic app's folder when absent.
    pub data_dir: Option<PathBuf>,
    /// The core library; `$SIMPLEX_LIB`, then the installed app's, when absent.
    pub core_lib: Option<PathBuf>,
}

/// The clipboard for a terminal front end: the desktop's clipboard tool when
/// one is installed, else the terminal's own clipboard (OSC 52), written to
/// the terminal that `output` kept.
pub fn terminal_clipboard(output: &CoreOutput) -> Arc<dyn Clipboard> {
    match CommandClipboard::detect() {
        Some(tool) => Arc::new(tool),
        None => Arc::new(Osc52Clipboard::new(output.terminal_out())),
    }
}

/// No clipboard at all: copying says so instead of writing anywhere.
struct NoClipboard;

impl Clipboard for NoClipboard {
    fn copy(&self, _text: &str) -> caute_application::Result<()> {
        Err(caute_application::AppError::Unsupported("Copying (no clipboard tool such as wl-copy or xclip is installed)".to_owned()))
    }

    fn paste(&self) -> Option<String> {
        None
    }
}

/// What running a user's script needs of the system beyond the standard library.
const PROCESS_CALLS: ProcessCalls =
    ProcessCalls { own_uid: caute_ffi::own_uid, kill_group: caute_ffi::kill_group, wait_exited: caute_ffi::wait_exited };

/// Nothing is looked up or loaded before a text is checked.
fn system_dictionaries() -> Arc<dyn DictionarySource> {
    Arc::new(HunspellFolders::of_system(&caute_platform::process_env))
}

fn session_languages() -> Arc<dyn SystemLanguages> {
    Arc::new(SessionLanguages::new(caute_platform::process_env))
}

/// Ports made elsewhere (sample data), with the system's dictionaries and
/// languages for the spell checker. Where words are kept stays as it is.
pub fn with_system_spelling(ports: Ports) -> Ports {
    Ports { dictionaries: system_dictionaries(), system_languages: session_languages(), ..ports }
}

/// Builds every port on the real chat core and this system.
///
/// Without a `clipboard` the desktop's clipboard tool is used or, when there
/// is none, the terminal's clipboard on standard output; a front end that
/// called [`capture_core_output`] passes [`terminal_clipboard`] (or its own).
///
/// Nothing is opened yet: the database is touched only when the application
/// runs its unlock use case, after the instance guard was taken.
pub fn build(options: &Options, clipboard: Option<Arc<dyn Clipboard>>) -> Result<Ports, String> {
    build_with(options, clipboard, Hooks::default())
}

/// [`build`], telling the front end about notification clicks and the
/// classic app's requests to show the window through `hooks`.
pub fn build_with(options: &Options, clipboard: Option<Arc<dyn Clipboard>>, hooks: Hooks) -> Result<Ports, String> {
    let overrides = PathOverrides { data_dir: options.data_dir.clone(), ..PathOverrides::default() };
    let paths = DataPaths::from_process_env(overrides).map_err(|e| e.to_string())?;
    let classic = ClassicSettings::load_optional(paths.classic_settings_file().as_deref()).map_err(|e| e.to_string())?;

    let mut config = GatewayConfig::new(paths.data_dir());
    if let Some(core_lib) = options.core_lib.clone().or_else(|| std::env::var_os("SIMPLEX_LIB").map(PathBuf::from)) {
        config.core_lib = core_lib;
    }
    if !config.core_lib.exists() {
        return Err(format!(
            "The chat core was not found at {}.\nInstall the SimpleX desktop app, or point --core-lib (or $SIMPLEX_LIB) at libsimplex.so.",
            config.core_lib.display()
        ));
    }
    // This program's own preferences, read before the gateway is set up:
    // what the user changed here wins over the classic app's settings (see
    // the `settings` module for the order).
    // Settings of the data (network, privacy, console) are kept per data
    // folder; only how the program looks is shared by all of them.
    let own_preferences: Arc<dyn Preferences> = Arc::new(RoutedPreferences::new(
        Box::new(FilePreferences::open(paths.preferences_file()).map_err(|e| e.to_string())?),
        Box::new(FilePreferences::open(paths.data_preferences_file()).map_err(|e| e.to_string())?),
    ));
    // Device settings the application reads while it runs (the notification
    // preview) fall back to the classic app's value, key by key.
    let preferences: Arc<dyn Preferences> = Arc::new(settings::LayeredPreferences::new(
        own_preferences,
        vec![
            (settings_keys::NOTIFICATION_PREVIEW, classic.get(settings::CLASSIC_NOTIFICATION_PREVIEW)),
            // The classic app's "chat stopped" speaks of its own data only.
            (settings_keys::CLASSIC_CHAT_STOPPED, paths.uses_classic_data().then(|| classic.chat_stopped().to_string())),
        ],
    ));
    config.network = Some(settings::network_at_start(&*preferences, &classic.lookup()));
    config.encrypt_local_files = settings::flag_at_start(
        &*preferences,
        settings_keys::ENCRYPT_LOCAL_FILES,
        Some(classic.encrypts_local_files().to_string()),
        true,
    );
    config.auto_receive_media =
        settings::flag_at_start(&*preferences, settings_keys::AUTO_RECEIVE_MEDIA, classic.get("PrivacyAcceptImages"), true);
    config.record_console = settings::flag_at_start(&*preferences, settings_keys::RECORD_CONSOLE, None, false);
    // Optional: with ffmpeg installed a video is sent with a preview
    // picture, without it as a plain file.
    config.video_tool = caute_platform::find_tool("ffmpeg", &caute_platform::process_env("PATH").unwrap_or_default());
    let gateway = CoreGateway::new(config);
    let core = gateway.ports();

    // Over D-Bus; `notify-send` (content-free) only without a session bus.
    let notifier: Arc<dyn Notifier> = Arc::new(DesktopNotifier::start(hooks.notification_clicked.clone()));
    let mut own_guard = DataLock::new(paths.lock_file());
    if paths.uses_classic_data() {
        own_guard = own_guard.with_classic_check(ClassicProbes::for_paths(&paths));
    }
    // Every data folder is guarded the classic app's way as well: a classic
    // app pointed at it later then sees it in use (see `guard`).
    let guard: Arc<dyn InstanceGuard> =
        Arc::new(match hooks.show_requested.clone() {
            Some(show) => SharedDataGuard::new(Arc::new(own_guard), paths.data_dir(), Arc::clone(&notifier)).with_show_hook(show),
            None => SharedDataGuard::new(Arc::new(own_guard), paths.data_dir(), Arc::clone(&notifier)),
        });
    // Without a clipboard tool the terminal's own clipboard is used only when
    // standard output is still the terminal: once the core's output is
    // captured it is the core log, and copied text must never land there.
    let clipboard = clipboard.unwrap_or_else(|| match CommandClipboard::detect() {
        Some(tool) => Arc::new(tool),
        None if output::is_captured() => Arc::new(NoClipboard),
        None => Arc::new(Osc52Clipboard::new(std::io::stdout())),
    });
    // Files are opened only from the chat's own folders (defence in depth:
    // links and names come from other people).
    let data_dir = std::path::absolute(paths.data_dir()).unwrap_or_else(|_| paths.data_dir().to_path_buf());
    let folders = caute_gateway::Folders::of(&data_dir);
    let opener = SystemOpener::detect().with_allowed_folders(vec![folders.files, folders.temp]);
    Ok(Ports {
        session: core.session,
        events: core.events,
        profiles: core.profiles,
        chats: core.chats,
        messaging: core.messaging,
        transfers: core.transfers,
        local_files: core.local_files,
        markdown: core.markdown,
        connections: core.connections,
        contacts: core.contacts,
        groups: core.groups,
        preferences: Arc::clone(&preferences),
        passphrases: Arc::new(classic),
        guard,
        notifier,
        opener: Arc::new(opener),
        clipboard,
        calls: Arc::new(NoCalls),
        chat_preferences: core.chat_preferences,
        lifetimes: core.lifetimes,
        members: core.members,
        reactions: core.reactions,
        group_links: core.group_links,
        tag_editor: core.tag_editor,
        prepared: core.prepared,
        // Network changes are applied by the gateway and saved here.
        network: Arc::new(settings::SavedNetwork { gateway, preferences }),
        servers: core.servers,
        database: core.database,
        control: core.control,
        privacy: core.privacy,
        own_profile: core.own_profile,
        console: core.console,
        reports: core.reports,
        opening: core.opening,
        profile_control: core.profile_control,
        reset: core.reset,
        folders: Arc::new(LocalFolders),
        dictionaries: system_dictionaries(),
        system_languages: session_languages(),
        personal_words: Arc::new(WordFile::new(paths.words_file())),
        script_folder: Arc::new(ScriptDir::new(paths.scripts_dir(), PROCESS_CALLS)),
        script_runner: Arc::new(ScriptProcesses::new(paths.scripts_dir(), PROCESS_CALLS)),
    })
}
