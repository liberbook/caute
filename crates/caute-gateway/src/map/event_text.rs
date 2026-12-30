//! The words of an item that is not a message: something that happened.
//!
//! The core gives every item a text of its own, but for an event of a group
//! that text leaves out who it is about ("left", "connected"), and some of
//! its wordings differ from the official app's. The texts here are composed
//! from the kind of event, worded as the official app words them (the
//! English strings of `MR/base/strings.xml`, composed as `CIContent.text`,
//! `RcvGroupEvent.text`, ... of `ChatModel.kt` do). A group event caused by
//! a member starts with that member's name, as the official app shows it.
//!
//! A kind this program does not know keeps the core's own text.

use serde_json::Value;
use caute_wire::model as wire;

use super::group;

/// The full line for an item that is not a message.
pub fn event_text(item: &wire::ChatItem) -> String {
    let own = item.meta.item_text.as_str();
    let Some(text) = worded(&item.content) else {
        return own.to_owned();
    };
    match (&item.chat_dir, names_member(&item.content)) {
        (wire::CIDirection::GroupRcv { group_member }, true) => format!("{} {text}", group::member_name(group_member)),
        _ => text,
    }
}

/// Whether the event reads as something its member did ("left", "changed
/// role of bob"), so the member's name belongs in front. A change of name
/// names both itself; features and notices are about the group.
fn names_member(content: &wire::CIContent) -> bool {
    use wire::CIContent as C;
    match content {
        C::RcvGroupEvent { rcv_group_event } => match kind(rcv_group_event) {
            "memberProfileUpdated" => !name_changed(rcv_group_event),
            "newMemberPendingReview" => false,
            _ => true,
        },
        C::RcvConnEvent { .. } => true,
        _ => false,
    }
}

fn kind(event: &Value) -> &str {
    event["type"].as_str().unwrap_or_default()
}

/// A profile's name as the official app shows it: with the full name when
/// that adds something.
fn profile_name(profile: &Value) -> String {
    let clean = |key: &str| caute_domain::sanitize::display_name(profile[key].as_str().unwrap_or_default());
    let (display, full) = (clean("displayName"), clean("fullName"));
    match full {
        full if !full.is_empty() && full != display => format!("{display} ({full})"),
        _ => display,
    }
}

fn name_changed(event: &Value) -> bool {
    let (from, to) = (&event["fromProfile"], &event["toProfile"]);
    from["displayName"] != to["displayName"] || from["fullName"] != to["fullName"]
}

fn role_word(role: &Value) -> &str {
    role.as_str().unwrap_or("member")
}

