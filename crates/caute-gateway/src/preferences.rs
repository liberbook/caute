//! Feature preferences of contacts and groups, and message lifetimes.
//!
//! The core's preference objects grow with every version (7.1 added `files`,
//! `sessions`, `commands`, ...). They are therefore changed as JSON: what is
//! read is sent back with only the asked fields changed, so nothing this
//! program does not know is lost.

use serde_json::{json, Map, Value};

use caute_application::ports::{ChatLifetime, ChatPreferences, MessageLifetimes};
use caute_application::{AppError, Result};
use caute_domain::{
    Allow, ChatRef, ContactFeature, ContactFeatureState, ContactId, ContactPreferences, ContactPreferencesUpdate,
    GroupFeature, GroupFeatureState, GroupId, GroupPreferences, ProfileId,
};
use caute_wire::commands;

use crate::gateway::{addressable, CoreGateway};
use crate::map;

/// The default timer of a group that turns disappearing messages on without
/// saying for how long (a day, as in the official app).
const DEFAULT_GROUP_TIMER: u32 = 86_400;

fn contact_key(feature: ContactFeature) -> &'static str {
    match feature {
        ContactFeature::TimedMessages => "timedMessages",
        ContactFeature::FullDelete => "fullDelete",
        ContactFeature::Reactions => "reactions",
        ContactFeature::Voice => "voice",
        ContactFeature::Files => "files",
        ContactFeature::Calls => "calls",
    }
}

fn group_key(feature: GroupFeature) -> &'static str {
    match feature {
        GroupFeature::TimedMessages => "timedMessages",
        GroupFeature::DirectMessages => "directMessages",
        GroupFeature::FullDelete => "fullDelete",
        GroupFeature::Reactions => "reactions",
        GroupFeature::Voice => "voice",
        GroupFeature::Files => "files",
        GroupFeature::SimplexLinks => "simplexLinks",
        GroupFeature::Reports => "reports",
        GroupFeature::History => "history",
    }
}

fn allow(value: Option<&Value>) -> Option<Allow> {
    match value?.get("allow")?.as_str()? {
        "always" => Some(Allow::Always),
        "yes" => Some(Allow::Yes),
        "no" => Some(Allow::No),
        _ => None,
    }
}

fn allow_word(allow: Allow) -> &'static str {
    match allow {
        Allow::Always => "always",
        Allow::Yes => "yes",
        Allow::No => "no",
    }
}

fn seconds(value: Option<&Value>) -> Option<u32> {
    value.and_then(Value::as_u64).and_then(|ttl| u32::try_from(ttl).ok()).filter(|ttl| *ttl > 0)
}

/// The preferences of a direct chat, from the contact as the core describes
/// it and the profile's own defaults (`fullPreferences` of the user).
pub(crate) fn contact_preferences(contact: &Value, profile_defaults: &Value) -> ContactPreferences {
    let merged = &contact["mergedPreferences"];
    let overrides = &contact["userPreferences"];
    let features = ContactFeature::ALL
        .into_iter()
        .filter_map(|feature| {
            let key = contact_key(feature);
            // A core older than a feature does not list it.
            let state = merged.get(key)?;
            let mine = allow(overrides.get(key));
            let in_effect = allow(state["userPreference"].get("preference"));
            let my_default = allow(profile_defaults.get(key)).or(in_effect).unwrap_or(Allow::No);
            Some(ContactFeatureState {
                feature,
                mine,
                my_default,
                theirs: allow(state.get("contactPreference")).unwrap_or(Allow::No),
                enabled_for_me: state["enabled"]["forUser"].as_bool().unwrap_or(false),
                enabled_for_contact: state["enabled"]["forContact"].as_bool().unwrap_or(false),
            })
        })
        .collect();
    let timer = seconds(merged["timedMessages"]["userPreference"]["preference"].get("ttl"));
    ContactPreferences { features, timer }
}

