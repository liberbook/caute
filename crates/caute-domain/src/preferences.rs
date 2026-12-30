//! What a chat allows: the features two contacts agree on, and the features
//! a group's owners switch on for its members.

use crate::Role;

/// A side's answer to "may this feature be used in our chat?".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Allow {
    /// Yes, even when the other side does not allow it for themselves.
    Always,
    /// Yes, when the other side allows it too.
    Yes,
    No,
}

/// The features two contacts each have a say about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ContactFeature {
    /// Disappearing messages.
    TimedMessages,
    /// Deleting sent messages without a trace.
    FullDelete,
    Reactions,
    Voice,
    /// Files and media.
    Files,
    Calls,
}

impl ContactFeature {
    pub const ALL: [Self; 6] =
        [Self::TimedMessages, Self::FullDelete, Self::Reactions, Self::Voice, Self::Files, Self::Calls];

    /// The answers that make sense for this feature. Disappearing messages
    /// are agreed on or not: one side cannot have them "always".
    pub fn choices(self) -> &'static [Allow] {
        match self {
            Self::TimedMessages => &[Allow::Yes, Allow::No],
            _ => &[Allow::Always, Allow::Yes, Allow::No],
        }
    }

    pub fn accepts(self, allow: Allow) -> bool {
        self.choices().contains(&allow)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::TimedMessages => "Disappearing messages",
            Self::FullDelete => "Delete for everyone",
            Self::Reactions => "Message reactions",
            Self::Voice => "Voice messages",
            Self::Files => "Files and media",
            Self::Calls => "Audio/video calls",
        }
    }
}

/// Where one feature stands between the user and a contact.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContactFeatureState {
    pub feature: ContactFeature,
    /// What the user chose for this contact; `None` follows the profile.
    pub mine: Option<Allow>,
    /// What the user's profile says, which applies when `mine` is `None`.
    pub my_default: Allow,
    /// What the contact allows.
    pub theirs: Allow,
    /// The user may use the feature in this chat.
    pub enabled_for_me: bool,
    /// The contact may use it.
    pub enabled_for_contact: bool,
}

impl ContactFeatureState {
    /// The user's answer in effect.
    pub fn my_answer(&self) -> Allow {
        self.mine.unwrap_or(self.my_default)
    }
}

/// The preferences of a direct chat.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ContactPreferences {
    pub features: Vec<ContactFeatureState>,
    /// Seconds after which new messages disappear, as the user offers it.
    /// In effect only while both sides allow disappearing messages.
    pub timer: Option<u32>,
}

impl ContactPreferences {
    pub fn get(&self, feature: ContactFeature) -> Option<&ContactFeatureState> {
        self.features.iter().find(|state| state.feature == feature)
    }

    /// Seconds after which a message sent now disappears, when the chat's
    /// timer is in effect.
    pub fn disappearing_after(&self) -> Option<u32> {
        self.get(ContactFeature::TimedMessages).filter(|state| state.enabled_for_me).and(self.timer)
    }
}

/// Changes to the user's preferences for one contact.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ContactPreferencesUpdate {
    /// Features to change; `None` goes back to following the profile.
    pub allow: Vec<(ContactFeature, Option<Allow>)>,
    /// `Some(Some(seconds))` offers a timer for disappearing messages (and
    /// allows them), `Some(None)` takes the timer away, `None` leaves it.
    pub timer: Option<Option<u32>>,
}

impl ContactPreferencesUpdate {
    /// Why the update cannot be made, if it cannot.
    pub fn problem(&self) -> Option<String> {
        if let Some((feature, _)) = self.allow.iter().find(|(feature, allow)| allow.is_some_and(|allow| !feature.accepts(allow))) {
            return Some(format!("\"{}\" cannot be set to always.", feature.label()));
        }
        if self.timer == Some(Some(0)) {
            return Some("A disappearing-messages timer needs a time.".to_owned());
        }
        let forbids_timed = self.allow.iter().any(|(feature, allow)| *feature == ContactFeature::TimedMessages && *allow == Some(Allow::No));
        if forbids_timed && matches!(self.timer, Some(Some(_))) {
            return Some("A timer cannot be set while disappearing messages are not allowed.".to_owned());
        }
        None
    }
}

/// The features a group's owners decide about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GroupFeature {
    TimedMessages,
    /// Direct messages between members.
    DirectMessages,
    FullDelete,
    Reactions,
    Voice,
    Files,
    /// Sending SimpleX links.
    SimplexLinks,
    /// Reporting messages to moderators.
    Reports,
    /// New members see recent history.
    History,
}

impl GroupFeature {
    pub const ALL: [Self; 9] = [
        Self::TimedMessages,
        Self::DirectMessages,
        Self::FullDelete,
        Self::Reactions,
        Self::Voice,
        Self::Files,
        Self::SimplexLinks,
        Self::Reports,
        Self::History,
    ];

    /// The feature can be limited to members of a role and above.
    pub fn has_role(self) -> bool {
        matches!(self, Self::DirectMessages | Self::Voice | Self::Files | Self::SimplexLinks)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::TimedMessages => "Disappearing messages",
            Self::DirectMessages => "Direct messages",
            Self::FullDelete => "Delete for everyone",
            Self::Reactions => "Message reactions",
            Self::Voice => "Voice messages",
            Self::Files => "Files and media",
            Self::SimplexLinks => "SimpleX links",
            Self::Reports => "Member reports",
            Self::History => "Visible history",
        }
    }
}

/// One feature of a group: on or off, and for whom.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GroupFeatureState {
    pub feature: GroupFeature,
    pub enabled: bool,
    /// The lowest role that may use it; `None` is every member.
    pub role: Option<Role>,
}