fn worded(content: &wire::CIContent) -> Option<String> {
    use wire::CIContent as C;
    Some(match content {
        C::RcvGroupEvent { rcv_group_event } => rcv_group_event_text(rcv_group_event)?,
        C::SndGroupEvent { snd_group_event } => snd_group_event_text(snd_group_event)?,
        C::RcvConnEvent { rcv_conn_event } => rcv_conn_event_text(rcv_conn_event)?,
        C::SndConnEvent { snd_conn_event } => snd_conn_event_text(snd_conn_event)?,
        C::RcvDirectEvent { rcv_direct_event } => rcv_direct_event_text(rcv_direct_event)?,
        C::SndCall { status, duration } | C::RcvCall { status, duration } => call_text(status, *duration)?,
        C::RcvChatFeature { feature, enabled, param } | C::SndChatFeature { feature, enabled, param } => {
            let name = chat_feature(feature)?;
            let state = if feature == "timedMessages" { timer_text(*param) } else { enabled_text(enabled).to_owned() };
            format!("{name}: {state}")
        }
        C::RcvChatPreference { feature, allowed, param } | C::SndChatPreference { feature, allowed, param } => {
            let name = chat_feature(feature)?;
            match (allowed.as_str(), param) {
                ("no", _) => format!("cancelled {name}"),
                (_, Some(seconds)) if feature == "timedMessages" => format!("offered {name}: {}", timer_text(Some(*seconds))),
                _ => format!("offered {name}"),
            }
        }
        C::RcvGroupFeature { group_feature, preference, param, member_role }
        | C::SndGroupFeature { group_feature, preference, param, member_role } => {
            let name = group_feature_name(group_feature)?;
            let state = if group_feature == "timedMessages" {
                timer_text(*param)
            } else {
                preference["enable"].as_str().unwrap_or("off").to_owned()
            };
            // Some features can be limited to a role and up.
            let for_role = match member_role.as_deref().filter(|_| feature_has_role(group_feature)) {
                Some("owner") => " (owners)",
                Some("admin") => " (admins)",
                Some("moderator") => " (moderators)",
                Some(_) => " (all members)",
                None => "",
            };
            format!("{name}: {state}{for_role}")
        }
        C::RcvChatFeatureRejected { feature } => format!("{}: received, prohibited", chat_feature(feature)?),
        C::RcvGroupFeatureRejected { group_feature } => format!("{}: received, prohibited", group_feature_name(group_feature)?),
        C::SndDirectE2eeInfo { e2ee_info } | C::RcvDirectE2eeInfo { e2ee_info } => {
            if e2ee_info["pqEnabled"].as_bool() == Some(true) {
                "This chat is protected by quantum resistant end-to-end encryption."
            } else {
                "This chat is protected by end-to-end encryption."
            }
            .to_owned()
        }
        C::SndGroupE2eeInfo { e2ee_info } | C::RcvGroupE2eeInfo { e2ee_info } => {
            if e2ee_info["public"].as_bool() == Some(true) {
                "Messages in this channel are not end-to-end encrypted. Chat relays can see these messages."
            } else {
                "This chat is protected by end-to-end encryption."
            }
            .to_owned()
        }
        C::SndDeleted | C::RcvDeleted => "deleted".to_owned(),
        C::SndModerated | C::RcvModerated => "moderated".to_owned(),
        C::RcvBlocked => "blocked by admin".to_owned(),
        // Messages are not events; invitations, errors and unknown kinds
        // keep the core's words.
        _ => return None,
    })
}

fn rcv_group_event_text(event: &Value) -> Option<String> {
    let profile = || profile_name(&event["profile"]);
    Some(match kind(event) {
        "memberAdded" => format!("invited {}", profile()),
        "memberConnected" => "connected".to_owned(),
        "memberAccepted" => format!("accepted {}", profile()),
        "userAccepted" => "accepted you".to_owned(),
        "memberLeft" => "left".to_owned(),
        "memberRole" => format!("changed role of {} to {}", profile(), role_word(&event["role"])),
        "memberBlocked" if event["blocked"].as_bool() == Some(false) => format!("unblocked {}", profile()),
        "memberBlocked" => format!("blocked {}", profile()),
        "userRole" => format!("changed your role to {}", role_word(&event["role"])),
        "memberDeleted" => format!("removed {}", profile()),
        "userDeleted" => "removed you".to_owned(),
        "groupDeleted" => "deleted group".to_owned(),
        "groupUpdated" => "updated group profile".to_owned(),
        "invitedViaGroupLink" => "invited via your group link".to_owned(),
        "memberCreatedContact" => "requested connection".to_owned(),
        "memberProfileUpdated" => {
            let (from, to) = (&event["fromProfile"], &event["toProfile"]);
            if name_changed(event) {
                format!("member {} changed to {}", profile_name(from), profile_name(to))
            } else if from["image"] != to["image"] {
                if to["image"].is_string() { "set new profile picture" } else { "removed profile picture" }.to_owned()
            } else {
                "updated profile".to_owned()
            }
        }
        "newMemberPendingReview" => "New member wants to join the group.".to_owned(),
        _ => return None,
    })
}

