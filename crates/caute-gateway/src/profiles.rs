//! The user's profiles.

use caute_application::ports::{ProfileControl, Profiles};
use caute_application::{AppError, Result};
use caute_domain::{Profile, ProfileId};
use caute_wire::commands;
use caute_wire::model as wire;
use caute_wire::responses::Response;

use crate::gateway::CoreGateway;
use crate::map::profile::{edited_name, profile};
use crate::session::unexpected;

impl CoreGateway {
    fn users(&self) -> Result<Vec<wire::UserInfo>> {
        let command = commands::list_users();
        match self.request(&command)? {
            Response::UsersList { users } => {
                self.remember_profiles(&users.iter().map(|info| profile(&info.user)).collect::<Vec<_>>());
                Ok(users)
            }
            other => Err(unexpected(&command, &other)),
        }
    }

    fn user(&self, id: ProfileId) -> Result<wire::User> {
        self.users()?
            .into_iter()
            .map(|info| info.user)
            .find(|user| user.user_id == id.0)
            .ok_or_else(|| AppError::NotFound("The profile".to_owned()))
    }

    /// Runs a command that answers with the profile it changed.
    fn changed_user(&self, command: &str) -> Result<Profile> {
        let answer = self.request(command)?;
        self.took_change(command, answer)
    }

    /// The profile in such an answer. It is noted as well: whether another
    /// profile may notify is decided by the profiles as last seen.
    pub(crate) fn took_change(&self, command: &str, answer: Response) -> Result<Profile> {
        let changed = match answer {
            Response::ActiveUser { user } | Response::UserProfileUpdated { user } | Response::UserProfileNoChange { user } => {
                if user.active_user {
                    self.set_active_user(Some(user.user_id));
                }
                profile(&user)
            }
            Response::UserPrivacy { updated_user } => profile(&updated_user),
            other => return Err(unexpected(command, &other)),
        };
        self.remember_profile(&changed);
        Ok(changed)
    }
}

impl Profiles for CoreGateway {
    fn list(&self) -> Result<Vec<Profile>> {
        let users = self.users()?;
        self.set_active_user(users.iter().find(|info| info.user.active_user).map(|info| info.user.user_id));
        Ok(users.iter().map(|info| profile(&info.user)).collect())
    }

    fn create(&self, display_name: &str, full_name: &str) -> Result<Profile> {
        self.changed_user(&commands::create_active_user(&wire::Profile::named(display_name, full_name)))
    }

    fn switch(&self, profile: ProfileId, password: Option<&str>) -> Result<Profile> {
        // What was decrypted for the previous profile is not left behind.
        self.remove_decrypted_copies();
        self.changed_user(&commands::set_active_user(profile.0, password))
    }

    fn rename(&self, profile: ProfileId, display_name: &str, full_name: &str) -> Result<Profile> {
        // The whole profile is sent: picture, preferences and address stay.
        let mut changed = self.user(profile)?.profile.to_profile();
        changed.display_name = edited_name(&changed.display_name, display_name);
        changed.full_name = edited_name(&changed.full_name, full_name);
        self.changed_user(&commands::update_profile(profile.0, &changed))
    }

    fn set_muted(&self, profile: ProfileId, muted: bool) -> Result<Profile> {
        let command = if muted { commands::mute_user(profile.0) } else { commands::unmute_user(profile.0) };
        self.changed_user(&command)
    }

    fn delete(&self, profile: ProfileId, password: Option<&str>) -> Result<()> {
        // The profile's queues on the servers are deleted too, as the app does by default.
        ProfileControl::delete(self, profile, password, true)
    }
}

impl ProfileControl for CoreGateway {
    fn hide(&self, profile: ProfileId, password: &str) -> Result<Profile> {
        if password.is_empty() {
            return Err(AppError::NotAllowed("A hidden profile needs a password.".to_owned()));
        }
        self.changed_user(&commands::hide_user(profile.0, password))
    }

    fn unhide(&self, profile: ProfileId, password: &str) -> Result<Profile> {
        self.changed_user(&commands::unhide_user(profile.0, password))
    }

    fn delete(&self, profile: ProfileId, password: Option<&str>, delete_server_data: bool) -> Result<()> {
        self.perform(&commands::delete_user(profile.0, delete_server_data, password))
    }
}
