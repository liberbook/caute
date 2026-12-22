//! Taking over the terminal and giving it back, whatever happens.

use std::io::{self, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use crossterm::event::{
    DisableBracketedPaste, DisableFocusChange, DisableMouseCapture, EnableBracketedPaste, EnableFocusChange,
    EnableMouseCapture,
};
use crossterm::terminal::{disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen};
use crossterm::{cursor, execute};
use ratatui::backend::CrosstermBackend;
use ratatui::Terminal;

/// What the interface is drawn on: the terminal, which is not necessarily
/// the process's standard output (the chat core's own printing is sent
/// elsewhere, see `sx_wiring::capture_core_output`).
pub type Screen = Box<dyn Write + Send>;

/// Whether the terminal is ours now, so it is restored once and only once.
static TAKEN: AtomicBool = AtomicBool::new(false);

/// A second handle on the terminal, for giving it back from wherever that
/// has to happen (the panic hook, for one).
static RESTORER: Mutex<Option<Screen>> = Mutex::new(None);

/// Gives the terminal back: cooked mode, the normal screen, no mouse
/// reporting, a visible cursor. Safe to call any number of times, from the
/// panic hook too.
pub fn restore() {
    if TAKEN.swap(false, Ordering::SeqCst) {
        // `try_lock`: a panic while this very lock is held must not hang.
        if let Ok(mut slot) = RESTORER.try_lock() {
            if let Some(screen) = slot.as_mut() {
                let _ = execute!(
                    screen,
                    DisableBracketedPaste,
                    DisableFocusChange,
                    DisableMouseCapture,
                    LeaveAlternateScreen,
                    cursor::Show
                );
                let _ = screen.flush();
            }
            *slot = None;
        }
        let _ = disable_raw_mode();
    }
}

/// The terminal while the program draws on it. Dropping it restores the terminal.
pub struct TerminalGuard {
    pub terminal: Terminal<CrosstermBackend<Screen>>,
}

impl std::fmt::Debug for TerminalGuard {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TerminalGuard").finish_non_exhaustive()
    }
}

impl TerminalGuard {
    /// Switches to raw mode and the alternate screen, and makes sure a panic
    /// anywhere restores the terminal before its message is printed.
    ///
    /// Without `mouse` the terminal keeps the mouse for itself (selecting and
    /// copying text the usual way); everything can be done from the keyboard.
    ///
    /// `screen` is called twice: for the handle the interface draws on and
    /// for the one that restores the terminal.
    pub fn enter(mouse: bool, screen: &dyn Fn() -> Screen) -> io::Result<Self> {
        let earlier = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            restore();
            earlier(info);
        }));
        enable_raw_mode()?;
        *RESTORER.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(screen());
        TAKEN.store(true, Ordering::SeqCst);
        // Bracketed paste makes the terminal hand pasted text over as one
        // piece, so it can never be mistaken for keys.
        let mut out = screen();
        let entered = execute!(out, EnterAlternateScreen, EnableBracketedPaste, EnableFocusChange)
            .and_then(|()| if mouse { execute!(out, EnableMouseCapture) } else { Ok(()) })
            .and_then(|()| Terminal::new(CrosstermBackend::new(out)));
        match entered {
            Ok(terminal) => Ok(Self { terminal }),
            Err(error) => {
                restore();
                Err(error)
            }
        }
    }
}

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        restore();
    }
}