fn snd_group_event_text(event: &Value) -> Option<String> {
    let profile = || profile_name(&event["profile"]);
    Some(match kind(event) {
        "memberRole" => format!("you changed role of {} to {}", profile(), role_word(&event["role"])),
        "userRole" => format!("you changed role for yourself to {}", role_word(&event["role"])),
        "memberBlocked" if event["blocked"].as_bool() == Some(false) => format!("you unblocked {}", profile()),
        "memberBlocked" => format!("you blocked {}", profile()),
        "memberDeleted" => format!("you removed {}", profile()),
        "userLeft" => "you left".to_owned(),
        "groupUpdated" => "group profile updated".to_owned(),
        "memberAccepted" => "you accepted this member".to_owned(),
        "userPendingReview" => "Please wait for group moderators to review your request to join the group.".to_owned(),
        _ => return None,
    })
}

fn ratchet_text(state: &Value) -> Option<&'static str> {
    Some(match state.as_str()? {
        "ok" => "encryption ok",
        "allowed" => "encryption re-negotiation allowed",
        "required" => "encryption re-negotiation required",
        "started" => "agreeing encryption…",
        "agreed" => "encryption agreed",
        _ => return None,
    })
}

fn pq_text(enabled: &Value) -> String {
    if enabled.as_bool() == Some(true) { "quantum resistant e2e encryption" } else { "standard end-to-end encryption" }.to_owned()
}

fn rcv_conn_event_text(event: &Value) -> Option<String> {
    Some(match kind(event) {
        "switchQueue" if event["phase"] == "completed" => "changed address for you".to_owned(),
        "switchQueue" => "changing address…".to_owned(),
        "ratchetSync" => ratchet_text(&event["syncStatus"])?.to_owned(),
        "verificationCodeReset" => "security code changed".to_owned(),
        "pqEnabled" => pq_text(&event["enabled"]),
        _ => return None,
    })
}

fn snd_conn_event_text(event: &Value) -> Option<String> {
    // In a group the event says which member's connection it is about.
    let member = event["member"]["profile"].is_object().then(|| profile_name(&event["member"]["profile"]));
    Some(match (kind(event), member) {
        ("switchQueue", Some(member)) if event["phase"] == "completed" => format!("you changed address for {member}"),
        ("switchQueue", Some(member)) => format!("changing address for {member}…"),
        ("switchQueue", None) if event["phase"] == "completed" => "you changed address".to_owned(),
        ("switchQueue", None) => "changing address…".to_owned(),
        ("ratchetSync", Some(member)) => match event["syncStatus"].as_str()? {
            "ok" => format!("encryption ok for {member}"),
            "allowed" => format!("encryption re-negotiation allowed for {member}"),
            "required" => format!("encryption re-negotiation required for {member}"),
            "started" => format!("agreeing encryption for {member}…"),
            "agreed" => format!("encryption agreed for {member}"),
            _ => return None,
        },
        ("ratchetSync", None) => ratchet_text(&event["syncStatus"])?.to_owned(),
        ("pqEnabled", _) => pq_text(&event["enabled"]),
        _ => return None,
    })
}

fn rcv_direct_event_text(event: &Value) -> Option<String> {
    Some(match kind(event) {
        "contactDeleted" => "deleted contact".to_owned(),
        "profileUpdated" => {
            let (from, to) = (&event["fromProfile"], &event["toProfile"]);
            if name_changed(event) {
                format!("contact {} changed to {}", profile_name(from), profile_name(to))
            } else if from["image"] != to["image"] {
                if to["image"].is_string() { "set new profile picture" } else { "removed profile picture" }.to_owned()
            } else if from["contactLink"] != to["contactLink"] {
                if to["contactLink"].is_string() { "set new contact address" } else { "removed contact address" }.to_owned()
            } else {
                "updated profile".to_owned()
            }
        }
        "groupInvLinkReceived" => format!("requested connection from group {}", event["groupProfile"]["displayName"].as_str().unwrap_or_default()),
        _ => return None,
    })
}

