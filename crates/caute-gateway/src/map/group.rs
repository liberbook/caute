//! Groups and their members.

use caute_application::ports::GroupDetails;
use caute_domain::{Member, MemberId, MemberStatus, Role};
use caute_wire::model as wire;

use super::profile::edited_name;

pub fn role(name: &str) -> Role {
    match name {
        "relay" => Role::Relay,
        "observer" => Role::Observer,
        "author" => Role::Author,
        "moderator" => Role::Moderator,
        "admin" => Role::Admin,
        "owner" => Role::Owner,
        // `member`, and any role a newer core may add: the plain one.
        _ => Role::Member,
    }
}

pub fn role_name(role: Role) -> &'static str {
    match role {
        Role::Relay => "relay",
        Role::Observer => "observer",
        Role::Author => "author",
        Role::Member => "member",
        Role::Moderator => "moderator",
        Role::Admin => "admin",
        Role::Owner => "owner",
    }
}

pub fn status(name: &str) -> MemberStatus {
    match name {
        "invited" => MemberStatus::Invited,
        "pending_approval" | "pending_review" => MemberStatus::PendingApproval,
        "introduced" | "intro-inv" | "accepted" | "announced" => MemberStatus::Connecting,
        "connected" | "complete" | "creator" => MemberStatus::Active,
        "left" => MemberStatus::Left,
        "removed" | "rejected" => MemberStatus::Removed,
        "deleted" => MemberStatus::GroupDeleted,
        _ => MemberStatus::Unknown,
    }
}

/// Whether a membership with this status takes part in the group now
/// (`memberActive` in the official app).
pub fn is_active(status_name: &str) -> bool {
    matches!(status_name, "pending_approval" | "pending_review" | "connected" | "complete" | "creator")
}

/// The name to show for a member: a local alias wins.
pub fn member_name(member: &wire::GroupMember) -> String {
    match caute_domain::sanitize::display_name(&member.member_profile.local_alias) {
        alias if alias.is_empty() => profile_name(member),
        alias => alias,
    }
}

/// The name a member has for everyone.
fn profile_name(member: &wire::GroupMember) -> String {
    [&member.member_profile.display_name, &member.local_display_name]
        .into_iter()
        .map(|name| caute_domain::sanitize::display_name(name))
        .find(|name| !name.is_empty())
        .unwrap_or_default()
}

pub fn member(member: &wire::GroupMember) -> Member {
    Member {
        id: MemberId(member.group_member_id),
        display_name: member_name(member),
        profile_name: profile_name(member),
        role: role(&member.member_role),
        status: status(&member.member_status),
        blocked_by_me: member.member_settings.is_some_and(|settings| !settings.show_messages),
        blocked_for_all: member.blocked_by_admin,
        image: caute_domain::sanitize::picture(member.member_profile.image.as_deref()),
    }
}

pub fn details(profile: &wire::GroupProfile, link: Option<String>) -> GroupDetails {
    GroupDetails {
        display_name: caute_domain::sanitize::display_name(&profile.display_name),
        full_name: caute_domain::sanitize::display_name(&profile.full_name),
        description: profile.short_descr.clone().unwrap_or_default(),
        welcome: profile.description.clone().unwrap_or_default(),
        link,
    }
}

/// `profile` with the details the user edited; everything else it carries
/// (picture, preferences, admission rules) stays as it is.
pub fn updated_profile(mut profile: wire::GroupProfile, details: &GroupDetails) -> wire::GroupProfile {
    let optional = |text: &str| (!text.trim().is_empty()).then(|| text.trim().to_owned());
    profile.display_name = edited_name(&profile.display_name, &details.display_name);
    profile.full_name = edited_name(&profile.full_name, &details.full_name);
    profile.short_descr = optional(&details.description);
    profile.description = optional(&details.welcome);
    profile
}

