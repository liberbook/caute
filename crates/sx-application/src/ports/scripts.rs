//! The user's own scripts, as the application needs them from the system:
//! what is in the scripts folder, and running one of them over a text.
//!
//! Two concerns, so each can be replaced or left out: the folder knows
//! nothing of running, the runner nothing of what is offered. Which files
//! are offered and under what names, what becomes of a script's output and
//! where it may be put is decided in [`crate::scripts`], not behind these
//! traits.

use std::ffi::{OsStr, OsString};
use std::path::PathBuf;
use std::time::Duration;

use crate::{AppError, Result};

/// Why a file (or the whole folder) is not used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScriptProblem {
    /// A file without the right to run it.
    NotExecutable,
    /// Other users of this computer could change it.
    WritableByOthers,
    /// It belongs to another user (who is not the system's administrator).
    NotYours,
    /// It could not be looked at; the system's words.
    Unreadable(String),
}

/// A regular file of the scripts folder, as it was found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScriptFile {
    pub file: OsString,
    pub problem: Option<ScriptProblem>,
}

/// What is in the place of the scripts folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FolderState {
    /// It was not made yet.
    Missing,
    /// It is there, but nothing in it may be run.
    Refused(ScriptProblem),
    /// Its files, in no particular order.
    Files(Vec<ScriptFile>),
}

/// The scripts folder as it is now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScriptListing {
    /// Where it is, for showing it to the user.
    pub folder: PathBuf,
    pub state: FolderState,
}

/// The folder the user keeps scripts in.
pub trait ScriptFolder: Send + Sync {
    /// Looks into the folder. Changes nothing and runs nothing.
    fn list(&self) -> ScriptListing;
    /// Shows the folder in the user's file manager, making it first (for
    /// this user only) when it is missing.
    fn show(&self) -> Result<()>;
}

/// How long a script may run and how much it may say.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScriptLimits {
    pub time: Duration,
    /// Bytes of standard output; more ends the script.
    pub output: usize,
    /// Bytes kept of standard error; the rest is thrown away.
    pub errors: usize,
}

impl Default for ScriptLimits {
    fn default() -> Self {
        Self { time: Duration::from_secs(30), output: 256 * 1024, errors: 4 * 1024 }
    }
}

/// How a run ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScriptEnd {
    /// It ended by itself. `code` is `None` when a signal ended it.
    Exited { code: Option<i32>, output: Vec<u8>, errors: Vec<u8> },
    /// It was never started, and why.
    NotStarted(String),
    /// It ran longer than allowed and was stopped.
    TimedOut,
    /// It printed more than allowed and was stopped.
    TooMuchOutput,
    /// It was stopped with [`RunningScript::cancel`].
    Cancelled,
}

/// Called once with the end of a run.
pub type ScriptDone = Box<dyn FnOnce(ScriptEnd) + Send>;

/// Runs scripts of the folder.
pub trait ScriptRunner: Send + Sync {
    /// Runs `file` of the scripts folder with `text` on its standard input.
    ///
    /// Returns at once. `done` is called exactly once, always on another
    /// thread. The script is given the text and nothing else: whoever
    /// implements this must not add arguments or variables that tell it
    /// about the chat.
    fn start(&self, file: &OsStr, text: String, limits: ScriptLimits, done: ScriptDone) -> Box<dyn RunningScript>;
}

/// A script that was started. Dropping it leaves the script running.
pub trait RunningScript: Send {
    /// Stops the script and everything it started. When this returns they
    /// have been told to end in a way they cannot refuse.
    fn cancel(&self);
}

/// No scripts here: the folder is missing for good and nothing runs.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoScripts;

const NONE_HERE: &str = "Running scripts";

impl ScriptFolder for NoScripts {
    fn list(&self) -> ScriptListing {
        ScriptListing { folder: PathBuf::new(), state: FolderState::Missing }
    }

    fn show(&self) -> Result<()> {
        Err(AppError::Unsupported(NONE_HERE.to_owned()))
    }
}

impl RunningScript for NoScripts {
    fn cancel(&self) {}
}

impl ScriptRunner for NoScripts {
    fn start(&self, _file: &OsStr, _text: String, _limits: ScriptLimits, done: ScriptDone) -> Box<dyn RunningScript> {
        std::thread::spawn(move || done(ScriptEnd::NotStarted(AppError::Unsupported(NONE_HERE.to_owned()).to_string())));
        Box::new(*self)
    }
}
