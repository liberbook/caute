//! The database and the life cycle of the chat: stopping and starting,
//! changing the passphrase, export, import, deleting files.
//!
//! The core does these only while the chat is stopped. Each use case stops
//! it when it runs, does its work, and starts it again, so a view calls one
//! thing and the phase in the state tells it what is going on.

use std::path::Path;
use std::sync::atomic::Ordering;
use std::sync::Arc;

use caute_domain::passphrase_problem;

use crate::ports::{OpenOutcome, StorageUsage};
use crate::events::DomainEvent;
use crate::state::Phase;
use crate::{App, AppError, Result};

fn set_phase(app: &App, phase: Phase) {
    app.store().dispatch(&DomainEvent::PhaseChanged(phase));
}

/// Stops the chat if it runs; says whether it did.
fn stop_if_running(app: &App) -> Result<bool> {
    let phase = app.store().read(|state| state.phase.clone());
    match phase {
        Phase::Running => {
            app.ports().control.stop_chat()?;
            set_phase(app, Phase::Stopped);
            Ok(true)
        }
        Phase::Stopped => Ok(false),
        _ => Err(AppError::NotAllowed("The chat database is not open.".into())),
    }
}

fn start_again(app: &App) -> Result<()> {
    app.ports().session.start()?;
    set_phase(app, Phase::Running);
    Ok(())
}

/// Runs `work` with the chat stopped and starts the chat again afterwards
/// if it was running, whether the work succeeded or not.
fn while_stopped<T>(app: &App, work: impl FnOnce() -> Result<T>) -> Result<T> {
    let was_running = stop_if_running(app)?;
    match work() {
        Ok(done) => {
            if was_running {
                start_again(app)?;
            }
            Ok(done)
        }
        Err(error) => {
            // The work's own failure is the one worth reporting.
            go_on_after_failure(app, was_running);
            Err(error)
        }
    }
}

/// After work on the stopped chat failed: goes on as before when nothing was
/// touched. The core may have closed the database before the failure, though,
/// and does not open it again; it may even report a start as done then. So
/// the database is asked first, and when it does not answer it is closed for
/// good: the front end unlocks it again.
fn go_on_after_failure(app: &App, was_running: bool) {
    if app.store().read(|state| state.phase != Phase::Stopped) {
        return; // the work has said already where things stand
    }
    if app.ports().profiles.list().is_err() {
        let _ = app.ports().control.close();
        app.store().dispatch(&DomainEvent::DataClosed);
    } else if was_running {
        let _ = start_again(app);
    }
}

/// Stops sending and receiving ("stop chat" of the settings). The database
/// stays open: the chats can be read, exported, re-encrypted.
#[derive(Debug)]
pub struct StopChat<'a> {
    pub(crate) app: &'a Arc<App>,
}

impl StopChat<'_> {
    pub fn execute(&self) -> Result<()> {
        stop_if_running(self.app).map(|_| ())
    }
}

/// Starts the chat again after [`StopChat`].
#[derive(Debug)]
pub struct StartChat<'a> {
    pub(crate) app: &'a Arc<App>,
}

impl StartChat<'_> {
    pub fn execute(&self) -> Result<()> {
        match self.app.store().read(|state| state.phase.clone()) {
            Phase::Running => Ok(()),
            Phase::Stopped => start_again(self.app),
            _ => Err(AppError::NotAllowed("The chat database is not open.".into())),
        }
    }
}

/// Sets, changes or removes the database passphrase.
#[derive(Debug)]
pub struct ChangePassphrase<'a> {
    pub(crate) app: &'a Arc<App>,
}