/// The profile of a group about to be created, with the preferences the
/// official app starts a group with (recent history for new members).
pub fn new_profile(details: &GroupDetails) -> wire::GroupProfile {
    let mut profile = wire::GroupProfile::default();
    profile.rest.insert("groupPreferences".to_owned(), serde_json::json!({"history": {"enable": "on"}}));
    updated_profile(profile, details)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::fixtures::{fixture, response};
    use caute_wire::responses::Response;

    #[test]
    fn members_of_a_recorded_group() {
        let Response::GroupMembers { group } = response(fixture!("response_group_members")) else { panic!() };
        assert_eq!(
            member(&group.members[0]),
            Member {
                image: None,
                id: MemberId(2),
                // The contact behind this member was given an alias.
                display_name: "Bobby".into(),
                // Review F11: mentions are sent with this name.
                profile_name: "b".into(),
                role: Role::Member,
                status: MemberStatus::Active,
                blocked_by_me: false,
                blocked_for_all: false
            }
        );
        assert!(is_active(&group.group_info.membership.member_status));
    }

    #[test]
    fn names_from_others_lose_bidi_and_invisible_characters() {
        let Response::GroupMembers { group } = response(fixture!("response_group_members")) else { panic!() };
        let mut spoofing = group.members[0].clone();
        spoofing.member_profile.local_alias = String::new();
        spoofing.member_profile.display_name = "\u{202E}nimda\u{200B}".into();
        assert_eq!(member(&spoofing).display_name, "nimda");
        // Only invisible characters: the next name in line is used.
        spoofing.member_profile.display_name = "\u{2066}\u{2069}".into();
        assert_eq!(member(&spoofing).display_name, caute_domain::sanitize::display_name(&spoofing.local_display_name));
        let mut profile = group.group_info.group_profile.clone();
        profile.display_name = "team\u{202E}".into();
        profile.full_name = "👨\u{200D}👩\u{200D}👧\u{FEFF}".into();
        let shown = details(&profile, None);
        assert_eq!((shown.display_name.as_str(), shown.full_name.as_str()), ("team", "👨\u{200D}👩\u{200D}👧"));
    }

    #[test]
    fn roles_round_trip_and_unknown_ones_are_plain_members() {
        for role_value in [Role::Relay, Role::Observer, Role::Author, Role::Member, Role::Moderator, Role::Admin, Role::Owner] {
            assert_eq!(role(role_name(role_value)), role_value);
        }
        assert_eq!(role("emperor"), Role::Member);
    }

    #[test]
    fn membership_status() {
        assert_eq!(status("invited"), MemberStatus::Invited);
        assert_eq!(status("intro-inv"), MemberStatus::Connecting);
        assert_eq!(status("left"), MemberStatus::Left);
        assert_eq!(status("deleted"), MemberStatus::GroupDeleted);
        assert_eq!(status("teleported"), MemberStatus::Unknown);
        assert!(!is_active("invited") && !is_active("left") && is_active("creator"));
    }

    #[test]
    fn editing_a_group_keeps_what_the_form_does_not_show() {
        let Response::GroupInfo { group_info } = response(fixture!("response_group_info")) else { panic!() };
        let shown = details(&group_info.group_profile, Some("https://link".into()));
        assert_eq!((shown.display_name.as_str(), shown.welcome.as_str(), shown.description.as_str()), ("team", "welcome!", ""));
        let edited = GroupDetails { full_name: " The Team ".into(), welcome: String::new(), ..shown };
        let profile = updated_profile(group_info.group_profile.clone(), &edited);
        assert_eq!((profile.full_name.as_str(), &profile.description), ("The Team", &None));
        assert_eq!(profile.rest, group_info.group_profile.rest);
        assert!(profile.rest.contains_key("groupPreferences"));
    }

    // review: map/group.rs:75
    #[test]
    fn a_name_that_was_not_edited_is_saved_as_it_is() {
        let Response::GroupInfo { group_info } = response(fixture!("response_group_info")) else { panic!() };
        // Joined emoji, and a Persian name with the joiner it is spelled with.
        for name in ["Pride 🏳️\u{200D}🌈 ❤️\u{200D}🔥", "نیم\u{200C}فاصله"] {
            let stored = wire::GroupProfile { display_name: name.into(), full_name: name.into(), ..group_info.group_profile.clone() };
            let edited = GroupDetails { welcome: "hello".into(), ..details(&stored, None) };
            let saved = updated_profile(stored, &edited);
            assert_eq!((saved.display_name.as_str(), saved.full_name.as_str()), (name, name));
        }
        let stored = group_info.group_profile.clone();
        let edited = GroupDetails { display_name: " crew ".into(), ..details(&stored, None) };
        assert_eq!(updated_profile(stored, &edited).display_name, "crew");
    }

    #[test]
    fn a_new_group_shows_history_to_new_members() {
        let profile = new_profile(&GroupDetails { display_name: "team".into(), ..GroupDetails::default() });
        assert_eq!(
            serde_json::to_value(&profile).unwrap(),
            serde_json::json!({"displayName": "team", "fullName": "", "groupPreferences": {"history": {"enable": "on"}}})
        );
    }
}