/// The user's overrides for a contact (`userPreferences`), changed as asked.
pub(crate) fn updated_overrides(current: &Value, update: &ContactPreferencesUpdate) -> Value {
    let mut overrides = current.as_object().cloned().unwrap_or_default();
    for (feature, wanted) in &update.allow {
        let key = contact_key(*feature);
        match wanted {
            Some(wanted) => {
                let entry = overrides.entry(key).or_insert_with(|| json!({}));
                if !entry.is_object() {
                    *entry = json!({});
                }
                entry["allow"] = Value::from(allow_word(*wanted));
            }
            None => {
                overrides.remove(key);
            }
        }
    }
    match update.timer {
        Some(Some(timer)) => {
            let entry = overrides.entry("timedMessages").or_insert_with(|| json!({}));
            // Offering a timer means allowing the feature.
            if entry.get("allow").and_then(Value::as_str).is_none_or(|word| word == "no") {
                entry["allow"] = Value::from("yes");
            }
            entry["ttl"] = Value::from(timer);
        }
        Some(None) => {
            if let Some(entry) = overrides.get_mut("timedMessages").and_then(Value::as_object_mut) {
                entry.remove("ttl");
            }
        }
        None => {}
    }
    Value::Object(overrides)
}

/// The preferences of a group from its `fullGroupPreferences`.
pub(crate) fn group_preferences(full: &Value) -> GroupPreferences {
    let features = GroupFeature::ALL
        .into_iter()
        .filter_map(|feature| {
            let state = full.get(group_key(feature))?;
            Some(GroupFeatureState {
                feature,
                enabled: state["enable"].as_str() == Some("on"),
                role: state.get("role").and_then(Value::as_str).map(map::group::role).filter(|_| feature.has_role()),
            })
        })
        .collect();
    GroupPreferences { features, timer: seconds(full["timedMessages"].get("ttl")) }
}

/// A group profile with its `groupPreferences` changed as asked.
pub(crate) fn updated_group_profile(profile: &Value, wanted: &GroupPreferences) -> Value {
    let mut profile = profile.clone();
    if !profile.is_object() {
        profile = json!({});
    }
    let mut preferences: Map<String, Value> = profile["groupPreferences"].as_object().cloned().unwrap_or_default();
    for state in &wanted.features {
        let entry = preferences.entry(group_key(state.feature)).or_insert_with(|| json!({}));
        if !entry.is_object() {
            *entry = json!({});
        }
        entry["enable"] = Value::from(if state.enabled { "on" } else { "off" });
        if let Some(fields) = entry.as_object_mut() {
            match state.role.filter(|_| state.feature.has_role()) {
                Some(role) => fields.insert("role".to_owned(), Value::from(map::group::role_name(role))),
                None => fields.remove("role"),
            };
        }
    }
    let timed_on = preferences.get("timedMessages").is_some_and(|timed| timed["enable"].as_str() == Some("on"));
    if let Some(timer) = wanted.timer {
        let entry = preferences.entry("timedMessages").or_insert_with(|| json!({ "enable": "off" }));
        entry["ttl"] = Value::from(timer);
    } else if timed_on && preferences["timedMessages"].get("ttl").and_then(Value::as_u64).is_none() {
        preferences["timedMessages"]["ttl"] = Value::from(DEFAULT_GROUP_TIMER);
    }
    profile["groupPreferences"] = Value::Object(preferences);
    profile
}

impl CoreGateway {
    fn profile_defaults(&self) -> Value {
        self.value(&commands::show_active_user()).map(|mut result| result["user"]["fullPreferences"].take()).unwrap_or(Value::Null)
    }

    pub(crate) fn contact_json(&self, contact: ContactId) -> Result<Value> {
        self.value(&commands::contact_info(contact.0)).map(|mut result| result["contact"].take())
    }

    pub(crate) fn group_json(&self, group: GroupId) -> Result<Value> {
        self.value(&commands::group_info(group.0)).map(|mut result| result["groupInfo"].take())
    }
}

impl ChatPreferences for CoreGateway {
    fn contact(&self, contact: ContactId) -> Result<ContactPreferences> {
        Ok(contact_preferences(&self.contact_json(contact)?, &self.profile_defaults()))
    }

