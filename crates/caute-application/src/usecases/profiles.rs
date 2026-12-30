//! The user's profiles.

use caute_domain::ProfileId;

use crate::events::DomainEvent;
use crate::ports::{ChatRepository, ProfileControl, Profiles};
use crate::state::Store;
use crate::usecases::chats::LoadChatList;
use crate::{AppError, Result};

fn show_active(profiles: &dyn Profiles, chats: &dyn ChatRepository, store: &Store) -> Result<()> {
    store.dispatch(&DomainEvent::ChatClosed);
    store.dispatch(&DomainEvent::Profiles(profiles.list()?));
    LoadChatList { chats, store }.execute()
}

/// Makes another profile the active one and shows its chats.
#[allow(missing_debug_implementations)]
#[derive(Clone, Copy)]
pub struct SwitchProfile<'a> {
    pub profiles: &'a dyn Profiles,
    pub chats: &'a dyn ChatRepository,
    pub store: &'a Store,
}

impl SwitchProfile<'_> {
    pub fn execute(&self, profile: ProfileId, password: Option<&str>) -> Result<()> {
        self.profiles.switch(profile, password)?;
        show_active(self.profiles, self.chats, self.store)
    }
}

/// Creates a profile and makes it the active one. When it is the first
/// profile (phase `NoProfile`), follow with `App::unlock().resume()`.
#[allow(missing_debug_implementations)]
#[derive(Clone, Copy)]
pub struct CreateProfile<'a> {
    pub profiles: &'a dyn Profiles,
    pub chats: &'a dyn ChatRepository,
    pub store: &'a Store,
}

impl CreateProfile<'_> {
    pub fn execute(&self, display_name: &str, full_name: &str) -> Result<()> {
        let display_name = display_name.trim();
        if display_name.is_empty() {
            return Err(AppError::NotAllowed("A profile needs a name.".into()));
        }
        let created = self.profiles.create(display_name, full_name.trim())?;
        if !created.active {
            self.profiles.switch(created.id, None)?;
        }
        show_active(self.profiles, self.chats, self.store)
    }
}

/// What the password of a hidden profile must not be.
fn password(text: &str) -> Result<&str> {
    if text.is_empty() {
        Err(AppError::NotAllowed("A hidden profile needs a password.".into()))
    } else {
        Ok(text)
    }
}

/// Hides a profile behind a password, or shows a hidden one again.
#[allow(missing_debug_implementations)]
#[derive(Clone, Copy)]
pub struct HideProfile<'a> {
    pub control: &'a dyn ProfileControl,
    pub profiles: &'a dyn Profiles,
    pub store: &'a Store,
}

impl HideProfile<'_> {
    fn known(&self, profile: ProfileId) -> Result<caute_domain::Profile> {
        // The state lists only what the user sees; a hidden profile that is
        // not open is known to the port alone.
        let listed = self.profiles.list()?;
        listed.into_iter().find(|p| p.id == profile).ok_or_else(|| AppError::NotFound("The profile".into()))
    }

    /// Hides a visible profile. One profile has to stay visible.
    pub fn hide(&self, profile: ProfileId, with_password: &str) -> Result<caute_domain::Profile> {
        let with_password = password(with_password)?;
        let all = self.profiles.list()?;
        let target = all.iter().find(|p| p.id == profile).ok_or_else(|| AppError::NotFound("The profile".into()))?;
        if target.hidden {
            return Err(AppError::NotAllowed("This profile is hidden already.".into()));
        }
        if !all.iter().any(|p| p.id != profile && !p.hidden) {
            return Err(AppError::NotAllowed("There should be at least one visible user profile.".into()));
        }
        let changed = self.control.hide(profile, with_password)?;
        self.store.dispatch(&DomainEvent::Profiles(self.profiles.list()?));
        Ok(changed)
    }

    /// Shows a hidden profile in the list again.
    pub fn unhide(&self, profile: ProfileId, its_password: &str) -> Result<caute_domain::Profile> {
        let its_password = password(its_password)?;
        if !self.known(profile)?.hidden {
            return Err(AppError::NotAllowed("This profile is not hidden.".into()));
        }
        let changed = self.control.unhide(profile, its_password)?;
        self.store.dispatch(&DomainEvent::Profiles(self.profiles.list()?));
        Ok(changed)
    }
}

/// How much of a profile to delete.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ProfileDeletion {
    /// The profile and its connections on the servers ("Profile and server
    /// connections" of the classic app).
    WithServerData,
    /// What is on this device ("Local profile data only").
    LocalOnly,
}

/// Deletes a profile with its chats. The active profile gives way to
/// another visible one first; the last visible profile cannot be deleted.
#[allow(missing_debug_implementations)]
#[derive(Clone, Copy)]
pub struct DeleteProfile<'a> {
    pub control: &'a dyn ProfileControl,
    pub profiles: &'a dyn Profiles,
    pub chats: &'a dyn ChatRepository,
    pub store: &'a Store,
}

impl DeleteProfile<'_> {
    pub fn execute(&self, profile: ProfileId, its_password: Option<&str>, how: ProfileDeletion) -> Result<()> {
        let all = self.profiles.list()?;
        let target = all.iter().find(|p| p.id == profile).ok_or_else(|| AppError::NotFound("The profile".into()))?;
        if target.hidden && its_password.is_none_or(str::is_empty) {
            return Err(AppError::NotAllowed("A hidden profile is deleted with its password.".into()));
        }
        if target.active {
            // The active profile cannot be deleted from under itself.
            let next = all
                .iter()
                .find(|p| p.id != profile && !p.hidden)
                .ok_or_else(|| AppError::NotAllowed("This is the only visible profile. Create another one before deleting it.".into()))?;
            SwitchProfile { profiles: self.profiles, chats: self.chats, store: self.store }.execute(next.id, None)?;
        }
        self.control.delete(profile, its_password, how == ProfileDeletion::WithServerData)?;
        self.store.dispatch(&DomainEvent::Profiles(self.profiles.list()?));
        Ok(())
    }
}

/// Puts a changed profile into the state's list.
fn show_changed(store: &Store, changed: caute_domain::Profile) {
    let mut profiles = store.read(|state| state.profiles.clone());
    match profiles.iter_mut().find(|p| p.id == changed.id) {
        Some(known) => *known = changed,
        None => profiles.push(changed),
    }
    store.dispatch(&DomainEvent::Profiles(profiles));
}

/// Renames a profile or mutes it.
#[allow(missing_debug_implementations)]
#[derive(Clone, Copy)]
pub struct ChangeProfile<'a> {
    pub profiles: &'a dyn Profiles,
    pub store: &'a Store,
}

impl ChangeProfile<'_> {
    pub fn rename(&self, profile: ProfileId, display_name: &str, full_name: &str) -> Result<caute_domain::Profile> {
        let display_name = display_name.trim();
        if display_name.is_empty() {
            return Err(AppError::NotAllowed("A profile needs a name.".into()));
        }
        let changed = self.profiles.rename(profile, display_name, full_name.trim())?;
        show_changed(self.store, changed.clone());
        Ok(changed)
    }

    /// A muted profile raises no notifications while it is not active.
    pub fn set_muted(&self, profile: ProfileId, muted: bool) -> Result<caute_domain::Profile> {
        let changed = self.profiles.set_muted(profile, muted)?;
        show_changed(self.store, changed.clone());
        Ok(changed)
    }
}
