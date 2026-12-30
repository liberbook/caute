//! Hiding, showing and deleting profiles, each said in so many words.
//!
//! [`super::Profiles::set_hidden`] says "hide" and "show again" with one
//! call and [`super::Profiles::delete`] cannot keep the profile's data on
//! the servers; this port has a call for each.

use caute_domain::{Profile, ProfileId};

use crate::Result;

pub trait ProfileControl: Send + Sync {
    /// Hides a visible profile behind `password`: it is then left out of
    /// the list and opened only with the password. Refused for a profile
    /// that is hidden already and for an empty password.
    fn hide(&self, profile: ProfileId, password: &str) -> Result<Profile>;
    /// Shows a hidden profile in the list again. `password` must be the one
    /// it was hidden with; refused for a profile that is not hidden.
    fn unhide(&self, profile: ProfileId, password: &str) -> Result<Profile>;
    /// Deletes a profile with its chats. With `delete_server_data` its
    /// connections on the servers are deleted too (contacts can no longer
    /// write to it); without, only what is on this device. `password` is
    /// needed for a hidden profile.
    fn delete(&self, profile: ProfileId, password: Option<&str>, delete_server_data: bool) -> Result<()>;
}