    fn set_contact(&self, contact: ContactId, update: &ContactPreferencesUpdate) -> Result<ContactPreferences> {
        let current = self.contact_json(contact)?;
        let wanted = updated_overrides(&current["userPreferences"], update);
        if wanted != current["userPreferences"] {
            let result = self.value(&commands::set_contact_prefs(contact.0, &wanted))?;
            self.announce_value(&result);
        }
        ChatPreferences::contact(self, contact)
    }

    fn group(&self, group: GroupId) -> Result<GroupPreferences> {
        Ok(group_preferences(&self.group_json(group)?["fullGroupPreferences"]))
    }

    fn set_group(&self, group: GroupId, preferences: &GroupPreferences) -> Result<GroupPreferences> {
        let current = self.group_json(group)?;
        let wanted = updated_group_profile(&current["groupProfile"], preferences);
        if wanted != current["groupProfile"] {
            let result = self.value(&commands::update_group_profile_json(group.0, &wanted))?;
            self.announce_value(&result);
        }
        ChatPreferences::group(self, group)
    }
}

/// The core's lifetime of one chat: absent follows the profile, 0 is never.
fn chat_lifetime(ttl: Option<&Value>) -> ChatLifetime {
    match ttl.and_then(Value::as_u64) {
        None => ChatLifetime::FollowProfile,
        Some(0) => ChatLifetime::Never,
        Some(seconds) => ChatLifetime::After(seconds),
    }
}

impl MessageLifetimes for CoreGateway {
    fn profile(&self, profile: ProfileId) -> Result<Option<u64>> {
        let result = self.value(&commands::get_chat_item_ttl(profile.0))?;
        Ok(result["chatItemTTL"].as_u64().filter(|seconds| *seconds > 0))
    }

    fn chat(&self, chat: ChatRef) -> Result<ChatLifetime> {
        let described = match chat {
            ChatRef::Direct(contact) => self.contact_json(contact)?,
            ChatRef::Group(group) => self.group_json(group)?,
            _ => return Err(AppError::Unsupported("A message lifetime for this kind of chat".to_owned())),
        };
        Ok(chat_lifetime(described.get("chatItemTTL")))
    }

