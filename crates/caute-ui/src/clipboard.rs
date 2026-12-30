//! The system clipboard behind a small trait, so that the way it is
//! reached can be replaced (and tests need none).
//!
//! winit has no clipboard. [`system_clipboard`] uses the `arboard` crate
//! (built without its optional features: text only, speaks X11 directly
//! and reaches Wayland sessions through XWayland), and if that cannot
//! connect, the command line tools `wl-copy`/`wl-paste`, `xclip` or `xsel`
//! where installed. Without any of them copying still works inside the
//! program.
//!
//! Pictures are not handled. They would need arboard's `image-data`
//! feature (and `wayland-data-control` for native Wayland), plus a method
//! here returning the pixels.

use std::io::Write;
use std::process::{Command, Stdio};

pub trait Clipboard {
    /// The text on the clipboard, if there is any.
    fn get_text(&mut self) -> Option<String>;

    /// Put text on the clipboard. Returns whether that worked.
    fn set_text(&mut self, text: &str) -> bool;
}

/// A clipboard that lives inside the program only: for tests, and the
/// last resort when the system's cannot be reached.
#[derive(Debug, Default, Clone)]
pub struct MemoryClipboard(Option<String>);

impl Clipboard for MemoryClipboard {
    fn get_text(&mut self) -> Option<String> {
        self.0.clone()
    }

    fn set_text(&mut self, text: &str) -> bool {
        self.0 = Some(text.to_owned());
        true
    }
}

/// The system clipboard through `arboard`.
///
/// On X11 the text stays available only while this object lives (the
/// program serves it to whoever pastes), unless a clipboard manager
/// takes it over: keep one for the life of the program.
pub struct ArboardClipboard(arboard::Clipboard);

impl std::fmt::Debug for ArboardClipboard {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ArboardClipboard")
    }
}

impl ArboardClipboard {
    pub fn new() -> Option<Self> {
        arboard::Clipboard::new().ok().map(Self)
    }
}

impl Clipboard for ArboardClipboard {
    fn get_text(&mut self) -> Option<String> {
        self.0.get_text().ok()
    }

    fn set_text(&mut self, text: &str) -> bool {
        self.0.set_text(text).is_ok()
    }
}

/// The system clipboard through an installed command line tool.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandClipboard {
    WlClipboard,
    Xclip,
    Xsel,
}

impl CommandClipboard {
    /// The tool that fits the session and is installed, if any.
    pub fn detect() -> Option<Self> {
        let installed = |tool: &str| {
            std::env::var_os("PATH")
                .is_some_and(|paths| std::env::split_paths(&paths).any(|dir| dir.join(tool).is_file()))
        };
        let wayland = std::env::var_os("WAYLAND_DISPLAY").is_some();
        let x11 = std::env::var_os("DISPLAY").is_some();
        if wayland && installed("wl-copy") && installed("wl-paste") {
            Some(Self::WlClipboard)
        } else if x11 && installed("xclip") {
            Some(Self::Xclip)
        } else if x11 && installed("xsel") {
            Some(Self::Xsel)
        } else {
            None
        }
    }

    fn paste_command(self) -> Command {
        let (tool, args): (&str, &[&str]) = match self {
            Self::WlClipboard => ("wl-paste", &["--no-newline", "--type", "text/plain;charset=utf-8"]),
            Self::Xclip => ("xclip", &["-selection", "clipboard", "-out"]),
            Self::Xsel => ("xsel", &["--clipboard", "--output"]),
        };
        let mut command = Command::new(tool);
        command.args(args);
        command
    }

    fn copy_command(self) -> Command {
        let (tool, args): (&str, &[&str]) = match self {
            Self::WlClipboard => ("wl-copy", &["--type", "text/plain;charset=utf-8"]),
            Self::Xclip => ("xclip", &["-selection", "clipboard", "-in"]),
            Self::Xsel => ("xsel", &["--clipboard", "--input"]),
        };
        let mut command = Command::new(tool);
        command.args(args);
        command
    }
}

impl Clipboard for CommandClipboard {
    fn get_text(&mut self) -> Option<String> {
        let output = self.paste_command().stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
        output.status.success().then(|| String::from_utf8_lossy(&output.stdout).into_owned())
    }

