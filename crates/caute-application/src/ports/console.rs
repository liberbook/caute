//! The developer console: raw commands to the chat core and what it says.

use crate::Result;

/// What a line of the console log is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ConsoleKind {
    /// A command sent to the core (by the user or by the program).
    Command,
    /// The core's answer to the command before it.
    Response,
    /// Something the core reported on its own.
    Event,
}

/// One line of the console log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConsoleEntry {
    /// Counts up for as long as the program runs, so a view can ask for
    /// "everything after the last line I have".
    pub seq: u64,
    pub kind: ConsoleKind,
    /// The command as sent, or the answer or event as the core gave it
    /// (JSON). Very long texts are cut; `truncated` says so.
    pub text: String,
    pub truncated: bool,
}

/// The chat console of the classic app: talk to the core directly.
///
/// The log is bounded and recording is off until asked for, so the console
/// costs nothing when nobody looks at it.
pub trait Console: Send + Sync {
    /// Sends a command as typed and returns the core's answer as it came
    /// (JSON text). A refusal by the core is an answer too, not an error;
    /// the error is for when the core cannot be reached at all.
    fn send(&self, command: &str) -> Result<String>;
    /// Starts or stops keeping commands, answers and events.
    fn set_recording(&self, on: bool);
    fn is_recording(&self) -> bool;
    /// The kept lines with `seq` greater than `after`, oldest first.
    fn log(&self, after: u64) -> Vec<ConsoleEntry>;
    fn clear(&self);
}