    fn set_chat(&self, profile: ProfileId, chat: ChatRef, lifetime: ChatLifetime) -> Result<()> {
        let seconds = match lifetime {
            ChatLifetime::FollowProfile => None,
            ChatLifetime::Never => Some(0),
            ChatLifetime::After(seconds) => Some(i64::try_from(seconds).unwrap_or(i64::MAX)),
        };
        self.perform(&commands::set_chat_ttl(profile.0, addressable(chat)?, seconds))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::fixtures::fixture;
    use caute_domain::Role;

    fn result(json: &str) -> Value {
        serde_json::from_str::<Value>(json).unwrap()["result"].take()
    }

    #[test]
    fn contact_preferences_are_read_from_a_recorded_contact() {
        // Recorded after `/_set prefs` with a timer, full delete "always" and reactions "no".
        let updated = result(fixture!("response_contact_prefs_updated"));
        let defaults = json!({"timedMessages": {"allow": "yes"}, "fullDelete": {"allow": "no"}, "reactions": {"allow": "yes"},
            "voice": {"allow": "yes"}, "files": {"allow": "always"}, "calls": {"allow": "yes"}});
        let preferences = contact_preferences(&updated["toContact"], &defaults);
        assert_eq!(preferences.features.len(), ContactFeature::ALL.len());
        assert_eq!(preferences.timer, Some(3600));
        assert_eq!(preferences.disappearing_after(), Some(3600));
        let full_delete = preferences.get(ContactFeature::FullDelete).unwrap();
        assert_eq!((full_delete.mine, full_delete.my_default, full_delete.theirs), (Some(Allow::Always), Allow::No, Allow::No));
        assert!(!full_delete.enabled_for_me && full_delete.enabled_for_contact);
        let reactions = preferences.get(ContactFeature::Reactions).unwrap();
        assert_eq!((reactions.mine, reactions.enabled_for_me), (Some(Allow::No), false));
        let voice = preferences.get(ContactFeature::Voice).unwrap();
        assert_eq!((voice.mine, voice.my_answer(), voice.enabled_for_me), (None, Allow::Yes, true));
        // Before the change nothing was overridden.
        let before = contact_preferences(&updated["fromContact"], &defaults);
        assert!(before.features.iter().all(|state| state.mine.is_none()));
        assert_eq!(before.timer, None);
    }

    #[test]
    fn overrides_change_only_what_was_asked() {
        let current = json!({"timedMessages": {"allow": "yes", "ttl": 3600}, "sessions": {"allow": "no"}, "voice": {"allow": "no"}});
        let update = ContactPreferencesUpdate {
            allow: vec![(ContactFeature::Voice, None), (ContactFeature::Calls, Some(Allow::Always))],
            timer: Some(None),
        };
        assert_eq!(
            updated_overrides(&current, &update),
            json!({"timedMessages": {"allow": "yes"}, "sessions": {"allow": "no"}, "calls": {"allow": "always"}})
        );
        // A timer allows the feature, also over an earlier "no".
        let timer = ContactPreferencesUpdate { allow: Vec::new(), timer: Some(Some(60)) };
        assert_eq!(updated_overrides(&json!({}), &timer), json!({"timedMessages": {"allow": "yes", "ttl": 60}}));
        assert_eq!(
            updated_overrides(&json!({"timedMessages": {"allow": "no"}}), &timer),
            json!({"timedMessages": {"allow": "yes", "ttl": 60}})
        );
        assert_eq!(updated_overrides(&Value::Null, &ContactPreferencesUpdate::default()), json!({}));
    }

    #[test]
    fn group_preferences_are_read_and_written_back_whole() {
        let updated = result(fixture!("response_group_prefs_updated"));
        let preferences = group_preferences(&updated["toGroup"]["fullGroupPreferences"]);
        assert_eq!(preferences.features.len(), GroupFeature::ALL.len());
        assert_eq!(preferences.disappearing_after(), Some(86_400));
        assert!(preferences.allows(GroupFeature::FullDelete, Role::Member));
        assert!(!preferences.allows(GroupFeature::DirectMessages, Role::Owner));
        let voice = preferences.get(GroupFeature::Voice).unwrap();
        assert_eq!((voice.enabled, voice.role), (false, Some(Role::Admin)));

        let profile = json!({"displayName": "team", "fullName": "", "image": "data:x", "groupPreferences": {
            "history": {"enable": "on"}, "sessions": {"enable": "off"}, "voice": {"enable": "off", "role": "admin"}}});
        let wanted = GroupPreferences::default()
            .with(GroupFeature::Voice, true, None)
            .with(GroupFeature::DirectMessages, true, Some(Role::Moderator))
            .with(GroupFeature::TimedMessages, true, None);
        let changed = updated_group_profile(&profile, &wanted);
        assert_eq!(changed["image"], "data:x");
        assert_eq!(
            changed["groupPreferences"],
            json!({"history": {"enable": "on"}, "sessions": {"enable": "off"}, "voice": {"enable": "on"},
                "directMessages": {"enable": "on", "role": "moderator"}, "timedMessages": {"enable": "on", "ttl": 86_400}})
        );
        let timer = GroupPreferences { timer: Some(3600), ..GroupPreferences::default() };
        assert_eq!(updated_group_profile(&changed, &timer)["groupPreferences"]["timedMessages"], json!({"enable": "on", "ttl": 3600}));
    }

    #[test]
    fn chat_lifetimes_have_three_states() {
        assert_eq!(chat_lifetime(None), ChatLifetime::FollowProfile);
        assert_eq!(chat_lifetime(Some(&Value::Null)), ChatLifetime::FollowProfile);
        assert_eq!(chat_lifetime(Some(&json!(0))), ChatLifetime::Never);
        assert_eq!(chat_lifetime(Some(&json!(86_400))), ChatLifetime::After(86_400));
    }
}