/// The preferences of a group.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct GroupPreferences {
    pub features: Vec<GroupFeatureState>,
    /// Seconds after which messages disappear, while disappearing messages are on.
    pub timer: Option<u32>,
}

impl GroupPreferences {
    pub fn get(&self, feature: GroupFeature) -> Option<&GroupFeatureState> {
        self.features.iter().find(|state| state.feature == feature)
    }

    /// A member with `role` may use the feature.
    pub fn allows(&self, feature: GroupFeature, role: Role) -> bool {
        self.get(feature).is_some_and(|state| state.enabled && state.role.is_none_or(|least| role >= least))
    }

    /// Seconds after which a message sent now disappears.
    pub fn disappearing_after(&self) -> Option<u32> {
        self.get(GroupFeature::TimedMessages).filter(|state| state.enabled).and(self.timer)
    }

    /// Switches a feature; a role limit is kept only where it means something.
    #[must_use]
    pub fn with(mut self, feature: GroupFeature, enabled: bool, role: Option<Role>) -> Self {
        let role = role.filter(|_| feature.has_role());
        match self.features.iter_mut().find(|state| state.feature == feature) {
            Some(state) => (state.enabled, state.role) = (enabled, role),
            None => self.features.push(GroupFeatureState { feature, enabled, role }),
        }
        self
    }

    /// Why these preferences cannot be set, if they cannot.
    pub fn problem(&self) -> Option<String> {
        if let Some(state) = self.features.iter().find(|state| state.role.is_some() && !state.feature.has_role()) {
            return Some(format!("\"{}\" cannot be limited to a role.", state.feature.label()));
        }
        if self.timer == Some(0) {
            return Some("A disappearing-messages timer needs a time.".to_owned());
        }
        None
    }
}

/// Why a text cannot be a database passphrase, if it cannot. The classic app
/// accepts printable ASCII without spaces; anything else could not be typed
/// into it, and the same database must open in both programs.
pub fn passphrase_problem(passphrase: &str) -> Option<&'static str> {
    if passphrase.is_empty() {
        Some("The passphrase is empty.")
    } else if passphrase.chars().any(|c| !('!'..='~').contains(&c)) {
        Some("A passphrase may contain only Latin letters, digits and punctuation, without spaces.")
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn timed(mine: Option<Allow>, enabled: bool) -> ContactFeatureState {
        ContactFeatureState {
            feature: ContactFeature::TimedMessages,
            mine,
            my_default: Allow::Yes,
            theirs: Allow::Yes,
            enabled_for_me: enabled,
            enabled_for_contact: enabled,
        }
    }

    #[test]
    fn the_timer_counts_only_while_both_sides_allow_it() {
        let on = ContactPreferences { features: vec![timed(None, true)], timer: Some(3600) };
        assert_eq!(on.disappearing_after(), Some(3600));
        let refused = ContactPreferences { features: vec![timed(Some(Allow::Yes), false)], timer: Some(3600) };
        assert_eq!(refused.disappearing_after(), None);
        assert_eq!(timed(None, true).my_answer(), Allow::Yes);
        assert_eq!(timed(Some(Allow::No), false).my_answer(), Allow::No);
    }

    #[test]
    fn contact_updates_are_checked() {
        let ok = ContactPreferencesUpdate { allow: vec![(ContactFeature::Voice, Some(Allow::Always)), (ContactFeature::Calls, None)], timer: Some(Some(60)) };
        assert_eq!(ok.problem(), None);
        let always_timed = ContactPreferencesUpdate { allow: vec![(ContactFeature::TimedMessages, Some(Allow::Always))], timer: None };
        assert!(always_timed.problem().unwrap().contains("Disappearing"));
        let timer_without = ContactPreferencesUpdate { allow: vec![(ContactFeature::TimedMessages, Some(Allow::No))], timer: Some(Some(60)) };
        assert!(timer_without.problem().is_some());
        assert!(ContactPreferencesUpdate { allow: Vec::new(), timer: Some(Some(0)) }.problem().is_some());
        assert_eq!(ContactPreferencesUpdate { allow: Vec::new(), timer: Some(None) }.problem(), None);
    }

    #[test]
    fn group_features_respect_the_role_limit() {
        let preferences = GroupPreferences::default()
            .with(GroupFeature::Voice, true, Some(Role::Admin))
            .with(GroupFeature::Reactions, true, Some(Role::Owner))
            .with(GroupFeature::Files, false, None)
            .with(GroupFeature::TimedMessages, true, None);
        assert!(preferences.allows(GroupFeature::Voice, Role::Admin) && !preferences.allows(GroupFeature::Voice, Role::Member));
        // Reactions have no role limit: the one given is dropped.
        assert!(preferences.allows(GroupFeature::Reactions, Role::Observer));
        assert!(!preferences.allows(GroupFeature::Files, Role::Owner));
        assert!(!preferences.allows(GroupFeature::History, Role::Owner));
        assert_eq!(preferences.problem(), None);
        assert_eq!(preferences.disappearing_after(), None);
        let timed = GroupPreferences { timer: Some(86_400), ..preferences.clone() };
        assert_eq!(timed.disappearing_after(), Some(86_400));
        let mut odd = preferences;
        odd.features.push(GroupFeatureState { feature: GroupFeature::History, enabled: true, role: Some(Role::Admin) });
        assert!(odd.problem().unwrap().contains("Visible history"));
    }

    #[test]
    fn passphrases_must_be_typeable_in_the_classic_app() {
        assert_eq!(passphrase_problem("correct-horse_42!"), None);
        assert!(passphrase_problem("").is_some());
        assert!(passphrase_problem("two words").is_some());
        assert!(passphrase_problem("пароль").is_some());
    }
}
