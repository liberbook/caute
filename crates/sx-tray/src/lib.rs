//! A system tray icon for a window program on Linux.
//!
//! Two worlds exist and both are served behind one [`Tray`] handle:
//!
//! * [`sni`] - the StatusNotifierItem protocol over the session D-Bus
//!   (KDE, GNOME with the AppIndicator extension, waybar, most panels), with
//!   its menu over `com.canonical.dbusmenu`. The D-Bus subset it needs is
//!   written here ([`dbus`]): a unix socket, SASL EXTERNAL and the
//!   marshalling of a handful of types, instead of a D-Bus library.
//! * [`xembed`] - the older X11 tray (`_NET_SYSTEM_TRAY_S0`), still the one
//!   of window managers like awesome, i3bar, fluxbox or stalonetray. Its menu
//!   is a small popup window drawn here.
//!
//! StatusNotifierItem is preferred: while a StatusNotifierWatcher takes the
//! item, the XEmbed icon is not docked, so the icon never shows twice.
//! When neither exists nothing is shown and nothing fails; [`Tray::available`]
//! says whether some tray shows the icon now, so the program never hides a
//! window the user could not get back.
//!
//! Each backend runs on one thread of its own that sleeps in a blocking read
//! (no polling); changes made through [`Tray`] reach it as a message on its
//! connection. Nothing here blocks the caller for long or panics on a
//! broken connection: a lost bus or display is retried with a growing pause.
//!
//! This crate knows nothing about chat: the program gives the words of the
//! tool tip, the number of unread items and the icon's pixels.

mod model;
mod popup;
mod sni;
mod xembed;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

pub use model::{menu, ItemKind, MenuItem};

/// Draws the icon: `side` pixels square, as `look` says. Pixels are
/// `0xAARRGGBB`, not premultiplied, row by row.
pub type IconPainter = Arc<dyn Fn(u32, IconLook) -> Vec<u32> + Send + Sync>;

/// What the icon should show, and on what.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct IconLook {
    /// The "unread" mark.
    pub unread: bool,
    /// The icon sits on a dark panel. The XEmbed tray measures the panel
    /// behind the icon; a StatusNotifierItem host does not say, so there
    /// it follows the program's own colours ([`Tray::set_dark`]).
    pub dark_backdrop: bool,
}

/// What the program tells the tray about itself; fixed for its lifetime.
#[derive(Clone)]
pub struct TrayConfig {
    /// A short name without spaces, used in bus names (`simplex-lite`).
    pub id: String,
    /// The program's name, shown by the tray.
    pub title: String,
    /// A freedesktop icon name a tray may prefer to the pixels (the name of
    /// the installed `.svg`/`.png`), used when the theme has it.
    pub icon_name: String,
    pub icon: IconPainter,
}

impl std::fmt::Debug for TrayConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TrayConfig").field("id", &self.id).field("title", &self.title).finish_non_exhaustive()
    }
}

/// What the icon and its menu show.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TrayState {
    pub unread: u32,
    pub tooltip: String,
    /// Whether the program's window is on screen: the menu offers to hide or to show it.
    pub window_visible: bool,
    /// Whether closing the window keeps the program in the tray (a check item in the menu).
    pub close_to_tray: bool,
    /// The program shows dark colours: a menu drawn here follows.
    pub dark: bool,
}

/// What the user did with the icon.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayEvent {
    /// A click on the icon: show the window when it is hidden, hide it otherwise.
    Activate,
    ShowWindow,
    HideWindow,
    /// The "close to tray" check item was clicked.
    ToggleCloseToTray,
    Quit,
    /// Whether a tray shows the icon changed.
    Available(bool),
}

/// Which tray world a backend serves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Host {
    Sni,
    XEmbed,
}

/// What changed, for a backend to tell its tray.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Change {
    Icon,
    Tooltip,
    Menu,
    /// Another backend got or lost its host.
    Hosts,
}

/// A backend running on its own thread.
pub(crate) trait Backend: Send + Sync {
    /// Something of [`Shared`] changed; must return at once.
    fn changed(&self, change: Change);
    /// Leave the tray and end the thread soon; must return at once.
    fn stop(&self);
}