impl ChangePassphrase<'_> {
    /// `current` is empty for an unencrypted database; an empty `new`
    /// removes the encryption.
    pub fn execute(&self, current: &str, new: &str) -> Result<()> {
        if !new.is_empty() {
            if let Some(problem) = passphrase_problem(new) {
                return Err(AppError::NotAllowed(problem.into()));
            }
        }
        if new == current {
            return Err(AppError::NotAllowed("The new passphrase is the same as the current one.".into()));
        }
        let app = self.app;
        let ports = app.ports();
        while_stopped(app, || {
            // A refused change (wrong current passphrase) leaves the store
            // as it was, and the chat simply goes on.
            ports.database.change_passphrase(current, new)?;
            app.passphrase_unknown.store(false, Ordering::Relaxed);
            // The core does not go on with a store it re-encrypted: the
            // database is opened anew with the new passphrase.
            ports.control.close()?;
            let problem = match ports.session.open(new, false) {
                Ok(OpenOutcome::Opened) => None,
                Ok(other) => Some(format!("{other:?}")),
                Err(error) => Some(error.to_string()),
            };
            if let Some(problem) = problem {
                let reason = format!("The database could not be opened again: {problem}");
                set_phase(app, Phase::Failed(reason.clone()));
                return Err(AppError::Core(reason));
            }
            // The gateway starts from a clean slate after opening: it knows
            // the profiles (to notify for those that are not active) and the
            // chats only once they are listed.
            app.store().dispatch(&DomainEvent::Profiles(ports.profiles.list()?));
            app.load_chat_list().execute()
        })
    }
}

/// Writes the databases and files into one archive.
#[derive(Debug)]
pub struct ExportArchive<'a> {
    pub(crate) app: &'a Arc<App>,
}

impl ExportArchive<'_> {
    /// Returns what could not be put into the archive, as texts to show.
    /// Refused, as in the classic app, while the database has the random
    /// passphrase nobody was told: the archive could never be opened.
    pub fn execute(&self, archive: &Path) -> Result<Vec<String>> {
        if self.app.passphrase_unknown.load(Ordering::Relaxed) {
            return Err(AppError::NotAllowed(
                "Not exported: the database still has the random passphrase the classic app gave it, so nobody could open \
                 the archive. Set your own passphrase in the classic app first."
                    .into(),
            ));
        }
        if archive.is_dir() {
            return Err(AppError::NotAllowed("Choose a file name for the archive, not a folder.".into()));
        }
        while_stopped(self.app, || self.app.ports().database.export(archive))
    }
}

/// Replaces all data with the content of an archive.
///
/// Afterwards the phase is `Locked`: the imported database has its own
/// passphrase, so the front end unlocks it as at start-up.
#[derive(Debug)]
pub struct ImportArchive<'a> {
    pub(crate) app: &'a Arc<App>,
}

impl ImportArchive<'_> {
    /// Returns what could not be restored, as texts to show.
    pub fn execute(&self, archive: &Path) -> Result<Vec<String>> {
        if !archive.is_file() {
            return Err(AppError::NotFound("The archive".into()));
        }
        let app = self.app;
        let was_running = stop_if_running(app)?;
        match app.ports().database.import(archive) {
            Ok(problems) => {
                // What was open is replaced: whatever closing it says, it
                // is of no use any more.
                let _ = app.ports().control.close();
                app.store().dispatch(&DomainEvent::DataClosed);
                Ok(problems)
            }
            Err(error) => {
                go_on_after_failure(app, was_running);
                Err(error)
            }
        }
    }
}

/// Deletes every file of the chat (received and sent); messages stay.
#[derive(Debug)]
pub struct DeleteFiles<'a> {
    pub(crate) app: &'a Arc<App>,
}

impl DeleteFiles<'_> {
    /// Returns how much was freed.
    pub fn execute(&self) -> Result<StorageUsage> {
        while_stopped(self.app, || {
            let freed = self.app.ports().database.delete_files()?;
            self.app.ports().local_files.forget_copies();
            Ok(freed)
        })
    }
}

/// Deletes all chat data of this device: profiles, contacts, messages,
/// files. Nobody is told; the servers keep what they hold until it expires.
///
/// The chat is stopped first. Afterwards the phase is `Locked` and no
/// database exists, so the front end goes through its first-start flow
/// (`App::unlock().is_new_database()` is true: choose a passphrase, create
/// a profile). When the deletion is refused nothing is lost and the chat runs on.
#[derive(Debug)]
pub struct DeleteAllData<'a> {
    pub(crate) app: &'a Arc<App>,
}

impl DeleteAllData<'_> {
    pub fn execute(&self) -> Result<()> {
        let app = self.app;
        let was_running = stop_if_running(app)?;
        match app.ports().reset.delete_all() {
            Ok(()) => {
                app.store().dispatch(&DomainEvent::DataClosed);
                Ok(())
            }
            Err(error) => {
                go_on_after_failure(app, was_running);
                Err(error)
            }
        }
    }
}