fn call_text(status: &str, duration: i64) -> Option<String> {
    Some(match status {
        "pending" => "calling…".to_owned(),
        "missed" => "missed call".to_owned(),
        "rejected" => "rejected call".to_owned(),
        "accepted" => "accepted call".to_owned(),
        "negotiated" => "connecting call…".to_owned(),
        "progress" => "call in progress".to_owned(),
        "ended" => {
            let (minutes, seconds) = (duration.max(0) / 60, duration.max(0) % 60);
            if minutes < 60 {
                format!("call ended {minutes:02}:{seconds:02}")
            } else {
                format!("call ended {:02}:{:02}:{seconds:02}", minutes / 60, minutes % 60)
            }
        }
        "error" => "call error".to_owned(),
        _ => return None,
    })
}

fn chat_feature(feature: &str) -> Option<&'static str> {
    Some(match feature {
        "timedMessages" => "Disappearing messages",
        "fullDelete" => "Delete for everyone",
        "reactions" => "Message reactions",
        "voice" => "Voice messages",
        "files" => "Files and media",
        "calls" => "Audio/video calls",
        _ => return None,
    })
}

fn group_feature_name(feature: &str) -> Option<&'static str> {
    Some(match feature {
        "directMessages" => "Direct messages",
        "simplexLinks" => "SimpleX links",
        "reports" => "Member reports",
        "history" => "Visible history",
        "support" => "Chat with admins",
        other => chat_feature(other).filter(|_| other != "calls")?,
    })
}

fn feature_has_role(feature: &str) -> bool {
    matches!(feature, "directMessages" | "voice" | "files" | "simplexLinks")
}

fn enabled_text(enabled: &Value) -> &'static str {
    match (enabled["forUser"].as_bool().unwrap_or(false), enabled["forContact"].as_bool().unwrap_or(false)) {
        (true, true) => "enabled",
        (true, false) => "enabled for you",
        (false, true) => "enabled for contact",
        (false, false) => "off",
    }
}