/// What the backends and the handle share.
pub(crate) struct Shared {
    pub config: TrayConfig,
    state: Mutex<TrayState>,
    sink: Box<dyn Fn(TrayEvent) + Send + Sync>,
    sni: AtomicBool,
    xembed: AtomicBool,
    backends: Mutex<Vec<Arc<dyn Backend>>>,
}

impl Shared {
    pub(crate) fn new(config: TrayConfig, sink: impl Fn(TrayEvent) + Send + Sync + 'static) -> Self {
        Self {
            config,
            state: Mutex::new(TrayState::default()),
            sink: Box::new(sink),
            sni: AtomicBool::new(false),
            xembed: AtomicBool::new(false),
            backends: Mutex::new(Vec::new()),
        }
    }

    pub(crate) fn state(&self) -> TrayState {
        self.state.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }

    pub(crate) fn emit(&self, event: TrayEvent) {
        (self.sink)(event);
    }

    /// Whether a StatusNotifierWatcher took the item: the XEmbed icon then stays away.
    pub(crate) fn sni_shown(&self) -> bool {
        self.sni.load(Ordering::SeqCst)
    }

    pub(crate) fn available(&self) -> bool {
        self.sni.load(Ordering::SeqCst) || self.xembed.load(Ordering::SeqCst)
    }

    /// A backend got (`true`) or lost its tray.
    pub(crate) fn set_host(&self, host: Host, shown: bool) {
        let before = self.available();
        let flag = match host {
            Host::Sni => &self.sni,
            Host::XEmbed => &self.xembed,
        };
        if flag.swap(shown, Ordering::SeqCst) == shown {
            return;
        }
        for backend in self.backends() {
            backend.changed(Change::Hosts);
        }
        let after = self.available();
        if before != after {
            self.emit(TrayEvent::Available(after));
        }
    }

    fn backends(&self) -> Vec<Arc<dyn Backend>> {
        self.backends.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }

    fn update(&self, change: impl FnOnce(&mut TrayState) -> Vec<Change>) {
        let changes = {
            let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
            change(&mut state)
        };
        if changes.is_empty() {
            return;
        }
        for backend in self.backends() {
            for change in &changes {
                backend.changed(*change);
            }
        }
    }
}

/// Which trays to try.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Backends {
    pub sni: bool,
    pub xembed: bool,
}

impl Default for Backends {
    fn default() -> Self {
        Self { sni: true, xembed: true }
    }
}

/// The tray icon of the program; leaves the tray when dropped.
pub struct Tray {
    shared: Arc<Shared>,
}

impl std::fmt::Debug for Tray {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Tray").field("state", &self.shared.state()).field("available", &self.available()).finish()
    }
}

impl Tray {
    /// Starts the backends. `sink` is called on a backend's thread for each
    /// [`TrayEvent`]; it must return quickly (hand the event to the program's
    /// own loop). Never fails: without a bus or a display nothing is shown.
    pub fn start(config: TrayConfig, state: TrayState, sink: impl Fn(TrayEvent) + Send + Sync + 'static) -> Self {
        Self::start_with(config, state, Backends::default(), sink)
    }

    pub fn start_with(
        config: TrayConfig,
        state: TrayState,
        which: Backends,
        sink: impl Fn(TrayEvent) + Send + Sync + 'static,
    ) -> Self {
        let shared = Arc::new(Shared::new(config, sink));
        *shared.state.lock().unwrap_or_else(|p| p.into_inner()) = state;
        let mut backends: Vec<Arc<dyn Backend>> = Vec::new();
        if which.sni {
            if let Some(backend) = sni::start(Arc::clone(&shared)) {
                backends.push(backend);
            }
        }
        if which.xembed {
            if let Some(backend) = xembed::start(Arc::clone(&shared)) {
                backends.push(backend);
            }
        }
        *shared.backends.lock().unwrap_or_else(|p| p.into_inner()) = backends;
        Self { shared }
    }

    /// Whether some tray shows the icon now.
    pub fn available(&self) -> bool {
        self.shared.available()
    }

    pub fn state(&self) -> TrayState {
        self.shared.state()
    }

    pub fn set_unread(&self, unread: u32) {
        self.shared.update(|state| {
            if state.unread == unread {
                return Vec::new();
            }
            let mark_changed = (state.unread > 0) != (unread > 0);
            state.unread = unread;
            let mut changes = vec![Change::Menu];
            if mark_changed {
                changes.push(Change::Icon);
            }
            changes
        });
    }