    fn set_text(&mut self, text: &str) -> bool {
        // The tools stay behind to serve the selection, so their output
        // must not be waited for: only the exit of the process started here.
        let child = self
            .copy_command()
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        let Ok(mut child) = child else {
            return false;
        };
        let written = child.stdin.take().is_some_and(|mut stdin| stdin.write_all(text.as_bytes()).is_ok());
        written && child.wait().is_ok_and(|status| status.success())
    }
}

/// Keeps a copied text that the system's clipboard did not take, so that it
/// can still be pasted in this program. A text the system took is asked back
/// from it only: when it has none, something else was copied since.
struct WithFallback {
    system: Box<dyn Clipboard>,
    memory: MemoryClipboard,
}

impl Clipboard for WithFallback {
    fn get_text(&mut self) -> Option<String> {
        self.system.get_text().or_else(|| self.memory.get_text())
    }

    fn set_text(&mut self, text: &str) -> bool {
        let taken = self.system.set_text(text);
        self.memory = MemoryClipboard((!taken).then(|| text.to_owned()));
        true
    }
}

/// The best clipboard available in this session (see the module text).
pub fn system_clipboard() -> Box<dyn Clipboard> {
    let system: Option<Box<dyn Clipboard>> = match ArboardClipboard::new() {
        Some(clipboard) => Some(Box::new(clipboard)),
        None => CommandClipboard::detect().map(|tool| Box::new(tool) as Box<dyn Clipboard>),
    };
    match system {
        Some(system) => Box::new(WithFallback { system, memory: MemoryClipboard::default() }),
        None => Box::new(MemoryClipboard::default()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_clipboard_round_trip() {
        let mut clipboard = MemoryClipboard::default();
        assert_eq!(clipboard.get_text(), None);
        assert!(clipboard.set_text("héllo 👍"));
        assert_eq!(clipboard.get_text().as_deref(), Some("héllo 👍"));
    }

    /// Touches the user's real clipboard, so it only runs when asked for
    /// (`cargo test -p caute-ui -- --ignored real_clipboard`). Needs an X11
    /// session with `xclip`, which reads the text back as another
    /// program would. Whatever text was there before is put back.
    #[test]
    #[ignore = "writes to the real clipboard"]
    fn real_clipboard_round_trip_on_x11() {
        let Some(mut clipboard) = ArboardClipboard::new() else {
            panic!("no connection to the X server");
        };
        let before = clipboard.get_text();
        let text = "caute-ui clipboard test: héllo 👍🏽 привет";
        assert!(clipboard.set_text(text));
        assert_eq!(clipboard.get_text().as_deref(), Some(text), "read back by ourselves");
        // While this program lives it serves the text to others.
        assert_eq!(CommandClipboard::Xclip.get_text().as_deref(), Some(text), "read by another program");
        if let Some(before) = before {
            clipboard.set_text(&before);
            assert_eq!(CommandClipboard::Xclip.get_text().as_deref(), Some(before.as_str()));
        }
    }

    #[test]
    fn fallback_keeps_text_when_the_system_refuses() {
        struct Broken;
        impl Clipboard for Broken {
            fn get_text(&mut self) -> Option<String> {
                None
            }
            fn set_text(&mut self, _: &str) -> bool {
                false
            }
        }
        let mut clipboard = WithFallback { system: Box::new(Broken), memory: MemoryClipboard::default() };
        assert!(clipboard.set_text("kept"));
        assert_eq!(clipboard.get_text().as_deref(), Some("kept"));
    }

    /// review: after copying a picture elsewhere, paste gave text copied here long ago.
    #[test]
    fn what_was_copied_here_is_not_pasted_once_the_clipboard_holds_something_else() {
        use std::cell::RefCell;
        use std::rc::Rc;
        /// The system's clipboard, which other programs write to as well.
        struct Shared(Rc<RefCell<Option<String>>>);
        impl Clipboard for Shared {
            fn get_text(&mut self) -> Option<String> {
                self.0.borrow().clone()
            }
            fn set_text(&mut self, text: &str) -> bool {
                *self.0.borrow_mut() = Some(text.to_owned());
                true
            }
        }
        let system = Rc::new(RefCell::new(None));
        let mut clipboard = WithFallback { system: Box::new(Shared(system.clone())), memory: MemoryClipboard::default() };
        clipboard.set_text("copied here");
        assert_eq!(clipboard.get_text().as_deref(), Some("copied here"));
        *system.borrow_mut() = None; // Another program copied a picture.
        assert_eq!(clipboard.get_text(), None);
    }
}
