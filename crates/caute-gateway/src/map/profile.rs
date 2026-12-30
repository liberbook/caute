//! The user's own profiles.

use caute_domain::{Profile, ProfileId};
use caute_wire::model as wire;

pub fn profile(user: &wire::User) -> Profile {
    Profile {
        id: ProfileId(user.user_id),
        display_name: caute_domain::sanitize::display_name(&user.profile.display_name),
        full_name: caute_domain::sanitize::display_name(&user.profile.full_name),
        active: user.active_user,
        hidden: user.view_pwd_hash.is_some(),
        notifications: user.show_ntfs,
        image: caute_domain::sanitize::picture(user.profile.image.as_deref()),
    }
}

/// The name to save after the user edited what [`profile`] or a group's
/// details showed. That can leave characters of the stored name out; a name
/// the user did not touch stays as it is stored.
pub fn edited_name(stored: &str, edited: &str) -> String {
    let edited = edited.trim();
    if caute_domain::sanitize::display_name(stored) == edited { stored } else { edited }.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::fixtures::{fixture, response};
    use caute_wire::responses::Response;

    #[test]
    fn hidden_and_active_profiles() {
        // Hiding a profile also mutes it.
        let Response::UsersList { users } = response(fixture!("response_users_hidden")) else { panic!() };
        let profiles: Vec<Profile> = users.iter().map(|info| profile(&info.user)).collect();
        assert_eq!(
            profiles,
            [
                Profile { image: None, id: ProfileId(1), display_name: "b".into(), full_name: String::new(), active: true, hidden: false, notifications: true },
                Profile { image: None, id: ProfileId(2), display_name: "b2".into(), full_name: "Bee Two".into(), active: false, hidden: true, notifications: false },
            ]
        );
    }
}
