//! The developer console: raw commands, and a bounded log of what went to
//! the core and came back.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use caute_application::ports::{Console, ConsoleEntry, ConsoleKind};
use caute_application::Result;

use crate::gateway::CoreGateway;

/// Lines kept; older ones are dropped.
const KEPT: usize = 500;
/// Longest text kept per line. A chat list can be megabytes.
const LONGEST: usize = 64 * 1024;

/// Commands whose arguments are secrets (database keys, profile passwords):
/// only the command's name is kept.
const SECRET: [&str; 8] =
    ["/_db encryption", "/db test key", "/db key", "/_db export", "/_user ", "/_hide user", "/_unhide user", "/_delete user"];

#[derive(Debug, Default)]
struct Log {
    lines: VecDeque<ConsoleEntry>,
    seq: u64,
}

/// The console's memory. Checking whether it records is one atomic read, so
/// it can sit on the path of every command.
#[derive(Debug, Default)]
pub(crate) struct Recorder {
    on: AtomicBool,
    log: Mutex<Log>,
}

impl Recorder {
    pub(crate) fn new(on: bool) -> Self {
        Self { on: AtomicBool::new(on), log: Mutex::default() }
    }

    pub(crate) fn is_on(&self) -> bool {
        self.on.load(Ordering::Relaxed)
    }

    pub(crate) fn note(&self, kind: ConsoleKind, text: &str) {
        if !self.is_on() {
            return;
        }
        let (text, truncated) = match kind {
            ConsoleKind::Command => (without_secrets(text), false),
            _ => cut(text),
        };
        let mut log = self.log.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        log.seq += 1;
        let seq = log.seq;
        log.lines.push_back(ConsoleEntry { seq, kind, text, truncated });
        while log.lines.len() > KEPT {
            log.lines.pop_front();
        }
    }

    fn after(&self, seq: u64) -> Vec<ConsoleEntry> {
        let log = self.log.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        log.lines.iter().filter(|line| line.seq > seq).cloned().collect()
    }

    fn clear(&self) {
        self.log.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).lines.clear();
    }
}

fn cut(text: &str) -> (String, bool) {
    if text.len() <= LONGEST {
        return (text.to_owned(), false);
    }
    let end = (0..=LONGEST).rev().find(|index| text.is_char_boundary(*index)).unwrap_or(0);
    (text[..end].to_owned(), true)
}

/// The command as it may be shown: without keys and passwords.
pub(crate) fn without_secrets(command: &str) -> String {
    match SECRET.iter().find(|prefix| command.starts_with(**prefix)) {
        Some(prefix) => format!("{} …", prefix.trim_end()),
        None => cut(command).0,
    }
}

impl Console for CoreGateway {
    fn send(&self, command: &str) -> Result<String> {
        self.send_raw(command.trim())
    }

    fn set_recording(&self, on: bool) {
        self.recorder.on.store(on, Ordering::Relaxed);
    }

    fn is_recording(&self) -> bool {
        self.recorder.is_on()
    }

    fn log(&self, after: u64) -> Vec<ConsoleEntry> {
        self.recorder.after(after)
    }

    fn clear(&self) {
        self.recorder.clear();
    }
}

impl CoreGateway {
    /// The next event of the core as it came, bypassing the application's
    /// event stream. For development tools only: an event taken here never
    /// reaches the application.
    pub fn receive_raw(&self, timeout: Duration) -> Option<String> {
        let micros = i32::try_from(timeout.as_micros()).unwrap_or(i32::MAX);
        self.core().ok()?.receive(micros).ok().flatten()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_is_kept_until_recording_is_on() {
        let recorder = Recorder::new(false);
        recorder.note(ConsoleKind::Command, "/users");
        assert!(recorder.after(0).is_empty());
        recorder.on.store(true, Ordering::Relaxed);
        recorder.note(ConsoleKind::Command, "/users");
        recorder.note(ConsoleKind::Response, "{}");
        let lines = recorder.after(0);
        assert_eq!(lines.iter().map(|line| (line.seq, line.kind)).collect::<Vec<_>>(), [(1, ConsoleKind::Command), (2, ConsoleKind::Response)]);
        assert_eq!(recorder.after(1).len(), 1);
        recorder.clear();
        assert!(recorder.after(0).is_empty());
    }

    #[test]
    fn the_log_is_bounded_in_lines_and_in_length() {
        let recorder = Recorder::new(true);
        for n in 0..KEPT + 10 {
            recorder.note(ConsoleKind::Event, &n.to_string());
        }
        let lines = recorder.after(0);
        assert_eq!(lines.len(), KEPT);
        assert_eq!(lines[0].text, "10");
        recorder.note(ConsoleKind::Response, &"é".repeat(LONGEST));
        let long = recorder.after(0).pop().unwrap();
        assert!(long.truncated && long.text.len() <= LONGEST && long.text.chars().all(|c| c == 'é'));
    }

    #[test]
    fn keys_and_passwords_never_reach_the_log() {
        assert_eq!(without_secrets(r#"/_db encryption {"currentKey":"a","newKey":"b"}"#), "/_db encryption …");
        assert_eq!(without_secrets(r#"/_user 2 "secret""#), "/_user …");
        assert_eq!(without_secrets(r#"/_hide user 2 "secret""#), "/_hide user …");
        assert_eq!(without_secrets("/_get chats 1 pcc=on"), "/_get chats 1 pcc=on");
    }
}
