//! Use cases of what a chat allows, members, links, settings and the database, against the in-memory backend.
#![cfg(feature = "testing")]

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use caute_application::events::DomainEvent;
use caute_application::ports::{
    settings_keys, ChatLifetime, GroupDetails, HostMode, LinkPlan, OwnProfile, PrivacyChange, ServerKind, UserServer,
};
use caute_application::state::Phase;
use caute_application::testing::{ids, FakeBackend};
use caute_application::usecases::linking::Prepared;
use caute_application::usecases::members::ChangeGroupLinkRole;
use caute_application::{App, AppError};
use caute_domain::{
    Allow, ChatKind, ChatRef, ContactFeature, ContactId, ContactPreferencesUpdate, GroupFeature, GroupId,
    GroupPreferences, Reaction, Role, TagId,
};

fn loaded() -> (FakeBackend, Arc<App>) {
    let backend = FakeBackend::seeded();
    let app = App::new(backend.ports());
    app.store().dispatch(&DomainEvent::Profiles(app.ports_for_tests().profiles.list().unwrap()));
    app.load_chat_list().execute().unwrap();
    (backend, app)
}

/// Unlocked and running, with the event pump going.
fn running(backend: &FakeBackend) -> Arc<App> {
    let app = App::new(backend.ports());
    app.unlock().execute(None, false).unwrap();
    assert_eq!(app.store().read(|state| state.phase.clone()), Phase::Running);
    app
}

fn pump(backend: &FakeBackend, app: &App) {
    for event in backend.drain() {
        app.store().dispatch(&event);
    }
}