/// A timer in the largest unit that divides it: "1 day", "2 weeks", "90 sec".
fn timer_text(seconds: Option<i64>) -> String {
    let Some(seconds) = seconds else {
        return "off".to_owned();
    };
    const UNITS: [(i64, &str, &str); 5] = [
        (30 * 86_400, "month", "months"),
        (7 * 86_400, "week", "weeks"),
        (86_400, "day", "days"),
        (3_600, "hour", "hours"),
        (60, "min", "min"),
    ];
    for (size, one, many) in UNITS {
        if seconds >= size && seconds % size == 0 {
            let count = seconds / size;
            return format!("{count} {}", if count == 1 { one } else { many });
        }
    }
    format!("{seconds} sec")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// An item of a group caused by the member `bob`, or by the user.
    fn item(received: bool, content: Value) -> wire::ChatItem {
        let dir = if received {
            json!({"type": "groupRcv", "groupMember": {"groupMemberId": 4, "groupId": 1, "memberRole": "member",
                "memberStatus": "connected", "localDisplayName": "bob", "memberProfile": {"displayName": "bob", "fullName": ""}}})
        } else {
            json!({"type": "groupSnd"})
        };
        serde_json::from_value(json!({
            "chatDir": dir,
            "meta": {"itemId": 1, "itemTs": "2026-12-21T10:00:00Z", "itemText": "the core's own words", "itemStatus": {"type": "rcvRead"},
                "createdAt": "2026-12-21T10:00:00Z", "updatedAt": "2026-12-21T10:00:00Z"},
            "content": content,
        }))
        .unwrap()
    }

    fn rcv(event: Value) -> String {
        event_text(&item(true, json!({"type": "rcvGroupEvent", "rcvGroupEvent": event})))
    }

    fn snd(event: Value) -> String {
        event_text(&item(false, json!({"type": "sndGroupEvent", "sndGroupEvent": event})))
    }

    fn carol() -> Value {
        json!({"displayName": "carol", "fullName": "Carol C"})
    }

    #[test]
    fn a_members_group_event_starts_with_the_member() {
        assert_eq!(rcv(json!({"type": "memberConnected"})), "bob connected");
        assert_eq!(rcv(json!({"type": "memberLeft"})), "bob left");
        assert_eq!(rcv(json!({"type": "memberAdded", "groupMemberId": 5, "profile": carol()})), "bob invited carol (Carol C)");
        assert_eq!(rcv(json!({"type": "memberRole", "profile": carol(), "role": "admin"})), "bob changed role of carol (Carol C) to admin");
        assert_eq!(rcv(json!({"type": "userRole", "role": "observer"})), "bob changed your role to observer");
        assert_eq!(rcv(json!({"type": "memberBlocked", "profile": carol(), "blocked": true})), "bob blocked carol (Carol C)");
        assert_eq!(rcv(json!({"type": "memberBlocked", "profile": carol(), "blocked": false})), "bob unblocked carol (Carol C)");
        assert_eq!(rcv(json!({"type": "memberDeleted", "profile": carol()})), "bob removed carol (Carol C)");
        assert_eq!(rcv(json!({"type": "userDeleted"})), "bob removed you");
        assert_eq!(rcv(json!({"type": "groupDeleted"})), "bob deleted group");
        assert_eq!(rcv(json!({"type": "groupUpdated", "groupProfile": {}})), "bob updated group profile");
        assert_eq!(rcv(json!({"type": "invitedViaGroupLink"})), "bob invited via your group link");
        assert_eq!(rcv(json!({"type": "memberCreatedContact"})), "bob requested connection");
        assert_eq!(rcv(json!({"type": "userAccepted"})), "bob accepted you");
    }

    #[test]
    fn a_change_of_name_names_both_and_a_notice_stands_alone() {
        let renamed = json!({"type": "memberProfileUpdated", "fromProfile": {"displayName": "bob", "fullName": ""}, "toProfile": {"displayName": "robert", "fullName": ""}});
        assert_eq!(rcv(renamed), "member bob changed to robert");
        let picture = json!({"type": "memberProfileUpdated", "fromProfile": {"displayName": "bob", "fullName": ""}, "toProfile": {"displayName": "bob", "fullName": "", "image": "data:"}});
        assert_eq!(rcv(picture), "bob set new profile picture");
        assert_eq!(rcv(json!({"type": "newMemberPendingReview"})), "New member wants to join the group.");
    }

    #[test]
    fn the_users_own_group_events_say_you() {
        assert_eq!(snd(json!({"type": "userLeft"})), "you left");
        assert_eq!(snd(json!({"type": "memberRole", "profile": carol(), "role": "moderator"})), "you changed role of carol (Carol C) to moderator");
        assert_eq!(snd(json!({"type": "memberDeleted", "profile": {"displayName": "dan", "fullName": ""}})), "you removed dan");
        assert_eq!(snd(json!({"type": "groupUpdated", "groupProfile": {}})), "group profile updated");
        assert_eq!(snd(json!({"type": "memberBlocked", "profile": {"displayName": "dan", "fullName": "dan"}, "blocked": true})), "you blocked dan");
    }

    #[test]
    fn connection_and_direct_events() {
        let conn = |received: bool, event: Value| {
            let content = if received { json!({"type": "rcvConnEvent", "rcvConnEvent": event}) } else { json!({"type": "sndConnEvent", "sndConnEvent": event}) };
            event_text(&item(received, content))
        };
        assert_eq!(conn(true, json!({"type": "switchQueue", "phase": "completed"})), "bob changed address for you");
        assert_eq!(conn(true, json!({"type": "switchQueue", "phase": "started"})), "bob changing address…");
        assert_eq!(conn(true, json!({"type": "verificationCodeReset"})), "bob security code changed");
        assert_eq!(conn(true, json!({"type": "pqEnabled", "enabled": true})), "bob quantum resistant e2e encryption");
        assert_eq!(conn(false, json!({"type": "switchQueue", "phase": "completed"})), "you changed address");
        assert_eq!(conn(false, json!({"type": "switchQueue", "phase": "completed", "member": {"profile": carol()}})), "you changed address for carol (Carol C)");
        assert_eq!(conn(false, json!({"type": "ratchetSync", "syncStatus": "agreed", "member": {"profile": carol()}})), "encryption agreed for carol (Carol C)");
        assert_eq!(conn(false, json!({"type": "ratchetSync", "syncStatus": "started"})), "agreeing encryption…");
        assert_eq!(rcv_direct_event_text(&json!({"type": "contactDeleted"})).as_deref(), Some("deleted contact"));
        let renamed = json!({"type": "profileUpdated", "fromProfile": {"displayName": "bob", "fullName": ""}, "toProfile": {"displayName": "rob", "fullName": ""}});
        assert_eq!(rcv_direct_event_text(&renamed).as_deref(), Some("contact bob changed to rob"));
    }

    #[test]
    fn features_calls_and_encryption_notices_are_worded_as_the_official_app_does() {
        let text = |content: Value| event_text(&item(true, content));
        // No member in front: these are about the chat.
        assert_eq!(text(json!({"type": "rcvChatFeature", "feature": "fullDelete", "enabled": {"forUser": false, "forContact": false}})), "Delete for everyone: off");
        assert_eq!(text(json!({"type": "rcvChatFeature", "feature": "voice", "enabled": {"forUser": true, "forContact": true}})), "Voice messages: enabled");
        assert_eq!(text(json!({"type": "sndChatFeature", "feature": "calls", "enabled": {"forUser": true, "forContact": false}})), "Audio/video calls: enabled for you");
        assert_eq!(text(json!({"type": "rcvChatFeature", "feature": "timedMessages", "enabled": {"forUser": true, "forContact": true}, "param": 86400})), "Disappearing messages: 1 day");
        assert_eq!(text(json!({"type": "rcvChatFeature", "feature": "timedMessages", "enabled": {"forUser": false, "forContact": false}})), "Disappearing messages: off");
        assert_eq!(text(json!({"type": "rcvChatPreference", "feature": "voice", "allowed": "yes"})), "offered Voice messages");
        assert_eq!(text(json!({"type": "sndChatPreference", "feature": "timedMessages", "allowed": "yes", "param": 3600})), "offered Disappearing messages: 1 hour");
        assert_eq!(text(json!({"type": "rcvChatPreference", "feature": "reactions", "allowed": "no"})), "cancelled Message reactions");
        assert_eq!(text(json!({"type": "rcvGroupFeature", "groupFeature": "support", "preference": {"enable": "on"}})), "Chat with admins: on");
        assert_eq!(text(json!({"type": "sndGroupFeature", "groupFeature": "files", "preference": {"enable": "on"}, "memberRole_": "admin"})), "Files and media: on (admins)");
        assert_eq!(text(json!({"type": "rcvGroupFeature", "groupFeature": "timedMessages", "preference": {"enable": "on"}, "param": 1209600})), "Disappearing messages: 2 weeks");
        assert_eq!(text(json!({"type": "rcvGroupFeatureRejected", "groupFeature": "voice"})), "Voice messages: received, prohibited");
        assert_eq!(text(json!({"type": "rcvCall", "status": "missed", "duration": 0})), "missed call");
        assert_eq!(text(json!({"type": "sndCall", "status": "ended", "duration": 75})), "call ended 01:15");
        assert_eq!(text(json!({"type": "rcvDirectE2EEInfo", "e2eeInfo": {"pqEnabled": true}})), "This chat is protected by quantum resistant end-to-end encryption.");
        assert_eq!(text(json!({"type": "rcvGroupE2EEInfo", "e2eeInfo": {"pqEnabled": false}})), "This chat is protected by end-to-end encryption.");
    }

    #[test]
    fn what_is_not_known_keeps_the_cores_words() {
        assert_eq!(rcv(json!({"type": "somethingNew"})), "the core's own words");
        let text = |content: Value| event_text(&item(true, content));
        assert_eq!(text(json!({"type": "rcvGroupFeature", "groupFeature": "holograms", "preference": {"enable": "on"}})), "the core's own words");
        assert_eq!(text(json!({"type": "aKindFromTheFuture"})), "the core's own words");
        assert_eq!(timer_text(Some(90)), "90 sec");
        assert_eq!(timer_text(Some(2_592_000)), "1 month");
    }
}
