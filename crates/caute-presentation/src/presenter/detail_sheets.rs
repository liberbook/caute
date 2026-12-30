//! The lines of the newer sheets: preferences, members, reactions, link
//! previews and the settings.

use caute_application::ports::{ConditionsAcceptance, PrivacyChange, ServerKind};
use caute_application::state::{AppState, Phase};
use caute_domain::{Allow, ChatKind, ChatRef, ContactFeature, Role, Timestamp};

use super::settings::{
    allow_name, fallback_name, host_mode_name, kind_name, lifetime_name, long_span, routing_name, session_name,
};
use super::sheets::role_name;
use crate::chat_list::title;
use crate::format::{date_time, duration_label, size_label, ClockInfo};
use crate::intent::{Intent, SettingsIntent as S, SettingsPage};
use crate::modal::{Sheet, SheetKind, SheetLine};

const LOADING: &str = "Loading…";

fn loading(lines: &mut Vec<SheetLine>) {
    lines.push(SheetLine::Text(LOADING.to_owned()));
}

fn setting(intent: S) -> Intent {
    Intent::Settings(intent)
}

fn when(at: &Timestamp, clock: &ClockInfo) -> String {
    date_time(at, clock).unwrap_or_else(|| at.0.clone())
}

/// The lines of a sheet of this file; `None` for the older kinds.
pub(crate) fn lines(sheet: &Sheet, state: &AppState, clock: &ClockInfo) -> Option<(String, Vec<SheetLine>)> {
    let mut lines = Vec::new();
    let title = match &sheet.kind {
        SheetKind::Spelling { on, overview } => {
            lines = crate::spelling::settings_lines(*on, overview.as_ref());
            "Spelling".to_owned()
        }
        SheetKind::Scripts { listing } => {
            lines = crate::scripts::folder_lines(listing);
            "Scripts".to_owned()
        }
        SheetKind::ContactPreferences { contact, preferences, lifetime } => {
            let chat = ChatRef::Direct(*contact);
            match preferences {
                None => loading(&mut lines),
                Some(preferences) => {
                    lines.push(SheetLine::Text(
                        "A feature works when both sides allow it; \"always\" allows it for your contact whatever they chose.".to_owned(),
                    ));
                    for feature in &preferences.features {
                        let mine = match feature.mine {
                            Some(allow) => allow_name(allow).to_owned(),
                            None => format!("default ({})", allow_name(feature.my_default)),
                        };
                        let state = match (feature.enabled_for_me, feature.enabled_for_contact) {
                            (true, true) => "on",
                            (true, false) => "on for you only",
                            (false, true) => "on for your contact only",
                            (false, false) => "off",
                        };
                        let hint = format!("you: {mine} · contact: {} · {state}", allow_name(feature.theirs));
                        lines.push(SheetLine::hinted(format!("{}…", feature.feature.label()), hint, Intent::ShowContactFeatureMenu(*contact, feature.feature)));
                    }
                    let timed_on = preferences.get(ContactFeature::TimedMessages).is_some_and(|f| f.mine != Some(Allow::No));
                    lines.push(SheetLine::Header("Disappearing messages".to_owned()));
                    let timer = preferences.timer.map_or_else(|| "off".to_owned(), duration_label);
                    if timed_on {
                        lines.push(SheetLine::hinted("Messages disappear after…", timer, Intent::ShowChatTimerMenu(chat)));
                    } else {
                        lines.push(SheetLine::fact("Timer", "not allowed by you"));
                    }
                }
            }
            lines.push(SheetLine::Header("On this device".to_owned()));
            let kept = lifetime.map_or_else(|| LOADING.to_owned(), lifetime_name);
            lines.push(SheetLine::hinted("Keep messages…", kept, Intent::ShowChatLifetimeMenu(chat)));
            format!("Preferences: {}", state.chat(chat).map(title).unwrap_or_default())
        }
        SheetKind::GroupPreferences { group, preferences, lifetime } => {
            let chat = ChatRef::Group(*group);
            let owner = matches!(state.chat(chat).map(|c| &c.kind), Some(ChatKind::Group { my_role: Role::Owner, member: true, .. }));
            match preferences {
                None => loading(&mut lines),
                Some(preferences) => {
                    if !owner {
                        lines.push(SheetLine::Text("Only the owners of the group can change these.".to_owned()));
                    }
                    for feature in &preferences.features {
                        let label = feature.feature.label().to_owned();
                        if owner {
                            lines.push(SheetLine::Toggle { label, on: feature.enabled, intent: Intent::SetGroupFeature(*group, feature.feature, !feature.enabled) });
                        } else {
                            lines.push(SheetLine::fact(&label, if feature.enabled { "on" } else { "off" }));
                        }
                        if feature.feature.has_role() && feature.enabled {
                            let who = feature.role.map_or_else(|| "all members".to_owned(), |role| format!("{}s and above", role_name(role)));
                            if owner {
                                lines.push(SheetLine::hinted("    who may…", who, Intent::ShowGroupFeatureRoleMenu(*group, feature.feature)));
                            } else {
                                lines.push(SheetLine::fact("    who may", who));
                            }
                        }
                    }
                    lines.push(SheetLine::Header("Disappearing messages".to_owned()));
                    let timer = preferences.disappearing_after().map_or_else(|| "off".to_owned(), duration_label);
                    if owner {
                        lines.push(SheetLine::hinted("Messages disappear after…", timer, Intent::ShowChatTimerMenu(chat)));
                    } else {
                        lines.push(SheetLine::fact("Timer", timer));
                    }
                }
            }
            lines.push(SheetLine::Header("On this device".to_owned()));
            let kept = lifetime.map_or_else(|| LOADING.to_owned(), lifetime_name);
            lines.push(SheetLine::hinted("Keep messages…", kept, Intent::ShowChatLifetimeMenu(chat)));
            format!("Preferences: {}", state.chat(chat).map(title).unwrap_or_default())
        }
        SheetKind::Reactors { reactions, .. } => {
            match reactions {
                None => loading(&mut lines),
                Some(reactions) => {
                    for (emoji, names) in reactions {
                        lines.push(SheetLine::Header(format!("{emoji}  {}", names.len())));
                        for name in names {
                            lines.push(SheetLine::Text(name.clone()));
                        }
                    }
                    if reactions.is_empty() {
                        lines.push(SheetLine::Text("Nobody reacted.".to_owned()));
                    }
                }
            }
            "Reactions".to_owned()
        }
        SheetKind::MemberInfo { group, member, details, code } => match details {
            None => {
                loading(&mut lines);
                "Member".to_owned()
            }
            Some(details) => {
                let found = &details.member;
                lines.push(SheetLine::fact("Name", found.display_name.clone()));
                if !details.full_name.is_empty() {
                    lines.push(SheetLine::fact("Full name", details.full_name.clone()));
                }
                lines.push(SheetLine::fact("Role", role_name(found.role)));
                let mut marks = Vec::new();
                if found.blocked_for_all {
                    marks.push("blocked for all");
                }
                if found.blocked_by_me {
                    marks.push("blocked by you");
                }
                if !marks.is_empty() {
                    lines.push(SheetLine::fact("Blocked", marks.join(", ")));
                }
                let label = if details.contact.is_some() { "Open the direct chat" } else { "Write to this member…" };
                lines.push(SheetLine::action(label, Intent::MessageMember(*group, *member)));
                lines.push(if found.blocked_by_me {
                    SheetLine::action("Unblock for me", Intent::BlockMemberForMe(*group, *member, false))
                } else {
                    SheetLine::hinted("Block for me", "hides their messages for you only", Intent::BlockMemberForMe(*group, *member, true))
                });
                lines.push(SheetLine::action("Role, block for all, remove…", Intent::ShowMemberMenu(*group, *member)));
                lines.push(SheetLine::Header("Security code".to_owned()));
                lines.push(SheetLine::fact("Verified", if details.verified { "yes" } else { "no" }));
                match code.as_deref().filter(|code| !code.is_empty()) {
                    Some(code) => {
                        lines.push(SheetLine::Text(code.to_owned()));
                        lines.push(SheetLine::action("Copy the code", Intent::CopyText(code.to_owned())));
                        lines.push(SheetLine::action("Mark verified: type or paste the code they see…", Intent::ShowVerifyMemberForm(*group, *member)));
                    }
                    None => lines.push(SheetLine::Text("There is no security code: you are not connected to this member directly.".to_owned())),
                }
                if details.verified {
                    lines.push(SheetLine::action("Clear verification", Intent::VerifyMember(*group, *member, None)));
                }
                if !details.facts.is_empty() {
                    lines.push(SheetLine::Header("Connection".to_owned()));
                    for (label, value) in &details.facts {
                        lines.push(SheetLine::fact(label, when(&Timestamp(value.clone()), clock)));
                    }
                }
                found.display_name.clone()
            }
        },
        SheetKind::LinkPreview { chat, preview, message } => {
            let what = if preview.group && !preview.business { "Join" } else { "Connect" };
            lines.push(SheetLine::fact("Name", preview.name.clone()));
            if !preview.full_name.is_empty() {
                lines.push(SheetLine::fact("Full name", preview.full_name.clone()));
            }
            if !preview.description.is_empty() {
                lines.push(SheetLine::fact("About", preview.description.clone()));
            }
            if let Some(members) = preview.members {
                lines.push(SheetLine::fact("Members", members.to_string()));
            }
            if let Some(welcome) = preview.welcome.as_ref().filter(|text| !text.is_empty()) {
                lines.push(SheetLine::fact("Their greeting", welcome.clone()));
            }
            if preview.image.is_some() {
                lines.push(SheetLine::fact("Picture", "yes"));
            }
            lines.push(SheetLine::Text("Nothing was sent yet. They learn about you only when you connect.".to_owned()));
            if !preview.group {
                let hint = if message.trim().is_empty() { "none".to_owned() } else { message.clone() };
                lines.push(SheetLine::hinted("First message…", hint, Intent::ShowFirstMessageForm(*chat)));
            }
            lines.push(SheetLine::action(format!("{what} with your profile"), Intent::ConnectPrepared { chat: *chat, incognito: false }));
            lines.push(SheetLine::action(format!("{what} incognito"), Intent::ConnectPrepared { chat: *chat, incognito: true }));
            lines.push(SheetLine::danger(
                "Delete this chat…",
                Intent::ConfirmRemoveChat(*chat, caute_application::usecases::chats::Removal::Delete),
            ));
            format!("{what}: {}", preview.name)
        }
        SheetKind::GroupLink { group, link } => {
            match link {
                None => loading(&mut lines),
                Some(None) => {
                    lines.push(SheetLine::Text("This group has no link.".to_owned()));
                    lines.push(SheetLine::action("Create a group link…", Intent::CreateGroupLink(*group)));
                }
                Some(Some(link)) => {
                    lines.push(SheetLine::fact("Link", link.link.clone()));
                    lines.push(SheetLine::action("Copy the group link", Intent::CopyText(link.link.clone())));
                    lines.push(SheetLine::hinted("People who join are…", role_name(link.role), Intent::ShowGroupLinkRoleMenu(*group)));
                    lines.push(SheetLine::danger("Delete the group link…", Intent::ConfirmDeleteGroupLink(*group)));
                }
            }
            "Group link".to_owned()
        }
        SheetKind::Network { settings } => {
            match settings {
                None => loading(&mut lines),
                Some(settings) => {
                    lines.push(SheetLine::Header("Proxy".to_owned()));
                    let proxy = settings.socks_proxy.clone().unwrap_or_else(|| "none".to_owned());
                    lines.push(SheetLine::hinted("SOCKS proxy…", proxy, setting(S::ShowProxyForm)));
                    lines.push(SheetLine::hinted("Server addresses…", host_mode_name(settings.host_mode), setting(S::ShowHostModeMenu)));
                    lines.push(SheetLine::Toggle {
                        label: "Refuse servers without the wanted kind of address".to_owned(),
                        on: settings.required_host_mode,
                        intent: setting(S::SetRequiredHostMode(!settings.required_host_mode)),
                    });
                    lines.push(SheetLine::Header("Private message routing".to_owned()));
                    lines.push(SheetLine::Text("Protects your IP address from the servers of your contacts.".to_owned()));
                    lines.push(SheetLine::hinted("Use private routing…", routing_name(settings.private_routing), setting(S::ShowPrivateRoutingMenu)));
                    lines.push(SheetLine::hinted("Otherwise…", fallback_name(settings.routing_fallback), setting(S::ShowRoutingFallbackMenu)));
                    lines.push(SheetLine::Header("Connections".to_owned()));
                    lines.push(SheetLine::hinted("Transport isolation…", session_name(settings.session_mode), setting(S::ShowSessionModeMenu)));
                    let timeouts = format!(
                        "connect {}s · response {}s · ping {}s × {}",
                        settings.connect_timeout.0.as_secs(),
                        settings.response_timeout.0.as_secs(),
                        settings.ping_interval.as_secs(),
                        settings.ping_count
                    );
                    lines.push(SheetLine::hinted("Timeouts…", timeouts, setting(S::ShowTimeoutsForm)));
                    lines.push(SheetLine::action("Reconnect to all servers", setting(S::Reconnect)));
                    lines.push(SheetLine::action("Statistics…", setting(S::Show(SettingsPage::NetworkStatistics))));
                    lines.push(SheetLine::Text(
                        "Changes are kept in this program's own settings; the classic app keeps its own.".to_owned(),
                    ));
                }
            }
            "Network".to_owned()
        }
        SheetKind::NetworkStatistics { statistics } => {
            match statistics {
                None => loading(&mut lines),
                Some(statistics) => {
                    lines.push(SheetLine::fact("Since", when(&statistics.since, clock)));
                    lines.push(SheetLine::fact(
                        "Subscriptions",
                        format!("{} active, {} pending", statistics.subscriptions_active, statistics.subscriptions_pending),
                    ));
                    for kind in [ServerKind::Messages, ServerKind::Files] {
                        let of_kind: Vec<_> = statistics.servers.iter().filter(|server| server.kind == kind).collect();
                        if of_kind.is_empty() {
                            continue;
                        }
                        lines.push(SheetLine::Header(match kind {
                            ServerKind::Messages => "Message servers (SMP)".to_owned(),
                            ServerKind::Files => "File servers (XFTP)".to_owned(),
                        }));
                        for server in of_kind {
                            let mut value = format!("sent {} · received {}", server.sent, server.received);
                            if server.errors > 0 {
                                value.push_str(&format!(" · {} errors", server.errors));
                            }
                            if kind == ServerKind::Messages {
                                value.push_str(&format!(" · {} connected, {} connecting", server.connected, server.connecting));
                            }
                            if !server.current {
                                value.push_str(" · no longer in use");
                            }
                            lines.push(SheetLine::fact(server.address_parts().host(), value));
                        }
                    }
                    lines.push(SheetLine::action("Reset the statistics", setting(S::ResetStatistics)));
                }
            }
            "Network statistics".to_owned()
        }
        SheetKind::Servers { operators, servers, .. } => {
            match (operators, servers) {
                (Some(operators), Some(servers)) => {
                    lines.push(SheetLine::Header("Operators".to_owned()));
                    for operator in operators {
                        lines.push(SheetLine::Toggle {
                            label: format!("{} ({})", operator.name, operator.domains.join(", ")),
                            on: operator.enabled,
                            intent: setting(S::SetOperatorEnabled(operator.id, !operator.enabled)),
                        });
                        let accepted = match &operator.conditions {
                            ConditionsAcceptance::Accepted { at: Some(at) } => format!("accepted on {}", when(at, clock)),
                            ConditionsAcceptance::Accepted { at: None } => "accepted".to_owned(),
                            ConditionsAcceptance::Required { deadline: Some(deadline) } => format!("to be accepted by {}", when(deadline, clock)),
                            ConditionsAcceptance::Required { deadline: None } => "not accepted yet".to_owned(),
                        };
                        lines.push(SheetLine::fact("    conditions of use", accepted));
                    }
                    let waiting = operators.iter().any(|o| matches!(o.conditions, ConditionsAcceptance::Required { .. }));
                    lines.push(SheetLine::action("Read the conditions of use…", setting(S::Show(SettingsPage::Conditions))));
                    if waiting {
                        lines.push(SheetLine::action("Accept the conditions for the operators above", setting(S::AcceptConditions)));
                    }
                    for kind in [ServerKind::Messages, ServerKind::Files] {
                        lines.push(SheetLine::Header(match kind {
                            ServerKind::Messages => "Message servers (SMP)".to_owned(),
                            ServerKind::Files => "File servers (XFTP)".to_owned(),
                        }));
                        for (index, server) in servers.iter().enumerate().filter(|(_, server)| server.kind == kind) {
                            let parts = server.address_parts();
                            let mut hint = vec![if server.preset { "preset" } else { "yours" }];
                            hint.push(if server.enabled { "in use" } else { "not used" });
                            if parts.onion_host().is_some_and(|onion| onion != parts.host()) {
                                hint.push("also .onion");
                            }
                            match server.tested {
                                Some(true) => hint.push("test passed"),
                                Some(false) => hint.push("test FAILED"),
                                None => {}
                            }
                            lines.push(SheetLine::hinted(parts.host(), hint.join(" · "), setting(S::ShowServerMenu(index))));
                        }
                        lines.push(SheetLine::action(format!("Add a {}…", kind_name(kind)), setting(S::ShowAddServer(kind))));
                    }
                }
                _ => loading(&mut lines),
            }
            "Servers and operators".to_owned()
        }
        SheetKind::Conditions { conditions } => {
            match conditions {
                None => loading(&mut lines),
                Some(conditions) => {
                    lines.push(SheetLine::fact(
                        "Accepted",
                        match conditions.accepted_id {
                            Some(id) if id == conditions.id => "this version",
                            Some(_) => "an earlier version",
                            None => "not yet",
                        },
                    ));
                    lines.extend(conditions.text.split("\n\n").filter(|part| !part.trim().is_empty()).map(|part| SheetLine::Text(part.trim().to_owned())));
                    lines.push(SheetLine::action("Accept for the operators that wait for it", setting(S::AcceptConditions)));
                }
            }
            "Conditions of use".to_owned()
        }
        SheetKind::Privacy { settings, preview } => {
            match settings {
                None => loading(&mut lines),
                Some(settings) => {
                    let toggle = |label: &str, on: bool, change: PrivacyChange| SheetLine::Toggle { label: label.to_owned(), on, intent: setting(S::Privacy(change)) };
                    lines.push(SheetLine::Header("Delivery receipts".to_owned()));
                    lines.push(SheetLine::Text("The second tick: your contacts see that their message reached you.".to_owned()));
                    lines.push(toggle(
                        "Send receipts to contacts",
                        settings.receipts_contacts,
                        PrivacyChange::ReceiptsContacts { on: !settings.receipts_contacts, clear_overrides: false },
                    ));
                    lines.push(toggle(
                        "Send receipts in small groups",
                        settings.receipts_groups,
                        PrivacyChange::ReceiptsGroups { on: !settings.receipts_groups, clear_overrides: false },
                    ));
                    lines.push(SheetLine::Header("Chats".to_owned()));
                    lines.push(toggle(
                        "Accept direct chats of group members without asking",
                        settings.auto_accept_member_contacts,
                        PrivacyChange::AutoAcceptMemberContacts(!settings.auto_accept_member_contacts),
                    ));
                    lines.push(SheetLine::Header("Files".to_owned()));
                    lines.push(toggle(
                        "Receive pictures and voice messages without asking",
                        settings.auto_receive_media,
                        PrivacyChange::AutoReceiveMedia(!settings.auto_receive_media),
                    ));
                    lines.push(toggle(
                        "Store files encrypted on this device",
                        settings.encrypt_local_files,
                        PrivacyChange::EncryptLocalFiles(!settings.encrypt_local_files),
                    ));
                }
            }
            if let (Some(_), Some(preview)) = (settings, preview) {
                lines.push(SheetLine::Header("Notification preview".to_owned()));
                lines.push(SheetLine::hinted("Show preview", preview.title(), setting(S::ShowNotificationPreviewMenu)));
                lines.push(SheetLine::Text(format!("{}. Kept on this device.", preview.description())));
            }
            "Privacy".to_owned()
        }
        SheetKind::OwnProfile { profile, has_address } => {
            match profile {
                None => loading(&mut lines),
                Some(profile) => {
                    lines.push(SheetLine::fact("Name", profile.display_name.clone()));
                    lines.push(SheetLine::fact("Full name", if profile.full_name.is_empty() { "none" } else { &profile.full_name }));
                    lines.push(SheetLine::fact("About you", if profile.bio.is_empty() { "none" } else { &profile.bio }));
                    lines.push(SheetLine::action("Change name and description…", setting(S::ShowEditProfile)));
                    lines.push(SheetLine::Header("Picture".to_owned()));
                    lines.push(SheetLine::fact("Picture", if profile.image.is_some() { "set" } else { "none" }));
                    lines.push(SheetLine::action("Use a picture file…", setting(S::ShowPictureForm)));
                    if profile.image.is_some() {
                        lines.push(SheetLine::action("Remove the picture", setting(S::RemovePicture)));
                    }
                    lines.push(SheetLine::Header("Address".to_owned()));
                    match has_address {
                        Some(true) => lines.push(SheetLine::Toggle {
                            label: "Share your address with your contacts, as part of the profile".to_owned(),
                            on: profile.address_in_profile,
                            intent: setting(S::ShareAddress(!profile.address_in_profile)),
                        }),
                        _ => lines.push(SheetLine::Text("You have no address to put into the profile.".to_owned())),
                    }
                    lines.push(SheetLine::action("Your SimpleX address…", Intent::ShowAddress));
                }
            }
            "Your profile".to_owned()
        }
        SheetKind::Database { usage, lifetime } => {
            lines.push(SheetLine::Header("Chat".to_owned()));
            let running = state.phase == Phase::Running;
            lines.push(SheetLine::fact("Chat", if running { "running" } else { "stopped" }));
            lines.push(if running {
                SheetLine::action("Stop chat…", setting(S::ConfirmStopChat))
            } else {
                SheetLine::action("Start chat", setting(S::StartChat))
            });
            lines.push(SheetLine::Header("Database".to_owned()));
            lines.push(SheetLine::action("Change or remove the passphrase…", setting(S::ShowPassphraseForm)));
            lines.push(SheetLine::action("Export everything to an archive…", setting(S::ShowExportForm)));
            lines.push(SheetLine::danger("Import an archive (replaces everything)…", setting(S::ShowImportForm)));
            lines.push(SheetLine::Header("Messages".to_owned()));
            let kept = match lifetime {
                None => LOADING.to_owned(),
                Some(None) => "kept for ever".to_owned(),
                Some(Some(seconds)) => format!("deleted after {}", long_span(*seconds)),
            };
            lines.push(SheetLine::hinted("Messages of this profile…", kept, setting(S::ShowProfileLifetimeMenu)));
            lines.push(SheetLine::Header("Files".to_owned()));
            match usage {
                Some(usage) => lines.push(SheetLine::fact("Files and media", format!("{} files, {}", usage.files, size_label(usage.bytes)))),
                None => lines.push(SheetLine::fact("Files and media", LOADING)),
            }
            lines.push(SheetLine::danger("Delete files and media…", setting(S::ConfirmDeleteFiles)));
            lines.push(SheetLine::Header("Start over".to_owned()));
            lines.push(SheetLine::danger("Delete database…", setting(S::ConfirmDeleteAllData)));
            "Database".to_owned()
        }
        SheetKind::Console { output, recording } => {
            lines.push(SheetLine::Toggle {
                label: "Keep a log of commands and events".to_owned(),
                on: *recording,
                intent: setting(S::SetConsoleRecording(!recording)),
            });
            lines.push(SheetLine::action("Show the log", setting(S::ShowConsoleLog)));
            lines.push(SheetLine::action("Clear", setting(S::ClearConsole)));
            if output.is_empty() {
                lines.push(SheetLine::Text(
                    "Type a command of the chat core and press Enter, for example /version or /help. Commands act on your real data.".to_owned(),
                ));
            }
            lines.extend(output.iter().map(|line| SheetLine::Text(line.clone())));
            "Developer console".to_owned()
        }
        _ => return None,
    };
    Some((title, lines))
}