fn refused<T: std::fmt::Debug>(result: Result<T, AppError>) -> String {
    match result {
        Err(AppError::NotAllowed(text)) => text,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

fn contact(chat: ChatRef) -> ContactId {
    match chat {
        ChatRef::Direct(contact) => contact,
        other => panic!("not a contact: {other:?}"),
    }
}

const RUST: GroupId = GroupId(1);

// ---------------------------------------------------------------- preferences

#[test]
fn contact_preferences_change_and_the_timer_follows_the_agreement() {
    let (_, app) = loaded();
    let bob = contact(ids::BOB);
    let before = app.ports_for_tests().chat_preferences.contact(bob).unwrap();
    assert_eq!(before.disappearing_after(), None);
    let update = ContactPreferencesUpdate { allow: vec![(ContactFeature::Voice, Some(Allow::No))], timer: Some(Some(3600)) };
    let after = app.set_contact_preferences().execute(bob, &update).unwrap();
    assert_eq!(after.disappearing_after(), Some(3600));
    let voice = after.get(ContactFeature::Voice).unwrap();
    assert_eq!((voice.mine, voice.enabled_for_me), (Some(Allow::No), false));
    // Back to the profile's choice, and the timer off.
    let reset = ContactPreferencesUpdate { allow: vec![(ContactFeature::Voice, None)], timer: Some(None) };
    let after = app.set_contact_preferences().execute(bob, &reset).unwrap();
    assert!(after.get(ContactFeature::Voice).unwrap().enabled_for_me);
    assert_eq!(after.disappearing_after(), None);
    // The rules of the domain are checked before anything is sent.
    let always = ContactPreferencesUpdate { allow: vec![(ContactFeature::TimedMessages, Some(Allow::Always))], timer: None };
    refused(app.set_contact_preferences().execute(bob, &always));
    assert!(matches!(app.set_contact_preferences().execute(ContactId(999), &reset), Err(AppError::NotFound(_))));
}

#[test]
fn only_owners_change_group_preferences() {
    let (_, app) = loaded();
    let wanted = GroupPreferences { timer: Some(86_400), ..GroupPreferences::default() }
        .with(GroupFeature::TimedMessages, true, None)
        .with(GroupFeature::Voice, true, Some(Role::Admin));
    // An admin of "Rust friends" is not enough.
    assert!(refused(app.set_group_preferences().execute(RUST, &wanted)).contains("owners"));
    let details = GroupDetails { display_name: "Mine".into(), ..GroupDetails::default() };
    let ChatRef::Group(mine) = app.create_group().execute(&details, false).unwrap() else { panic!() };
    let saved = app.set_group_preferences().execute(mine, &wanted).unwrap();
    assert_eq!(saved.disappearing_after(), Some(86_400));
    assert!(saved.allows(GroupFeature::Voice, Role::Admin) && !saved.allows(GroupFeature::Voice, Role::Member));
    // What was not mentioned stays as it was.
    assert!(saved.allows(GroupFeature::Reactions, Role::Member));
    let odd = GroupPreferences::default().with(GroupFeature::Voice, true, None);
    let odd = GroupPreferences { timer: Some(0), ..odd };
    refused(app.set_group_preferences().execute(mine, &odd));
}

#[test]
fn a_chat_can_follow_the_profile_keep_everything_or_have_its_own_lifetime() {
    let (_, app) = loaded();
    let lifetimes = &app.ports_for_tests().lifetimes;
    assert_eq!(lifetimes.chat(ids::BOB).unwrap(), ChatLifetime::FollowProfile);
    for lifetime in [ChatLifetime::After(86_400), ChatLifetime::Never, ChatLifetime::FollowProfile] {
        app.set_chat_lifetime().execute(ids::BOB, lifetime).unwrap();
        assert_eq!(lifetimes.chat(ids::BOB).unwrap(), lifetime);
    }
    refused(app.set_chat_lifetime().execute(ids::BOB, ChatLifetime::After(0)));
    refused(app.set_chat_lifetime().execute(ids::NOTES, ChatLifetime::Never));
    assert_eq!(lifetimes.profile(ids::ALICE).unwrap(), None);
}

// ---------------------------------------------------------------- members, reactions, links, tags

#[test]
fn a_member_is_blocked_for_me_verified_and_written_to() {
    let (backend, app) = loaded();
    let members = app.ports_for_tests().groups.members(RUST).unwrap();
    let member = members[0].clone();
    app.block_member().execute(RUST, &member, true).unwrap();
    assert!(app.ports_for_tests().groups.members(RUST).unwrap()[0].blocked_by_me);
    app.block_member().execute(RUST, &app.ports_for_tests().groups.members(RUST).unwrap()[0], false).unwrap();
    assert!(!app.ports_for_tests().groups.members(RUST).unwrap()[0].blocked_by_me);

    let code = app.ports_for_tests().members.security_code(RUST, member.id).unwrap();
    assert!(!app.ports_for_tests().members.verify(RUST, member.id, Some("00000")).unwrap());
    assert!(app.ports_for_tests().members.verify(RUST, member.id, Some(&code)).unwrap());
    assert!(app.ports_for_tests().members.info(RUST, member.id).unwrap().verified);
    assert!(!app.ports_for_tests().members.verify(RUST, member.id, None).unwrap());

    // Direct messages are off in a group until its owners allow them.
    assert!(refused(app.message_member().execute(RUST, &member, "hi")).contains("not allowed"));
    let allow = GroupPreferences::default().with(GroupFeature::DirectMessages, true, None);
    app.ports_for_tests().chat_preferences.set_group(RUST, &allow).unwrap();
    let chat = app.message_member().execute(RUST, &member, " hi there ").unwrap();
    pump(&backend, &app);
    assert_eq!(app.store().read(|state| state.chat(chat).map(|row| row.title.clone())), Some(member.display_name.clone()));
    assert_eq!(backend.last_text(chat).as_deref(), Some("hi there"));
    // Asking again opens the same chat, even when the group forbids new ones.
    app.ports_for_tests().chat_preferences.set_group(RUST, &GroupPreferences::default().with(GroupFeature::DirectMessages, false, None)).unwrap();
    assert_eq!(app.message_member().execute(RUST, &member, "again").unwrap(), chat);
}

#[test]
fn who_reacted_is_listed_for_a_group_message() {
    // R5
    let (backend, app) = loaded();
    let message = backend.messages(ids::RUST).pop().unwrap().id;
    backend.set_reaction(ids::RUST, message, "👍", 3, true).unwrap();
    let ask = |emoji: &str| app.queries().reactors(RUST, message, &Reaction(emoji.into())).unwrap();
    let listed = ask("👍");
    let found: Vec<(&str, bool)> = listed.iter().map(|r| (r.name.as_str(), r.me)).collect();
    assert_eq!(found, [("alice", true), ("carol", false), ("bob", false)]);
    backend.leave_the_user_out_of_reactors();
    assert!(ask("👍").iter().all(|r| !r.me));
    assert!(ask("🦀🦀").is_empty());
    assert_eq!(backend.reactors_asked(), 3);
}

#[test]
fn the_group_link_gives_members_or_observers_only() {
    let (_, app) = loaded();
    assert_eq!(app.ports_for_tests().group_links.link(RUST).unwrap(), None);
    let link = app.ports_for_tests().groups.create_link(RUST, Role::Member).unwrap();
    let details = app.change_group_link_role().execute(RUST, Role::Observer).unwrap();
    assert_eq!((details.link.as_str(), details.role), (link.as_str(), Role::Observer));
    assert_eq!(app.ports_for_tests().group_links.link(RUST).unwrap().unwrap().role, Role::Observer);
    refused(app.change_group_link_role().execute(RUST, Role::Admin));
    assert_eq!(ChangeGroupLinkRole::ROLES, [Role::Member, Role::Observer]);
    // In "News" the user is an observer.
    let ChatRef::Group(news) = ids::NEWS else { panic!() };
    refused(app.change_group_link_role().execute(news, Role::Member));
}

#[test]
fn tags_are_renamed_and_reordered() {
    let (_, app) = loaded();
    let tags = |app: &App| app.store().read(|state| state.tags.iter().map(|tag| (tag.id, tag.text.clone())).collect::<Vec<_>>());
    let mut known = tags(&app);
    while known.len() < 2 {
        let all = app.ports_for_tests().chats.create_tag(None, &format!("list {}", known.len())).unwrap();
        app.store().dispatch(&DomainEvent::TagsChanged(all));
        known = tags(&app);
    }
    let (first, second) = (known[0].0, known[1].0);
    app.edit_tags().rename(first, Some("🚀"), "  Launch ").unwrap();
    assert_eq!(tags(&app)[0].1, "Launch");
    assert_eq!(app.store().read(|state| state.tags[0].emoji.clone()).as_deref(), Some("🚀"));
    refused(app.edit_tags().rename(first, None, "  "));
    refused(app.edit_tags().rename(second, None, "Launch"));

    let mut order: Vec<TagId> = tags(&app).into_iter().map(|(id, _)| id).collect();
    order.reverse();
    app.edit_tags().reorder(&order).unwrap();
    assert_eq!(tags(&app).into_iter().map(|(id, _)| id).collect::<Vec<_>>(), order);
    assert_eq!(app.ports_for_tests().chats.tags(ids::ALICE).unwrap().iter().map(|tag| tag.id).collect::<Vec<_>>(), order);
    refused(app.edit_tags().reorder(&order[1..]));
    refused(app.edit_tags().reorder(&[order[0], order[0]]));
}

#[test]
fn a_removed_tag_leaves_the_chats() {
    let (_, app) = loaded();
    let all = app.ports_for_tests().chats.create_tag(None, "temp").unwrap();
    let temp = all.iter().find(|tag| tag.text == "temp").unwrap().id;
    app.store().dispatch(&DomainEvent::TagsChanged(all.clone()));
    let mut bob = app.store().read(|state| state.chat(ids::BOB).cloned()).unwrap();
    bob.tags.push(temp);
    app.store().dispatch(&DomainEvent::ChatChanged(bob));
    let rest: Vec<_> = all.into_iter().filter(|tag| tag.id != temp).collect();
    app.store().dispatch(&DomainEvent::TagsChanged(rest));
    assert!(app.store().read(|state| !state.chat(ids::BOB).unwrap().tags.contains(&temp)));
}

// ---------------------------------------------------------------- prepared connections

#[test]
fn a_link_with_a_profile_is_prepared_shown_and_then_connected() {
    let (backend, app) = loaded();
    let Prepared::Chat { chat, preview } = app.prepare_connection().execute(&format!("  {} ", ids::PREVIEW_LINK)).unwrap() else {
        panic!("expected a prepared chat")
    };
    assert_eq!((preview.name.as_str(), preview.group), ("Dana", false));
    assert!(preview.welcome.is_some());
    pump(&backend, &app);
    let row = app.store().read(|state| state.chat(chat).cloned()).unwrap();
    assert!(row.prepared && !row.can_send());
    // The same link again leads to the chat that exists.
    assert_eq!(app.prepare_connection().execute(ids::PREVIEW_LINK).unwrap(), Prepared::Known(chat));

    assert_eq!(app.connect_prepared().execute(chat, false, Some(" hello Dana ")).unwrap(), chat);
    pump(&backend, &app);
    let row = app.store().read(|state| state.chat(chat).cloned()).unwrap();
    assert!(!row.prepared && row.can_send());
    assert_eq!(backend.last_text(chat).as_deref(), Some("hello Dana"));
    refused(app.connect_prepared().execute(chat, false, None));
}

#[test]
fn a_group_link_with_a_profile_is_prepared_as_a_group() {
    let (backend, app) = loaded();
    let Prepared::Chat { chat, preview } = app.prepare_connection().execute(ids::PREVIEW_GROUP_LINK).unwrap() else { panic!() };
    assert!(preview.group && preview.members == Some(12));
    pump(&backend, &app);
    assert!(matches!(chat, ChatRef::Group(_)));
    app.connect_prepared().execute(chat, true, None).unwrap();
    pump(&backend, &app);
    assert!(matches!(app.store().read(|state| state.chat(chat).unwrap().kind.clone()), ChatKind::Group { member: true, .. }));
}

#[test]
fn links_without_a_profile_and_bad_links_are_told_apart() {
    let (_, app) = loaded();
    assert!(matches!(app.prepare_connection().execute(ids::CONTACT_LINK).unwrap(), Prepared::Plain(LinkPlan::NewContact { .. })));
    assert_eq!(app.prepare_connection().execute(ids::KNOWN_LINK).unwrap(), Prepared::Known(ids::BOB));
    refused(app.prepare_connection().execute("not a link"));
    let address = app.ports_for_tests().connections.create_address(ids::ALICE).unwrap();
    assert!(refused(app.prepare_connection().execute(&address.link)).contains("own"));
}

#[test]
fn a_contact_request_shows_its_first_message() {
    let (backend, app) = loaded();
    app.open_chat().execute(ids::REQUEST).unwrap();
    let shown = app.store().read(|state| state.open.as_ref().unwrap().messages.len());
    assert_eq!(shown, backend.messages(ids::REQUEST).len());
    assert!(app.store().read(|state| state.open.as_ref().unwrap().reached_start));
}

// ---------------------------------------------------------------- settings

#[test]
fn network_settings_are_checked_before_they_are_applied() {
    let (_, app) = loaded();
    let mut settings = app.ports_for_tests().network.settings().unwrap();
    assert_eq!(settings.problem(), None);
    settings.host_mode = HostMode::Onion;
    assert!(refused(app.change_network().execute(&settings)).contains("SOCKS"));
    for odd in ["127.0.0.1:port", "", "user:pw@", "127.0.0.1:0", "my proxy:9050"] {
        settings.socks_proxy = Some(odd.into());
        assert!(refused(app.change_network().execute(&settings)).contains("host:port"), "{odd}");
    }
    for fine in ["127.0.0.1", ":9050", "[::1]", "[::1]:9150"] {
        settings.socks_proxy = Some(fine.into());
        assert_eq!(settings.problem(), None, "{fine}");
    }
    settings.socks_proxy = Some("user:secret@127.0.0.1:9050".into());
    app.change_network().execute(&settings).unwrap();
    assert_eq!(app.ports_for_tests().network.settings().unwrap(), settings);
    settings.connect_timeout.0 = Duration::from_millis(10);
    refused(app.change_network().execute(&settings));
    settings.connect_timeout.0 = Duration::from_secs(10);
    settings.ping_count = 0;
    refused(app.change_network().execute(&settings));
}

#[test]
fn servers_and_operators_are_listed_tested_and_saved() {
    let (_, app) = loaded();
    let servers = &app.ports_for_tests().servers;
    let mut list = servers.servers(ids::ALICE).unwrap();
    assert!(list.iter().any(|server| server.kind == ServerKind::Files));
    let own = UserServer {
        id: None,
        kind: ServerKind::Messages,
        address: "smp://xyz=@smp.example.org".into(),
        preset: false,
        enabled: true,
        tested: None,
        operator: None,
    };
    list.push(own.clone());
    assert!(servers.validate(ids::ALICE, &list).unwrap().is_empty());
    let saved = servers.set_servers(ids::ALICE, &list).unwrap();
    assert!(saved.iter().any(|server| server.address == own.address && server.id.is_some()));
    assert_eq!(servers.test(ids::ALICE, &own.address).unwrap(), None);
    assert!(servers.test(ids::ALICE, "smp://x@unreachable.example").unwrap().is_some());
    // A list that would leave no way to receive messages is refused.
    let only_files: Vec<_> = saved.iter().filter(|server| server.kind == ServerKind::Files).cloned().collect();
    assert!(!servers.validate(ids::ALICE, &only_files).unwrap().is_empty());
    assert!(servers.set_servers(ids::ALICE, &only_files).is_err());

    let conditions = servers.conditions().unwrap();
    let operators = servers.accept_conditions(conditions.id, &[1]).unwrap();
    assert!(matches!(operators[0].conditions, caute_application::ports::ConditionsAcceptance::Accepted { .. }));
    let mut flux = operators[1].clone();
    flux.enabled = true;
    assert!(servers.set_operators(&[flux]).unwrap()[1].enabled);
    assert!(!app.ports_for_tests().network.statistics(ids::ALICE).unwrap().servers.is_empty());
}

#[test]
fn device_privacy_switches_are_remembered_in_the_own_preferences() {
    let (_, app) = loaded();
    app.change_privacy().execute(PrivacyChange::EncryptLocalFiles(false)).unwrap();
    app.change_privacy().execute(PrivacyChange::AutoReceiveMedia(false)).unwrap();
    app.change_privacy().execute(PrivacyChange::ReceiptsContacts { on: false, clear_overrides: true }).unwrap();
    app.change_privacy().execute(PrivacyChange::AutoAcceptMemberContacts(true)).unwrap();
    let settings = app.ports_for_tests().privacy.settings(ids::ALICE).unwrap();
    assert!(!settings.encrypt_local_files && !settings.auto_receive_media && !settings.receipts_contacts);
    assert!(settings.receipts_groups && settings.auto_accept_member_contacts);
    let preferences = &app.ports_for_tests().preferences;
    assert_eq!(preferences.get(settings_keys::ENCRYPT_LOCAL_FILES).as_deref(), Some("false"));
    assert_eq!(preferences.get(settings_keys::AUTO_RECEIVE_MEDIA).as_deref(), Some("false"));
}

#[test]
fn the_own_profile_is_edited_and_the_profile_list_follows() {
    let (_, app) = loaded();
    let mut own = app.ports_for_tests().own_profile.own(ids::ALICE).unwrap();
    own.full_name = " Alice Liddell ".into();
    own.bio = "curiouser".into();
    own.image = Some(app.ports_for_tests().own_profile.avatar(Path::new("/pictures/me.png")).unwrap());
    let saved = app.update_own_profile().execute(&own).unwrap();
    assert_eq!((saved.full_name.as_str(), saved.bio.as_str()), ("Alice Liddell", "curiouser"));
    assert_eq!(app.store().read(|state| state.active_profile().unwrap().full_name.clone()), "Alice Liddell");
    refused(app.update_own_profile().execute(&OwnProfile { display_name: "  ".into(), ..own.clone() }));
    refused(app.update_own_profile().execute(&OwnProfile { image: Some("/pictures/me.png".into()), ..own }));
    // The address can be shown in the profile only when there is one.
    assert!(app.update_own_profile().share_address(true).is_err());
    app.ports_for_tests().connections.create_address(ids::ALICE).unwrap();
    assert!(app.update_own_profile().share_address(true).unwrap().address_in_profile);
    assert!(app.ports_for_tests().own_profile.own(ids::ALICE).unwrap().address_in_profile);
}

#[test]
fn the_console_records_only_when_asked() {
    let (_, app) = loaded();
    let console = &app.ports_for_tests().console;
    assert!(console.send("/users").unwrap().contains("cmdOk"));
    assert!(console.log(0).is_empty());
    app.console().record(true).unwrap();
    assert_eq!(app.ports_for_tests().preferences.get(settings_keys::RECORD_CONSOLE).as_deref(), Some("true"));
    console.send(" /users ").unwrap();
    assert!(console.send("nonsense").unwrap().contains("error"));
    let log = console.log(0);
    assert_eq!(log.len(), 4);
    assert_eq!(log[0].text, "/users");
    assert_eq!(console.log(log[1].seq).len(), 2);
    app.console().record(false).unwrap();
    assert!(console.log(0).is_empty() && !console.is_recording());
}

// ---------------------------------------------------------------- database and life cycle

#[test]
fn the_chat_is_stopped_and_started_again() {
    let backend = FakeBackend::seeded();
    let app = running(&backend);
    app.stop_chat().execute().unwrap();
    assert_eq!(app.store().read(|state| state.phase.clone()), Phase::Stopped);
    assert!(backend.is_open() && !backend.is_started());
    // Stopping twice is harmless; the chats stay readable.
    app.stop_chat().execute().unwrap();
    app.open_chat().execute(ids::BOB).unwrap();
    app.start_chat().execute().unwrap();
    assert_eq!(app.store().read(|state| state.phase.clone()), Phase::Running);
    assert!(backend.is_started());
    app.start_chat().execute().unwrap();
    app.shutdown();
}

#[test]
fn nothing_about_the_database_is_done_before_it_is_open() {
    let backend = FakeBackend::seeded();
    let app = App::new(backend.ports());
    refused(app.stop_chat().execute());
    refused(app.start_chat().execute());
    refused(app.change_passphrase().execute("", "secret"));
    refused(app.export_archive().execute(Path::new("/tmp/archive.zip")));
    refused(app.delete_files().execute());
}

#[test]
fn the_passphrase_is_changed_with_the_chat_stopped_and_the_chat_goes_on() {
    let backend = FakeBackend::seeded();
    let app = running(&backend);
    app.open_chat().execute(ids::BOB).unwrap();
    app.change_passphrase().execute("", "new-secret").unwrap();
    assert_eq!(backend.passphrase(), "new-secret");
    assert_eq!(app.store().read(|state| state.phase.clone()), Phase::Running);
    assert!(backend.is_open() && backend.is_started());
    assert!(app.store().read(|state| state.chat(ids::BOB).is_some()));

    // A wrong current passphrase changes nothing and the chat still runs.
    assert!(matches!(app.change_passphrase().execute("guess", "other"), Err(AppError::Core(_))));
    assert_eq!(backend.passphrase(), "new-secret");
    assert_eq!(app.store().read(|state| state.phase.clone()), Phase::Running);
    assert!(backend.is_started());

    // Passphrases the classic app could not open are refused before anything stops.
    assert!(refused(app.change_passphrase().execute("new-secret", "two words")).contains("spaces"));
    refused(app.change_passphrase().execute("new-secret", "new-secret"));
    // Removing the encryption is allowed.
    app.change_passphrase().execute("new-secret", "").unwrap();
    assert_eq!(backend.passphrase(), "");
    app.shutdown();
}

// review app-5 (usecases/database.rs:122): the gateway notifies for the
// profiles that were listed since the database was opened.
#[test]
fn the_profiles_are_listed_again_after_a_passphrase_change() {
    let backend = FakeBackend::seeded();
    let app = running(&backend);
    app.ports_for_tests().profiles.rename(ids::WORK, "office", "").unwrap();
    app.change_passphrase().execute("", "secret").unwrap();
    assert!(app.store().read(|state| state.profiles.iter().any(|p| p.display_name == "office")));
    app.shutdown();
}

#[test]
fn a_stopped_chat_stays_stopped_after_a_passphrase_change() {
    let backend = FakeBackend::seeded();
    let app = running(&backend);
    app.stop_chat().execute().unwrap();
    app.change_passphrase().execute("", "secret").unwrap();
    assert_eq!(app.store().read(|state| state.phase.clone()), Phase::Stopped);
    assert!(backend.is_open() && !backend.is_started());
    app.start_chat().execute().unwrap();
    app.shutdown();
}

#[test]
fn an_export_stops_the_chat_only_for_as_long_as_it_takes() {
    let backend = FakeBackend::seeded();
    let app = running(&backend);
    let archive = Path::new("/tmp/does-not-matter/archive.zip");
    assert!(app.export_archive().execute(archive).unwrap().is_empty());
    assert_eq!(backend.archives().0, [archive.to_owned()]);
    assert_eq!(app.store().read(|state| state.phase.clone()), Phase::Running);
    // A failed export restarts the chat as well.
    backend.fail_next(AppError::Io("disk full".into()));
    assert_eq!(app.export_archive().execute(archive), Err(AppError::Io("disk full".into())));
    assert_eq!(app.store().read(|state| state.phase.clone()), Phase::Running);
    assert!(backend.is_started());
    refused(app.export_archive().execute(&std::env::temp_dir()));
    app.shutdown();
}

#[test]
fn an_import_ends_at_the_unlock_screen_with_the_archives_passphrase() {
    let backend = FakeBackend::seeded().with_import_passphrase("theirs");
    let app = running(&backend);
    app.open_chat().execute(ids::BOB).unwrap();
    let archive = std::env::temp_dir().join(format!("caute-import-{}.zip", std::process::id()));
    std::fs::write(&archive, b"zip").unwrap();
    assert!(app.import_archive().execute(&archive).unwrap().is_empty());
    std::fs::remove_file(&archive).unwrap();
    let state = app.store().snapshot();
    assert_eq!(state.phase, Phase::Locked);
    assert!(state.chats.is_empty() && state.open.is_none() && state.profiles.is_empty());
    assert!(!backend.is_open());
    // The usual unlock flow takes over.
    app.unlock().execute(Some("wrong"), false).unwrap();
    assert_eq!(app.store().read(|state| state.phase.clone()), Phase::WrongPassphrase);
    app.unlock().execute(Some("theirs"), false).unwrap();
    assert_eq!(app.store().read(|state| state.phase.clone()), Phase::Running);
    assert!(app.store().read(|state| state.chat(ids::BOB).is_some()));
    assert!(matches!(app.import_archive().execute(Path::new("/nonexistent/archive.zip")), Err(AppError::NotFound(_))));
    assert_eq!(app.store().read(|state| state.phase.clone()), Phase::Running);
    app.shutdown();
}

// review app-3 (usecases/database.rs:166)
#[test]
fn an_import_that_breaks_the_open_database_ends_where_it_can_be_opened_again() {
    let archive = std::env::temp_dir().join(format!("caute-import-broken-{}.zip", std::process::id()));
    std::fs::write(&archive, b"zip").unwrap();
    for stopped in [false, true] {
        let backend = FakeBackend::seeded().with_broken_import();
        let app = running(&backend);
        if stopped {
            app.stop_chat().execute().unwrap();
        }
        assert_eq!(app.import_archive().execute(&archive), Err(AppError::Core("The archive has no database.".into())));
        assert_eq!(app.store().read(|state| state.phase.clone()), Phase::Locked, "stopped before: {stopped}");
        app.unlock().execute(None, false).unwrap();
        assert_eq!(app.store().read(|state| state.phase.clone()), Phase::Running);
        assert!(app.store().read(|state| state.chat(ids::BOB).is_some()));
        app.shutdown();
    }
    // Refused before anything was touched: the chat goes on.
    let backend = FakeBackend::seeded();
    let app = running(&backend);
    backend.fail_after(1, AppError::Core("not a zip archive".into()));
    assert!(app.import_archive().execute(&archive).is_err());
    assert_eq!(app.store().read(|state| state.phase.clone()), Phase::Running);
    assert!(backend.is_started());
    app.shutdown();
    std::fs::remove_file(&archive).unwrap();
}

// review app-3: the same mistake after a change of the passphrase
#[test]
fn a_database_that_does_not_open_after_a_passphrase_change_can_be_opened_again() {
    let backend = FakeBackend::seeded();
    let app = running(&backend);
    // Stopping and the change go well, opening again does not.
    backend.fail_after(2, AppError::Io("disk full".into()));
    assert!(app.change_passphrase().execute("", "secret").is_err());
    let phase = app.store().read(|state| state.phase.clone());
    assert!(matches!(&phase, Phase::Failed(reason) if reason.contains("disk full")), "{phase:?}");
    app.unlock().execute(Some("secret"), false).unwrap();
    assert_eq!(app.store().read(|state| state.phase.clone()), Phase::Running);
    app.shutdown();
}

#[test]
fn deleting_files_frees_them_and_keeps_the_messages() {
    let backend = FakeBackend::seeded();
    let app = running(&backend);
    let before = app.ports_for_tests().database.files_usage().unwrap();
    let messages = backend.messages(ids::BOB).len();
    let freed = app.delete_files().execute().unwrap();
    assert_eq!(freed, before);
    assert_eq!(app.ports_for_tests().database.files_usage().unwrap().files, 0);
    assert_eq!(backend.messages(ids::BOB).len(), messages);
    assert_eq!(app.store().read(|state| state.phase.clone()), Phase::Running);
    app.shutdown();
}

// ---------------------------------------------------------------- the first start

#[test]
fn a_new_database_can_be_given_a_passphrase() {
    let backend = FakeBackend::new();
    let app = App::new(backend.ports());
    assert!(app.unlock().is_new_database());
    assert!(refused(app.unlock().create(Some("with space"))).contains("spaces"));
    assert!(app.unlock().is_new_database());
    app.unlock().create(Some("chosen-one")).unwrap();
    assert_eq!(app.store().read(|state| state.phase.clone()), Phase::NoProfile);
    assert_eq!(backend.passphrase(), "chosen-one");
    assert!(!app.unlock().is_new_database());
    refused(app.unlock().create(Some("another")));
    app.shutdown();
    // The next start needs the passphrase.
    let again = App::new(backend.ports());
    again.unlock().execute(None, false).unwrap();
    assert_eq!(again.store().read(|state| state.phase.clone()), Phase::WrongPassphrase);
    again.unlock().execute(Some("chosen-one"), false).unwrap();
    assert_eq!(again.store().read(|state| state.phase.clone()), Phase::NoProfile);
    again.shutdown();
}

#[test]
fn a_front_end_that_does_not_ask_gets_an_unencrypted_database_as_before() {
    let backend = FakeBackend::new();
    let app = App::new(backend.ports());
    app.unlock().execute(None, false).unwrap();
    assert_eq!(app.store().read(|state| state.phase.clone()), Phase::NoProfile);
    assert_eq!(backend.passphrase(), "");
    let other = FakeBackend::new();
    let app = App::new(other.ports());
    app.unlock().create(None).unwrap();
    assert_eq!(other.passphrase(), "");
    // Existing data is never mistaken for a new database.
    assert!(!App::new(FakeBackend::seeded().ports()).unlock().is_new_database());
    assert!(!App::new(FakeBackend::new().with_passphrase("x").ports()).unlock().is_new_database());
}

// review F3
#[test]
fn no_archive_is_made_while_nobody_knows_the_passphrase() {
    let backend = FakeBackend::seeded().with_random_passphrase("Rm9vYmFyQmF6");
    let app = App::new(backend.ports());
    app.unlock().execute(None, false).unwrap();
    let archive = Path::new("/tmp/archive.zip");
    let Err(AppError::NotAllowed(why)) = app.export_archive().execute(archive) else { panic!("exported") };
    assert!(why.contains("passphrase"), "{why}");
    assert!(backend.archives().0.is_empty());
    assert!(backend.is_started(), "the chat was not even stopped");
    // Once the database has a passphrase the user typed, it can be exported,
    // though the classic app's settings still speak of the random one.
    app.change_passphrase().execute("Rm9vYmFyQmF6", "my-own").unwrap();
    app.export_archive().execute(archive).unwrap();
    assert_eq!(backend.archives().0.len(), 1);

    // The same settings with a database that has another passphrase.
    let backend = FakeBackend::seeded().with_random_passphrase("Rm9vYmFyQmF6").with_passphrase("my-own");
    let app = App::new(backend.ports());
    app.unlock().execute(None, false).unwrap();
    app.unlock().execute(Some("my-own"), false).unwrap();
    app.export_archive().execute(archive).unwrap();
}

#[test]
fn a_core_of_an_untested_series_is_remarked_on_and_runs() {
    let backend = FakeBackend::seeded();
    let app = running(&backend);
    assert_eq!(app.store().read(|state| state.notice.clone()), None, "the tested series says nothing");
    app.shutdown();

    let backend = FakeBackend::seeded();
    backend.set_core_version("7.2.0.1");
    let app = running(&backend);
    let notice = app.store().read(|state| state.notice.clone()).expect("a notice");
    assert!(notice.contains("7.2.0.1") && notice.contains("7.1"), "{notice}");
    app.shutdown();
}