    pub fn set_tooltip(&self, tooltip: &str) {
        self.shared.update(|state| {
            if state.tooltip == tooltip {
                return Vec::new();
            }
            state.tooltip = tooltip.to_owned();
            vec![Change::Tooltip]
        });
    }

    pub fn set_window_visible(&self, visible: bool) {
        self.shared.update(|state| {
            if state.window_visible == visible {
                return Vec::new();
            }
            state.window_visible = visible;
            vec![Change::Menu]
        });
    }

    /// The program's colours turned dark or light; a menu drawn by the
    /// tray (the XEmbed one) follows.
    pub fn set_dark(&self, dark: bool) {
        self.shared.update(|state| {
            if state.dark == dark {
                return Vec::new();
            }
            state.dark = dark;
            // The StatusNotifierItem's icon follows the program's colours.
            vec![Change::Menu, Change::Icon]
        });
    }

    pub fn set_close_to_tray(&self, on: bool) {
        self.shared.update(|state| {
            if state.close_to_tray == on {
                return Vec::new();
            }
            state.close_to_tray = on;
            vec![Change::Menu]
        });
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        for backend in self.shared.backends() {
            backend.stop();
        }
        self.shared.backends.lock().unwrap_or_else(|p| p.into_inner()).clear();
    }
}

/// Pause before the next attempt to reach a bus or display that went away:
/// 1 s, doubling up to a minute.
pub(crate) fn backoff(attempt: u32) -> std::time::Duration {
    std::time::Duration::from_secs(1u64 << attempt.min(6)).min(std::time::Duration::from_secs(60))
}

/// Converts `0xAARRGGBB` (straight alpha) pixels to big-endian bytes, the
/// form of StatusNotifierItem's `IconPixmap`.
pub(crate) fn argb_be_bytes(pixels: &[u32]) -> Vec<u8> {
    pixels.iter().flat_map(|pixel| pixel.to_be_bytes()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> TrayConfig {
        TrayConfig {
            id: "test".into(),
            title: "Test".into(),
            icon_name: "test".into(),
            icon: Arc::new(|side, _look| vec![0xFF00_00FF; (side * side) as usize]),
        }
    }

    #[derive(Default)]
    struct Recorder(Mutex<Vec<Change>>);

    impl Backend for Recorder {
        fn changed(&self, change: Change) {
            self.0.lock().unwrap().push(change);
        }
        fn stop(&self) {}
    }

    #[test]
    fn changes_reach_the_backends_only_when_something_changed() {
        let tray = Tray::start_with(config(), TrayState::default(), Backends { sni: false, xembed: false }, |_| {});
        let recorder = Arc::new(Recorder::default());
        tray.shared.backends.lock().unwrap().push(recorder.clone());
        tray.set_unread(3);
        tray.set_unread(3);
        tray.set_unread(4);
        tray.set_tooltip("hi");
        tray.set_window_visible(true);
        tray.set_unread(0);
        assert_eq!(
            *recorder.0.lock().unwrap(),
            [Change::Menu, Change::Icon, Change::Menu, Change::Tooltip, Change::Menu, Change::Menu, Change::Icon]
        );
        assert!(!tray.available());
    }

    #[test]
    fn availability_is_reported_once_per_change() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&seen);
        let shared = Shared::new(config(), move |event| sink.lock().unwrap().push(event));
        shared.set_host(Host::XEmbed, true);
        shared.set_host(Host::Sni, true);
        shared.set_host(Host::XEmbed, false);
        shared.set_host(Host::Sni, false);
        shared.set_host(Host::Sni, false);
        assert_eq!(*seen.lock().unwrap(), [TrayEvent::Available(true), TrayEvent::Available(false)]);
    }

    #[test]
    fn backoff_grows_to_a_minute() {
        assert_eq!(backoff(0).as_secs(), 1);
        assert_eq!(backoff(3).as_secs(), 8);
        assert_eq!(backoff(40).as_secs(), 60);
        assert_eq!(argb_be_bytes(&[0x11223344]), [0x11, 0x22, 0x33, 0x44]);
    }
}
