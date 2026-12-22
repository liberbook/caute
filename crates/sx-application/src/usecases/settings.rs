//! Settings: network, privacy, the user's own profile, the console.

use super::active_profile;
use crate::events::DomainEvent;
use crate::ports::{
    settings_keys, Console, NetworkControl, NetworkSettings, Operator, OwnProfile, Preferences, Privacy, PrivacyChange,
    ProfileEditor, Profiles, Servers, UserServer,
};
use crate::notifications::NotificationPreview;
use crate::state::Store;
use crate::{AppError, Result};

fn flag(on: bool) -> &'static str {
    if on {
        "true"
    } else {
        "false"
    }
}

/// Applies new network settings; they are kept for the next start.
#[allow(missing_debug_implementations)]
#[derive(Clone, Copy)]
pub struct ChangeNetwork<'a> {
    pub network: &'a dyn NetworkControl,
}

impl ChangeNetwork<'_> {
    pub fn execute(&self, settings: &NetworkSettings) -> Result<()> {
        if let Some(problem) = settings.problem() {
            return Err(AppError::NotAllowed(problem));
        }
        self.network.apply(settings)
    }

    /// Drops the connections to the servers and makes them again.
    pub fn reconnect(&self) -> Result<()> {
        self.network.reconnect()
    }

    pub fn reset_statistics(&self) -> Result<()> {
        self.network.reset_statistics()
    }
}

/// The servers and their operators.
#[allow(missing_debug_implementations)]
#[derive(Clone, Copy)]
pub struct ChangeServers<'a> {
    pub servers: &'a dyn Servers,
    pub store: &'a Store,
}

impl ChangeServers<'_> {
    pub fn set_operators(&self, operators: &[Operator]) -> Result<Vec<Operator>> {
        self.servers.set_operators(operators)
    }

    /// Accepts the current conditions of use for these operators.
    pub fn accept_conditions(&self, operators: &[i64]) -> Result<Vec<Operator>> {
        if operators.is_empty() {
            return Err(AppError::NotAllowed("No operator waits for the conditions to be accepted.".into()));
        }
        let conditions = self.servers.conditions()?;
        self.servers.accept_conditions(conditions.id, operators)
    }

    /// Saves the active profile's servers after the core found no problem.
    pub fn save(&self, servers: &[UserServer]) -> Result<Vec<UserServer>> {
        let profile = active_profile(self.store)?;
        let problems = self.servers.validate(profile, servers)?;
        if !problems.is_empty() {
            return Err(AppError::NotAllowed(problems.join(" ")));
        }
        self.servers.set_servers(profile, servers)
    }

    /// Connects to a server once; `Some(reason)` when that failed.
    pub fn test(&self, address: &str) -> Result<Option<String>> {
        self.servers.test(active_profile(self.store)?, address)
    }
}

/// Remembers one of the program's own settings (how it looks, where its
/// dialogs start). Only keys of the front end's own groups are taken, so a
/// front end cannot change a setting that belongs to a use case.
#[allow(missing_debug_implementations)]
#[derive(Clone, Copy)]
pub struct SaveSetting<'a> {
    pub preferences: &'a dyn Preferences,
}

impl SaveSetting<'_> {
    /// The key groups a front end may write.
    pub const GROUPS: [&'static str; 3] = ["gui.", "files.", "window."];

    pub fn execute(&self, key: &str, value: &str) -> Result<()> {
        if !Self::GROUPS.iter().any(|group| key.starts_with(group)) {
            return Err(AppError::NotAllowed(format!("The setting {key} is not one of the front end's.")));
        }
        self.preferences.set(key, value)
    }
}

/// Flips one privacy switch. Those that belong to this device, not to the
/// profile, are remembered in this program's own preferences.
#[allow(missing_debug_implementations)]
#[derive(Clone, Copy)]
pub struct ChangePrivacy<'a> {
    pub privacy: &'a dyn Privacy,
    pub preferences: &'a dyn Preferences,
    pub store: &'a Store,
}

impl ChangePrivacy<'_> {
    pub fn execute(&self, change: PrivacyChange) -> Result<()> {
        self.privacy.change(active_profile(self.store)?, change)?;
        match change {
            PrivacyChange::EncryptLocalFiles(on) => self.preferences.set(settings_keys::ENCRYPT_LOCAL_FILES, flag(on)),
            PrivacyChange::AutoReceiveMedia(on) => self.preferences.set(settings_keys::AUTO_RECEIVE_MEDIA, flag(on)),
            _ => Ok(()),
        }
    }

    /// What notifications show now: this program's choice, else the classic
    /// app's (the composition root layers the two), else
    /// [`NotificationPreview::DEFAULT`].
    pub fn notification_preview(&self) -> NotificationPreview {
        notification_preview(self.preferences)
    }

    /// Changes what notifications show; kept for the next start.
    pub fn set_notification_preview(&self, preview: NotificationPreview) -> Result<()> {
        self.preferences.set(settings_keys::NOTIFICATION_PREVIEW, preview.key())
    }
}

/// The notification preview in force.
pub(crate) fn notification_preview(preferences: &dyn Preferences) -> NotificationPreview {
    preferences
        .get(settings_keys::NOTIFICATION_PREVIEW)
        .and_then(|value| NotificationPreview::from_key(&value))
        .unwrap_or(NotificationPreview::DEFAULT)
}

/// Changes the user's name, description and picture.
#[allow(missing_debug_implementations)]
#[derive(Clone, Copy)]
pub struct UpdateOwnProfile<'a> {
    pub editor: &'a dyn ProfileEditor,
    pub profiles: &'a dyn Profiles,
    pub store: &'a Store,
}

impl UpdateOwnProfile<'_> {
    pub fn execute(&self, changed: &OwnProfile) -> Result<OwnProfile> {
        let profile = active_profile(self.store)?;
        let changed = OwnProfile {
            display_name: changed.display_name.trim().to_owned(),
            full_name: changed.full_name.trim().to_owned(),
            bio: changed.bio.trim().to_owned(),
            ..changed.clone()
        };
        if changed.display_name.is_empty() {
            return Err(AppError::NotAllowed("A profile needs a name.".into()));
        }
        if changed.image.as_ref().is_some_and(|image| !image.starts_with("data:image/")) {
            return Err(AppError::NotAllowed("The profile picture must be prepared first.".into()));
        }
        let saved = self.editor.update(profile, &changed)?;
        self.store.dispatch(&DomainEvent::Profiles(self.profiles.list()?));
        Ok(saved)
    }

    /// Puts the address into the profile or takes it out.
    pub fn share_address(&self, share: bool) -> Result<OwnProfile> {
        self.editor.share_address(active_profile(self.store)?, share)
    }
}

/// The developer console: raw commands and the log of commands and events.
#[allow(missing_debug_implementations)]
#[derive(Clone, Copy)]
pub struct DeveloperConsole<'a> {
    pub console: &'a dyn Console,
    pub preferences: &'a dyn Preferences,
}

impl DeveloperConsole<'_> {
    /// Sends a raw command to the core; returns its answer as text.
    pub fn send(&self, command: &str) -> Result<String> {
        let command = command.trim();
        if command.is_empty() {
            return Err(AppError::NotAllowed("Type a command.".into()));
        }
        self.console.send(command)
    }

    pub fn clear(&self) {
        self.console.clear();
    }

    /// Turns the log on or off, now and for the next start.
    pub fn record(&self, on: bool) -> Result<()> {
        self.console.set_recording(on);
        if !on {
            self.console.clear();
        }
        self.preferences.set(settings_keys::RECORD_CONSOLE, flag(on))
    }
}
