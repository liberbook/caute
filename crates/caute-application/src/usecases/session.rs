//! Opening the database and starting the chat.

use std::sync::atomic::Ordering;
use std::sync::Arc;

use crate::events::DomainEvent;
use crate::ports::OpenOutcome;
use crate::state::Phase;
use caute_domain::Secret;

use crate::{App, Result};

/// Takes the data for this process, opens the database and starts the chat.
///
/// `passphrase` is what the user typed; `None` tries the stored passphrase and
/// then an empty one (an unencrypted database). The database is upgraded only
/// when `allow_upgrade` is set, which the user must have agreed to.
#[derive(Debug)]
pub struct Unlock<'a> {
    pub(crate) app: &'a Arc<App>,
}

impl Unlock<'_> {
    /// True before the very first run on a data folder: there is no database
    /// yet, so the passphrase given to [`Unlock::execute`] becomes its
    /// passphrase. A front end can ask here and offer "set a passphrase
    /// (recommended) / continue without" instead of the usual prompt, then
    /// call [`Unlock::create`]. A front end that does not ask gets what it
    /// got before: `execute(None, ..)` makes an unencrypted database.
    pub fn is_new_database(&self) -> bool {
        !self.app.ports().database.exists()
    }

    /// Creates the database with the passphrase the user chose; `None`
    /// creates it without encryption. Refuses a passphrase the classic app
    /// could not open, and refuses when a database exists already.
    ///
    /// The passphrase is kept nowhere: the user has to remember it.
    pub fn create(&self, passphrase: Option<&str>) -> Result<()> {
        if !self.is_new_database() {
            return Err(crate::AppError::NotAllowed("There is a database already; enter its passphrase.".into()));
        }
        if let Some(problem) = passphrase.and_then(caute_domain::passphrase_problem) {
            return Err(crate::AppError::NotAllowed(problem.into()));
        }
        self.execute(Some(passphrase.unwrap_or("")), false)
    }

    /// [`Unlock::execute`] for a passphrase the front end keeps as a
    /// [`Secret`]; it is dropped (wiped) here.
    pub fn execute_secret(&self, passphrase: Option<Secret>, allow_upgrade: bool) -> Result<()> {
        self.execute(passphrase.as_ref().map(Secret::expose), allow_upgrade)
    }

    pub fn execute(&self, passphrase: Option<&str>, allow_upgrade: bool) -> Result<()> {
        let app = self.app;
        let ports = app.ports();
        let store = app.store();
        store.dispatch(&DomainEvent::PhaseChanged(Phase::Unlocking));
        let outcome = ports.guard.acquire().and_then(|()| {
            // Held as a `Secret`: wiped as soon as the database is open.
            let passphrase = match passphrase {
                Some(typed) => Secret::from(typed),
                None => Secret::from(ports.passphrases.stored().unwrap_or_default()),
            };
            let unknown = ports.passphrases.is_initial_random() && ports.passphrases.stored().map(Secret::from).as_ref() == Some(&passphrase);
            app.passphrase_unknown.store(unknown, Ordering::Relaxed);
            ports.session.open(passphrase.expose(), allow_upgrade)
        });
        let outcome = match outcome {
            Ok(outcome) => outcome,
            Err(error) => {
                self.give_up(&error);
                return Ok(());
            }
        };
        match outcome {
            OpenOutcome::Opened => {}
            OpenOutcome::WrongPassphrase => {
                ports.guard.release();
                store.dispatch(&DomainEvent::PhaseChanged(Phase::WrongPassphrase));
                return Ok(());
            }
            OpenOutcome::UpgradeNeeded { details } => {
                ports.guard.release();
                store.dispatch(&DomainEvent::PhaseChanged(Phase::UpgradeNeeded(details)));
                return Ok(());
            }
            OpenOutcome::Failed(reason) => {
                ports.guard.release();
                store.dispatch(&DomainEvent::PhaseChanged(Phase::Failed(reason)));
                return Ok(());
            }
        }
        let profiles = match ports.profiles.list() {
            Ok(profiles) => profiles,
            Err(error) => {
                self.give_up(&error);
                return Ok(());
            }
        };
        let has_active = profiles.iter().any(|profile| profile.active);
        store.dispatch(&DomainEvent::Profiles(profiles));
        if !has_active {
            store.dispatch(&DomainEvent::PhaseChanged(Phase::NoProfile));
            return Ok(());
        }
        self.resume()
    }

    /// Starts the chat once the database is open and a profile is active.
    /// Called on its own after the first profile was created.
    pub fn resume(&self) -> Result<()> {
        let app = self.app;
        if let Err(error) = app.load_chat_list().execute() {
            self.give_up(&error);
            return Ok(());
        }
        app.start_event_pump();
        // Said once, and nothing is refused: most of a newer core works.
        if let Some(notice) = app.ports().session.version().ok().as_deref().and_then(untested_core) {
            app.store().dispatch(&DomainEvent::Notice(notice));
        }
        // The user stopped the chat in the classic app on this data: open,
        // but do not connect until asked ("start chat" of the Stopped phase).
        let stopped_there = app
            .ports()
            .preferences
            .get(crate::ports::settings_keys::CLASSIC_CHAT_STOPPED)
            .is_some_and(|value| value.trim().eq_ignore_ascii_case("true"));
        if stopped_there {
            app.store().dispatch(&DomainEvent::PhaseChanged(Phase::Stopped));
            return Ok(());
        }
        if let Err(error) = app.ports().session.start() {
            // Everything is loaded, only the chat does not run: as after
            // "stop chat", with the reason as the notice.
            app.store().dispatch(&DomainEvent::PhaseChanged(Phase::Stopped));
            return Err(error);
        }
        app.store().dispatch(&DomainEvent::PhaseChanged(Phase::Running));
        Ok(())
    }

    /// Nothing can be shown without what failed: closes the database, which
    /// may be open already, so that the next attempt starts afresh.
    fn give_up(&self, error: &crate::AppError) {
        let ports = self.app.ports();
        let _ = ports.session.stop();
        ports.guard.release();
        self.app.store().dispatch(&DomainEvent::PhaseChanged(Phase::Failed(error.to_string())));
    }
}

/// The chat core series this program was tested with: major and minor.
pub const TESTED_CORE: (u32, u32) = (7, 1);

/// What to tell the user about a core of another series than the tested
/// one; `None` for the tested series and for a version that cannot be read.
pub fn untested_core(version: &str) -> Option<String> {
    let mut numbers = version.split(|c: char| !c.is_ascii_digit()).filter(|part| !part.is_empty()).map(str::parse::<u32>);
    let (Some(Ok(major)), Some(Ok(minor))) = (numbers.next(), numbers.next()) else {
        return None;
    };
    let (tested_major, tested_minor) = TESTED_CORE;
    ((major, minor) != TESTED_CORE).then(|| {
        format!("Chat core {version} was not tested with this program (tested: {tested_major}.{tested_minor}). Something may not be shown.")
    })
}

#[cfg(test)]
mod tests {
    use super::untested_core;

    #[test]
    fn only_another_series_of_the_core_is_remarked_on() {
        assert_eq!(untested_core("7.1.6.0"), None);
        assert_eq!(untested_core("7.1.10.2"), None);
        assert_eq!(untested_core("fake core 7.1.6"), None);
        assert!(untested_core("7.2.0.1").unwrap().contains("7.2.0.1"));
        assert!(untested_core("7.0.0.12").is_some());
        assert!(untested_core("8.0").is_some());
        assert_eq!(untested_core(""), None);
        assert_eq!(untested_core("unknown"), None);
    }
}
