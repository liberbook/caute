//! The chat core's own printing, kept off the terminal.
//!
//! The core sometimes writes to the process's standard output and standard
//! error. A front end that draws on the terminal, or that should be quiet in
//! the shell it was started from, calls [`capture_core_output`] first thing
//! in `main`, before [`crate::build`], and from then on writes its own
//! messages through the [`CoreOutput`] it got.

use std::fs::File;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use sx_ffi::OutputCapture;
use sx_platform::{core_log_file, process_env, trim_core_log, CORE_LOG_LIMIT};

/// Set once standard output was sent to the core log. Process-wide on
/// purpose: the descriptors it describes are process-wide too.
static CAPTURED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether standard output is the core log now (and no longer the terminal).
pub(crate) fn is_captured() -> bool {
    CAPTURED.load(std::sync::atomic::Ordering::SeqCst)
}

/// How often the size of the log is looked at while the program runs.
const CHECK_EVERY: Duration = Duration::from_secs(60);

/// The user's terminal after the core's output was sent elsewhere.
///
/// Cheap to clone; every clone writes to the same terminal.
#[derive(Debug, Clone)]
pub struct CoreOutput {
    inner: Arc<Inner>,
}

#[derive(Debug)]
struct Inner {
    /// `None` when the redirection could not be set up: the program then
    /// writes to the ordinary standard output, as does the core.
    capture: Option<OutputCapture>,
    log: Option<PathBuf>,
    /// One writer at a time, so lines of two threads do not mix.
    err: Mutex<()>,
}

/// Sends everything the chat core prints to
/// `$XDG_STATE_HOME/simplex-lite/core.log` (`~/.local/state/simplex-lite/`),
/// or to nowhere when that file cannot be used, and returns the terminal.
///
/// Call it once, at the start of `main`, before the core is loaded. After
/// it `println!`, `eprintln!` and the standard panic message end up in the
/// log too, so:
///
/// * print with [`CoreOutput::say`] (standard error) or write to
///   [`CoreOutput::terminal_out`];
/// * panics are taken care of: their message goes to the terminal.
///
/// The log holds only what the core printed, and is cut back to its newest
/// part when it grows over half a megabyte.
pub fn capture_core_output() -> CoreOutput {
    capture_into(core_log_file(&process_env))
}

fn capture_into(log: Option<PathBuf>) -> CoreOutput {
    // A log that cannot be written is no reason to show the core's output.
    let log = log.filter(|path| prepare(path).is_ok());
    let capture = OutputCapture::redirect(log.as_deref()).ok();
    let output = CoreOutput { inner: Arc::new(Inner { log: log.filter(|_| capture.is_some()), capture, err: Mutex::new(()) }) };
    if output.inner.capture.is_some() {
        CAPTURED.store(true, std::sync::atomic::Ordering::SeqCst);
        output.report_panics();
        if let Some(path) = output.inner.log.clone() {
            watch_size(path);
        }
    }
    output
}

fn prepare(path: &Path) -> io::Result<()> {
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    trim_core_log(path, CORE_LOG_LIMIT).map(|_| ())
}

/// Keeps the log under its limit for as long as the program runs.
fn watch_size(path: PathBuf) {
    let spawned = std::thread::Builder::new().name("sx-core-log".to_owned()).spawn(move || loop {
        std::thread::sleep(CHECK_EVERY);
        let _ = trim_core_log(&path, CORE_LOG_LIMIT);
    });
    // Without the thread the log is cut at the next start.
    drop(spawned);
}

impl CoreOutput {
    /// No capture: everything is written to the ordinary standard output and
    /// standard error. For runs without a chat core (demo data).
    pub fn direct() -> Self {
        Self { inner: Arc::new(Inner { capture: None, log: None, err: Mutex::new(()) }) }
    }

    /// Whether the core's output is kept away from the terminal. False when
    /// the redirection could not be set up; everything then works as if
    /// [`capture_core_output`] had not been called.
    pub fn is_captured(&self) -> bool {
        self.inner.capture.is_some()
    }

    /// The file the core's output goes to; `None` when it is discarded (or
    /// not captured at all).
    pub fn log_file(&self) -> Option<&Path> {
        self.inner.log.as_deref()
    }

    /// The original standard output: what a terminal interface draws on.
    pub fn terminal_out(&self) -> Box<dyn Write + Send> {
        match self.inner.capture.as_ref().and_then(|capture| capture.terminal_out().ok()) {
            Some(file) => Box::new(file),
            None => Box::new(io::stdout()),
        }
    }

    /// The original standard output as a file, when it was captured; for
    /// code that needs the descriptor itself (`is_terminal`, for one).
    pub fn terminal_file(&self) -> Option<File> {
        self.inner.capture.as_ref().and_then(|capture| capture.terminal_out().ok())
    }

    /// Prints a line for the user on the original standard error.
    pub fn say(&self, text: &str) {
        let _one_at_a_time = self.inner.err.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        match self.inner.capture.as_ref().and_then(|capture| capture.terminal_err().ok()) {
            Some(mut file) => {
                let _ = writeln!(file, "{text}");
            }
            None => eprintln!("{text}"),
        }
    }

    /// Makes a panic print its message on the terminal instead of into the
    /// log. A hook installed later (to restore a terminal first, say) should
    /// call the one it replaces, which is this.
    fn report_panics(&self) {
        let output = self.clone();
        std::panic::set_hook(Box::new(move |info| {
            let thread = std::thread::current();
            output.say(&format!("thread '{}' {info}", thread.name().unwrap_or("<unnamed>")));
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // The redirection itself is tested in `sx-ffi` on descriptors of its
    // own; here standard output must stay the test harness's.

    #[test]
    fn a_log_folder_is_made_and_an_oversized_log_cut_before_use() {
        let dir = std::env::temp_dir().join(format!("sx-wiring-output-{}", std::process::id()));
        let path = dir.join("state/simplex-lite/core.log");
        prepare(&path).unwrap();
        assert!(path.parent().unwrap().is_dir());
        let old: String = (0..CORE_LOG_LIMIT / 8 + 100).map(|n| format!("{n:07}\n")).collect();
        std::fs::write(&path, &old).unwrap();
        prepare(&path).unwrap();
        let kept = std::fs::read_to_string(&path).unwrap();
        assert!(kept.len() as u64 <= CORE_LOG_LIMIT / 2 && old.ends_with(&kept));
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn without_a_capture_the_program_writes_where_it_always_did() {
        let output = CoreOutput::direct();
        assert!(!output.is_captured() && output.log_file().is_none() && output.terminal_file().is_none());
        // Must not panic or block.
        output.terminal_out().flush().unwrap();
    }
}
