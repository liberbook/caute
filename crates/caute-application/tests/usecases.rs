//! Every use case against the in-memory backend: the allowed path and the
//! refusals the domain rules ask for.
#![cfg(feature = "testing")]

use std::sync::Arc;
use std::time::{Duration, Instant};

use caute_application::events::DomainEvent;
use caute_application::ports::{GroupDetails, Groups, Outgoing};
use caute_application::state::Phase;
use caute_application::testing::{ids, FakeBackend};
use caute_application::usecases::chats::{ChatChange, Removal, PAGE};
use caute_application::usecases::groups::MemberAction;
use caute_application::usecases::messages::Deleting;
use caute_application::usecases::people::Connected;
use caute_application::{App, AppError};
use caute_domain::{
    ChatKind, ChatRef, DeleteMode, Deletion, Delivery, GroupId, Member, Message, MessageId, NotificationMode, Reaction,
    Role, Sender, TagId, TransferState,
};

/// The seeded data loaded into the state without starting the event pump, so
/// nothing happens behind the test's back. Queued events are applied by `pump`.
fn loaded() -> (FakeBackend, Arc<App>) {
    let backend = FakeBackend::seeded();
    let app = App::new(backend.ports());
    let profiles = app.ports_for_tests().profiles.list().unwrap();
    app.store().dispatch(&DomainEvent::Profiles(profiles));
    app.load_chat_list().execute().unwrap();
    (backend, app)
}

fn opened(chat: ChatRef) -> (FakeBackend, Arc<App>) {
    let (backend, app) = loaded();
    app.open_chat().execute(chat).unwrap();
    (backend, app)
}

/// Applies everything the backend has queued, as the event pump would.
fn pump(backend: &FakeBackend, app: &App) {
    for event in backend.drain() {
        app.store().dispatch(&event);
    }
}

fn messages(app: &App) -> Vec<Message> {
    app.store().read(|state| state.open.as_ref().map(|open| open.messages.clone()).unwrap_or_default())
}

fn find(app: &App, wanted: impl Fn(&Message) -> bool) -> Message {
    messages(app).into_iter().rev().find(|m| wanted(m)).expect("the seeded message is loaded")
}

fn text(text: &str) -> Outgoing {
    Outgoing { text: text.into(), ..Outgoing::default() }
}

fn refused<T: std::fmt::Debug>(result: Result<T, AppError>) {
    assert!(matches!(result, Err(AppError::NotAllowed(_))), "expected a refusal, got {result:?}");
}

fn missing<T: std::fmt::Debug>(result: Result<T, AppError>) {
    assert!(matches!(result, Err(AppError::NotFound(_))), "expected not found, got {result:?}");
}

fn wait_for(app: &App, what: impl Fn(&caute_application::state::AppState) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !app.store().read(&what) {
        assert!(Instant::now() < deadline, "the state did not get there in time");
        std::thread::sleep(Duration::from_millis(5));
    }
}

// ---------------------------------------------------------------- session

#[test]
fn unlock_opens_loads_and_starts() {
    let backend = FakeBackend::seeded();
    let app = App::new(backend.ports());
    app.unlock().execute(None, false).unwrap();
    let state = app.store().snapshot();
    assert_eq!(state.phase, Phase::Running);
    assert_eq!(state.active_profile().unwrap().id, ids::ALICE);
    assert!(state.chat(ids::BOB).is_some() && state.tags.len() == 2);
    assert!(backend.is_open() && backend.is_started() && backend.guard_is_held());
    // The event pump delivers what the core reports.
    wait_for(&app, |state| state.network == (3, 3));
    backend.receive_text(ids::CAROL, "ping").unwrap();
    wait_for(&app, |state| state.chat(ids::CAROL).is_some_and(|c| c.stats.unread == 1));
    app.shutdown();
    assert!(!backend.is_open() && !backend.guard_is_held());
}

#[test]
fn a_wrong_passphrase_asks_again_and_releases_the_data() {
    let backend = FakeBackend::seeded().with_passphrase("right");
    let app = App::new(backend.ports());
    app.unlock().execute(Some("wrong"), false).unwrap();
    assert_eq!(app.store().read(|s| s.phase.clone()), Phase::WrongPassphrase);
    assert!(!backend.guard_is_held() && !backend.is_open());
    app.unlock().execute(None, false).unwrap();
    assert_eq!(app.store().read(|s| s.phase.clone()), Phase::WrongPassphrase, "no stored passphrase: an empty one is tried");
    app.unlock().execute(Some("right"), false).unwrap();
    assert_eq!(app.store().read(|s| s.phase.clone()), Phase::Running);
    app.shutdown();
}

#[test]
fn a_stored_passphrase_is_used_when_none_is_typed() {
    let backend = FakeBackend::seeded().with_passphrase("kept").with_stored_passphrase("kept");
    let app = App::new(backend.ports());
    app.unlock().execute(None, false).unwrap();
    assert_eq!(app.store().read(|s| s.phase.clone()), Phase::Running);
    app.shutdown();
}

#[test]
fn an_upgrade_happens_only_after_the_user_agreed() {
    let backend = FakeBackend::seeded().with_upgrade("20261201_new_tables");
    let app = App::new(backend.ports());
    app.unlock().execute(None, false).unwrap();
    assert_eq!(app.store().read(|s| s.phase.clone()), Phase::UpgradeNeeded("20261201_new_tables".into()));
    assert!(!backend.is_open());
    app.unlock().execute(None, true).unwrap();
    assert_eq!(app.store().read(|s| s.phase.clone()), Phase::Running);
    app.shutdown();
}

#[test]
fn a_database_that_cannot_be_opened_or_is_in_use_fails_with_the_reason() {
    let backend = FakeBackend::seeded().with_open_failure("The database is newer than the program.");
    let app = App::new(backend.ports());
    app.unlock().execute(None, false).unwrap();
    assert_eq!(app.store().read(|s| s.phase.clone()), Phase::Failed("The database is newer than the program.".into()));
    assert!(!backend.guard_is_held());

    let backend = FakeBackend::seeded().held_by("SimpleX Chat");
    let app = App::new(backend.ports());
    app.unlock().execute(None, false).unwrap();
    assert!(matches!(app.store().read(|s| s.phase.clone()), Phase::Failed(reason) if reason.contains("SimpleX Chat")));
    assert!(!backend.is_open(), "the database is not touched while another program holds it");
}

// review app-2 (usecases/session.rs:92)
#[test]
fn an_error_after_opening_the_database_is_shown_and_can_be_tried_again() {
    // The calls of an unlock: open the database, list the profiles, list the chats, start.
    for (calls, step) in [(1, "the profiles"), (2, "the chats")] {
        let backend = FakeBackend::seeded();
        let app = App::new(backend.ports());
        backend.fail_after(calls, AppError::Core("unreadable answer".into()));
        app.unlock().execute(None, false).unwrap();
        let phase = app.store().read(|s| s.phase.clone());
        assert!(matches!(&phase, Phase::Failed(reason) if reason.contains("unreadable answer")), "{step}: {phase:?}");
        assert!(!backend.is_open() && !backend.guard_is_held(), "{step}: the next attempt starts afresh");
        app.unlock().execute(None, false).unwrap();
        assert_eq!(app.store().read(|s| s.phase.clone()), Phase::Running, "{step}");
        app.shutdown();
    }
}

// review app-2
#[test]
fn a_chat_that_does_not_start_is_open_but_stopped() {
    let backend = FakeBackend::seeded();
    let app = App::new(backend.ports());
    backend.fail_after(3, AppError::Core("The saved network settings were not accepted".into()));
    let error = app.unlock().execute(None, false).unwrap_err();
    assert!(error.to_string().contains("network settings"), "said as a notice");
    assert_eq!(app.store().read(|s| s.phase.clone()), Phase::Stopped, "the chats can be read, and started once it is put right");
    app.start_chat().execute().unwrap();
    assert_eq!(app.store().read(|s| s.phase.clone()), Phase::Running);
    app.shutdown();
}

#[test]
fn a_new_database_asks_for_a_profile_then_resumes() {
    let backend = FakeBackend::new();
    let app = App::new(backend.ports());
    app.unlock().execute(None, false).unwrap();
    assert_eq!(app.store().read(|s| s.phase.clone()), Phase::NoProfile);
    refused(app.create_profile().execute("   ", ""));
    app.create_profile().execute(" alice ", " Alice L ").unwrap();
    app.unlock().resume().unwrap();
    let state = app.store().snapshot();
    assert_eq!(state.phase, Phase::Running);
    assert_eq!(state.active_profile().unwrap().title(), "alice (Alice L)");
    assert_eq!(state.chats.len(), 1, "notes to self");
    app.shutdown();
}

#[test]
fn errors_of_a_job_become_the_notice_and_unattended_messages_notify() {
    let backend = FakeBackend::seeded();
    let app = App::new(backend.ports());
    app.unlock().execute(None, false).unwrap();
    app.run(|app| app.open_chat().execute(ChatRef::Direct(caute_domain::ContactId(404))));
    wait_for(&app, |state| state.notice.as_deref() == Some("The chat was not found"));

    backend.receive_text(ids::CAROL, "seen").unwrap();
    wait_for(&app, |state| state.chat(ids::CAROL).is_some_and(|c| c.stats.unread == 1));
    app.set_attended(false);
    app.change_privacy().set_notification_preview(caute_application::notifications::NotificationPreview::Message).unwrap();
    backend.receive_text(ids::CAROL, "are you there?").unwrap();
    backend.receive_text(ids::NEWS, "muted news").unwrap();
    backend.push(DomainEvent::IncomingCall { contact: caute_domain::ContactId(1), name: "Bob".into(), video: false });
    wait_for(&app, |state| state.chat(ids::NEWS).is_some_and(|c| c.stats.unread == 1));
    // A call cannot be taken here: the user is told, in the program and,
    // while away, by a notification.
    wait_for(&app, |state| state.notice.as_deref().is_some_and(|notice| notice.starts_with("Bob is calling")));
    app.shutdown();
    let notifications = backend.notifications();
    assert_eq!(notifications[0], ("Carol".to_owned(), "are you there?".to_owned()));
    assert!(notifications[1].0 == "Bob" && notifications[1].1.contains("calls are not supported"), "{notifications:?}");
    assert_eq!(backend.calls(), ["Bob"]);
}

// ---------------------------------------------------------------- chats

#[test]
fn the_chat_list_needs_an_active_profile() {
    let backend = FakeBackend::seeded();
    let app = App::new(backend.ports());
    refused(app.load_chat_list().execute());
    let (_, app) = loaded();
    let state = app.store().snapshot();
    assert_eq!(state.chats.len(), 9);
    assert!(state.chats.windows(2).all(|pair| pair[0].updated_at >= pair[1].updated_at));
    assert!(state.chats.iter().all(|c| c.chat != ChatRef::Direct(caute_domain::ContactId(10))), "another profile's chat");
}

#[test]
fn opening_a_chat_loads_the_page_at_the_first_unread_message_and_reads_it_once_shown() {
    let (backend, app) = loaded();
    assert_eq!(app.store().read(|s| s.chat(ids::BOB).unwrap().stats.unread), 2);
    app.open_chat().execute(ids::BOB).unwrap();
    let state = app.store().snapshot();
    let open = state.open.as_ref().unwrap();
    // A page before the first unread message, and the two unread ones.
    assert_eq!((open.chat, open.messages.len() as u32, open.reached_start, open.loading), (ids::BOB, PAGE + 2, false, false));
    assert_eq!(open.first_unread, Some(open.messages[PAGE as usize].id));
    assert!(!open.detached, "the page reaches the newest message");
    assert_eq!(open.messages.last().unwrap().text.to_plain(), "Are you coming on Friday?");
    assert_eq!(state.chat(ids::BOB).unwrap().stats.unread, 2, "opening reads nothing");
    let shown: Vec<_> = open.messages[PAGE as usize..].iter().map(|m| m.id).collect();
    app.mark_shown_read().execute(ids::BOB, &shown).unwrap();
    assert!(messages(&app).iter().all(|m| !m.is_unread()));
    assert_eq!(app.store().read(|s| s.chat(ids::BOB).unwrap().stats.unread), 0);
    assert_eq!(backend.chat(ids::BOB).unwrap().stats.unread, 0);

    // A short chat is at its start at once; a request has no messages at all.
    app.open_chat().execute(ids::CAROL).unwrap();
    assert!(app.store().read(|s| s.open.as_ref().unwrap().reached_start));
    app.open_chat().execute(ids::REQUEST).unwrap();
    let open = app.store().read(|s| s.open.clone().unwrap());
    assert!(open.messages.is_empty() && open.reached_start && !open.loading);
    missing(app.open_chat().execute(ChatRef::Notes(99)));
}

#[test]
fn older_pages_load_until_the_start() {
    let (backend, app) = opened(ids::BOB);
    app.load_older().execute().unwrap();
    assert_eq!(messages(&app).len(), 102);
    app.load_older().execute().unwrap();
    let state = app.store().snapshot();
    let open = state.open.as_ref().unwrap();
    assert_eq!(open.messages.len(), 120);
    assert!(open.reached_start && open.messages.windows(2).all(|pair| pair[0].id < pair[1].id));
    app.load_older().execute().unwrap();
    assert_eq!(messages(&app).len(), 120, "nothing more to load");

    // A failure is reported and the conversation is not left "loading".
    let (backend2, app2) = opened(ids::BOB);
    backend2.fail_next(AppError::Core("database is busy".into()));
    assert_eq!(app2.load_older().execute(), Err(AppError::Core("database is busy".into())));
    assert!(!app2.store().read(|s| s.open.as_ref().unwrap().loading));
    // Nothing open: nothing to do.
    let (_, idle) = loaded();
    idle.load_older().execute().unwrap();
    drop(backend);
}

#[test]
fn jumping_to_a_message_loads_its_surroundings() {
    let (backend, app) = opened(ids::BOB);
    let all = backend.messages(ids::BOB);
    let loaded_one = messages(&app)[3].id;
    app.jump_to_message().execute(ids::BOB, loaded_one).unwrap();
    assert_eq!(messages(&app).len(), 52, "already loaded: nothing changes");
    let old = all[5].id;
    app.jump_to_message().execute(ids::BOB, old).unwrap();
    let now = messages(&app);
    assert!(now.iter().any(|m| m.id == old) && now.len() < 50 && now[0].id == all[0].id);
}

#[test]
fn marking_read_clears_the_counters() {
    let (backend, app) = loaded();
    app.mark_read().execute(ids::RUST).unwrap();
    assert_eq!(app.store().read(|s| s.chat(ids::RUST).unwrap().stats), caute_domain::ChatStats::default());
    assert_eq!(backend.chat(ids::RUST).unwrap().stats.unread, 0);
    app.change_chat().execute(ids::REQUEST, ChatChange::MarkedUnread(true)).unwrap();
    app.mark_read().execute(ids::REQUEST).unwrap();
    assert!(!app.store().read(|s| s.chat(ids::REQUEST).unwrap().is_unread()));
}

#[test]
fn chat_settings_change_in_the_core_and_in_the_state() {
    let (backend, app) = loaded();
    let change = app.change_chat();
    change.execute(ids::CAROL, ChatChange::Favorite(true)).unwrap();
    change.execute(ids::CAROL, ChatChange::Notifications(NotificationMode::MentionsOnly)).unwrap();
    change.execute(ids::CAROL, ChatChange::MarkedUnread(true)).unwrap();
    change.execute(ids::CAROL, ChatChange::Tags(vec![TagId(2)])).unwrap();
    for row in [app.store().read(|s| s.chat(ids::CAROL).cloned().unwrap()), backend.chat(ids::CAROL).unwrap()] {
        assert!(row.favorite && row.stats.marked_unread && row.is_unread());
        assert_eq!((row.notifications, row.tags.clone()), (NotificationMode::MentionsOnly, vec![TagId(2)]));
    }
    missing(change.execute(ChatRef::Notes(99), ChatChange::Favorite(true)));
    backend.fail_next(AppError::Core("no".into()));
    assert!(change.execute(ids::CAROL, ChatChange::Favorite(false)).is_err());
    assert!(app.store().read(|s| s.chat(ids::CAROL).unwrap().favorite), "a failed change leaves the state alone");
}

#[test]
fn clearing_keeps_the_chat_and_deleting_removes_it() {
    let (backend, app) = opened(ids::CAROL);
    app.remove_chat().execute(ids::CAROL, Removal::Clear).unwrap();
    let state = app.store().snapshot();
    assert!(state.chat(ids::CAROL).unwrap().last.is_none());
    assert!(state.open.as_ref().is_some_and(|open| open.messages.is_empty() && open.reached_start));
    assert!(backend.messages(ids::CAROL).is_empty());
    app.remove_chat().execute(ids::CAROL, Removal::DeleteAndNotify).unwrap();
    let state = app.store().snapshot();
    assert!(state.chat(ids::CAROL).is_none() && state.open.is_none() && backend.chat(ids::CAROL).is_none());
    app.remove_chat().execute(ids::PENDING, Removal::Delete).unwrap();
    assert!(backend.chat(ids::PENDING).is_none());
    missing(app.remove_chat().execute(ids::CAROL, Removal::Delete));
}

// ---------------------------------------------------------------- messages

#[test]
fn sending_appends_the_message_everywhere() {
    let (backend, app) = opened(ids::BOB);
    let reply_to = find(&app, |m| m.text.to_plain().starts_with("Are you coming")).id;
    let outgoing = Outgoing { reply_to: Some(reply_to), disappears_after: Some(60), ..text("Yes, *of course*") };
    app.send_message().execute(ids::BOB, outgoing).unwrap();
    let sent = messages(&app).pop().unwrap();
    assert_eq!((sent.sender.clone(), sent.text.to_plain(), sent.delivery.clone()), (Sender::Me, "Yes, of course".into(), Delivery::Sent));
    assert_eq!(sent.quote.as_ref().unwrap().message, Some(reply_to));
    assert_eq!(sent.quote.as_ref().unwrap().author, "Bob");
    assert_eq!(sent.disappears_after, Some(60));
    assert_eq!(app.store().read(|s| s.chats[0].last.clone()), Some(sent.clone()), "the chat moved to the top with the new preview");
    assert_eq!(backend.last_text(ids::BOB).as_deref(), Some("Yes, of course"));
    pump(&backend, &app);
    assert_eq!(app.store().read(|s| s.message(ids::BOB, sent.id).unwrap().delivery.clone()), Delivery::Delivered);

    // Nothing to send is not an error and sends nothing.
    let before = backend.messages(ids::BOB).len();
    app.send_message().execute(ids::BOB, text("  \n ")).unwrap();
    assert_eq!(backend.messages(ids::BOB).len(), before);
}

#[test]
fn sending_is_refused_where_the_user_may_not_write() {
    let (backend, app) = loaded();
    for chat in [ids::NEWS, ids::OLD, ids::MALLORY, ids::REQUEST, ids::PENDING] {
        refused(app.send_message().execute(chat, text("hello")));
        assert_ne!(backend.last_text(chat).as_deref(), Some("hello"));
    }
    missing(app.send_message().execute(ChatRef::Notes(99), text("hello")));
    app.send_message().execute(ids::NOTES, text("to myself")).unwrap();
    app.send_message().execute(ids::RUST, text("to the group")).unwrap();
}

#[test]
fn a_file_is_sent_and_its_transfer_completes_by_events() {
    let (backend, app) = opened(ids::NOTES);
    let attachment = caute_application::ports::Attachment {
        path: "/tmp/does-not-matter/plan.pdf".into(),
        kind: caute_application::ports::AttachmentKind::File,
    };
    app.send_message().execute(ids::NOTES, Outgoing { attachment: Some(attachment), ..Outgoing::default() }).unwrap();
    let sent = messages(&app).pop().unwrap();
    let file = sent.file.clone().unwrap();
    assert_eq!(file.name, "plan.pdf");
    assert!(file.can_cancel() && matches!(file.state, TransferState::Running { done: 0, .. }));
    let events = backend.drain();
    assert!(matches!(events[0], DomainEvent::FileProgress { state: TransferState::Running { .. }, .. }));
    for event in &events {
        app.store().dispatch(event);
    }
    let file = app.store().read(|s| s.message(ids::NOTES, sent.id).unwrap().file.clone().unwrap());
    assert!(file.state == TransferState::Complete && file.is_available());
}

#[test]
fn only_own_live_messages_are_edited() {
    let (backend, app) = opened(ids::BOB);
    let mine = find(&app, |m| m.sender == Sender::Me && m.text.to_plain().starts_with("Lovely"));
    app.edit_message().execute(ids::BOB, mine.id, "Lovely indeed").unwrap();
    let edited = app.store().read(|s| s.message(ids::BOB, mine.id).cloned().unwrap());
    assert!(edited.edited && edited.text.to_plain() == "Lovely indeed");
    assert!(backend.messages(ids::BOB).iter().any(|m| m.id == mine.id && m.edited));

    let theirs = find(&app, |m| m.sender == Sender::Contact);
    refused(app.edit_message().execute(ids::BOB, theirs.id, "not mine"));
    missing(app.edit_message().execute(ids::BOB, MessageId(1), "not loaded"));
    missing(app.edit_message().execute(ids::CAROL, mine.id, "not the open chat"));
}

#[test]
fn deleting_for_me_removes_and_for_everyone_marks() {
    let (backend, app) = opened(ids::BOB);
    let mine = find(&app, |m| m.sender == Sender::Me);
    let theirs = find(&app, |m| m.sender == Sender::Contact && m.deletion.is_none());

    refused(app.delete_messages().execute(ids::BOB, &[mine.id, theirs.id], Deleting::Own(DeleteMode::ForEveryone)));
    assert!(backend.messages(ids::BOB).iter().any(|m| m.id == theirs.id && m.deletion.is_none()));

    app.delete_messages().execute(ids::BOB, &[mine.id], Deleting::Own(DeleteMode::ForEveryone)).unwrap();
    let marked = app.store().read(|s| s.message(ids::BOB, mine.id).cloned().unwrap());
    assert_eq!(marked.deletion, Some(Deletion::ByAuthor));

    let count = messages(&app).len();
    app.delete_messages().execute(ids::BOB, &[theirs.id, mine.id], Deleting::Own(DeleteMode::ForMe)).unwrap();
    assert_eq!(messages(&app).len(), count - 2);
    assert!(backend.messages(ids::BOB).iter().all(|m| m.id != theirs.id && m.id != mine.id));
    let preview = app.store().read(|s| s.chat(ids::BOB).unwrap().last.clone().unwrap());
    assert_eq!(Some(&preview), messages(&app).last(), "the preview follows the newest message left");

    app.delete_messages().execute(ids::BOB, &[], Deleting::Own(DeleteMode::ForMe)).unwrap();
    missing(app.delete_messages().execute(ids::BOB, &[MessageId(1)], Deleting::Own(DeleteMode::ForMe)));
    refused(app.delete_messages().execute(ids::BOB, &[messages(&app)[0].id], Deleting::Moderate));
}

#[test]
fn moderation_needs_rank_over_the_author() {
    let (backend, app) = opened(ids::RUST);
    let spam = find(&app, |m| m.text.to_plain().contains("cheap coins"));
    let by_owner = find(&app, |m| matches!(&m.sender, Sender::Member { role: Role::Owner, .. }));
    let mine = find(&app, |m| m.sender == Sender::Me);

    refused(app.delete_messages().execute(ids::RUST, &[spam.id, by_owner.id], Deleting::Moderate));
    refused(app.delete_messages().execute(ids::RUST, &[mine.id], Deleting::Moderate));
    app.delete_messages().execute(ids::RUST, &[spam.id], Deleting::Moderate).unwrap();
    let moderated = app.store().read(|s| s.message(ids::RUST, spam.id).cloned().unwrap());
    assert_eq!(moderated.deletion, Some(Deletion::Moderated { by: "alice".into() }));
    assert!(backend.messages(ids::RUST).iter().any(|m| m.id == spam.id && m.deletion.is_some()));
    refused(app.delete_messages().execute(ids::RUST, &[spam.id], Deleting::Moderate));
}

#[test]
fn reactions_are_added_and_removed_on_live_messages() {
    let (_, app) = opened(ids::BOB);
    let target = find(&app, |m| m.text.to_plain().starts_with("Are you coming"));
    let heart = Reaction("❤".into());
    app.react().execute(ids::BOB, target.id, &heart, true).unwrap();
    let reacted = app.store().read(|s| s.message(ids::BOB, target.id).cloned().unwrap());
    assert!(reacted.reactions.len() == 1 && reacted.reactions[0].mine);
    assert_eq!(app.store().read(|s| s.chat(ids::BOB).unwrap().last.clone()), Some(reacted));
    app.react().execute(ids::BOB, target.id, &heart, false).unwrap();
    assert!(app.store().read(|s| s.message(ids::BOB, target.id).unwrap().reactions.is_empty()));

    let deleted = find(&app, |m| m.deletion.is_some());
    refused(app.react().execute(ids::BOB, deleted.id, &heart, true));
}

#[test]
fn forwarding_copies_live_messages_to_a_chat_the_user_can_write_to() {
    let (backend, app) = opened(ids::BOB);
    let first = find(&app, |m| m.text.to_plain().starts_with("Read this"));
    let second = find(&app, |m| m.text.to_plain().starts_with("Are you coming"));
    app.forward().execute(ids::BOB, &[first.id, second.id], ids::NOTES).unwrap();
    let notes = backend.messages(ids::NOTES);
    let copies = &notes[notes.len() - 2..];
    assert!(copies.iter().all(|m| m.forwarded && m.sender == Sender::Me));
    assert_eq!(copies[1].text, second.text);
    let row = app.store().read(|s| s.chat(ids::NOTES).cloned().unwrap());
    assert_eq!(row.last.as_ref().map(|m| m.id), Some(copies[1].id));

    refused(app.forward().execute(ids::BOB, &[first.id], ids::NEWS));
    let deleted = find(&app, |m| m.deletion.is_some());
    refused(app.forward().execute(ids::BOB, &[deleted.id], ids::NOTES));
    missing(app.forward().execute(ids::BOB, &[MessageId(1)], ids::NOTES));
    missing(app.forward().execute(ids::BOB, &[first.id], ChatRef::Notes(99)));
}

// ---------------------------------------------------------------- files

#[test]
fn an_offered_file_is_received_step_by_step() {
    let (backend, app) = opened(ids::BOB);
    let offer = find(&app, |m| m.file.as_ref().is_some_and(|f| f.name == "minutes.pdf"));
    let state_of = |app: &App| app.store().read(|s| s.message(ids::BOB, offer.id).unwrap().file.clone().unwrap());

    refused(app.open_file().execute(ids::BOB, offer.id));
    refused(app.save_file().execute(ids::BOB, offer.id, std::path::Path::new("/tmp/x.pdf")));
    refused(app.cancel_file().execute(ids::BOB, offer.id));

    app.receive_file().execute(ids::BOB, offer.id).unwrap();
    assert_eq!(state_of(&app).state, TransferState::Waiting);
    refused(app.receive_file().execute(ids::BOB, offer.id));
    let events = backend.drain();
    assert_eq!(events.len(), 3);
    app.store().dispatch(&events[0]);
    assert_eq!(state_of(&app).percent(), Some(30));
    app.store().dispatch(&events[1]);
    assert_eq!(state_of(&app).percent(), Some(65));
    app.store().dispatch(&events[2]);
    let file = state_of(&app);
    assert!(file.state == TransferState::Complete && file.is_available());

    app.open_file().execute(ids::BOB, offer.id).unwrap();
    assert_eq!(backend.opened(), ["minutes.pdf"]);
    app.save_file().execute(ids::BOB, offer.id, std::path::Path::new("/nowhere/copy.pdf")).unwrap();
    app.save_file().execute(ids::BOB, offer.id, &std::env::temp_dir()).unwrap();
    let exports = backend.exports();
    assert_eq!(exports[0], (file.id, "/nowhere/copy.pdf".into()));
    assert_eq!(exports[1].1, std::env::temp_dir().join("minutes.pdf"), "a folder gets the file's own name");
    refused(app.receive_file().execute(ids::BOB, offer.id));
}

#[test]
fn a_running_transfer_can_be_cancelled_and_stays_cancelled() {
    let (backend, app) = opened(ids::BOB);
    let offer = find(&app, |m| m.file.as_ref().is_some_and(|f| f.name == "minutes.pdf"));
    app.receive_file().execute(ids::BOB, offer.id).unwrap();
    app.cancel_file().execute(ids::BOB, offer.id).unwrap();
    pump(&backend, &app);
    let file = app.store().read(|s| s.message(ids::BOB, offer.id).unwrap().file.clone().unwrap());
    assert_eq!(file.state, TransferState::Cancelled);
    refused(app.cancel_file().execute(ids::BOB, offer.id));

    let plain = find(&app, |m| m.file.is_none());
    missing(app.receive_file().execute(ids::BOB, plain.id));
    missing(app.open_file().execute(ids::BOB, plain.id));
    missing(app.cancel_file().execute(ids::BOB, MessageId(1)));
}

// ---------------------------------------------------------------- people

#[test]
fn a_link_is_planned_before_it_is_used() {
    let (backend, app) = loaded();
    let connect = app.connect();
    let Connected::Started(Some(pending)) = connect.execute(&format!("  {}  ", ids::CONTACT_LINK), false).unwrap() else {
        panic!("a new contact starts a connection");
    };
    assert!(matches!(backend.chat(pending).unwrap().kind, ChatKind::Connection(_)));
    pump(&backend, &app);
    let state = app.store().snapshot();
    assert!(state.chat(pending).is_none(), "the pending connection became a contact");
    assert!(state.chats.iter().any(|c| c.title == "Zoe" && c.can_send()));

    assert!(matches!(connect.execute(ids::GROUP_LINK, true).unwrap(), Connected::Started(Some(_))));
    assert_eq!(connect.execute(ids::KNOWN_LINK, false).unwrap(), Connected::Known(ids::BOB));
    refused(connect.execute("https://example.org/not-simplex", false));
    let ChatKind::Connection(mine) = backend.chat(ids::PENDING).unwrap().kind else { panic!() };
    refused(connect.execute(&mine.link.unwrap(), false));

    let empty = App::new(FakeBackend::new().ports());
    refused(empty.connect().execute(ids::CONTACT_LINK, false));
}

#[test]
fn a_contact_request_is_accepted_or_rejected() {
    let (backend, app) = loaded();
    refused(app.answer_request().execute(ids::BOB, true, false));
    app.answer_request().execute(ids::REQUEST, true, false).unwrap();
    assert!(app.store().read(|s| s.chat(ids::REQUEST).is_none()));
    pump(&backend, &app);
    assert!(app.store().read(|s| s.chats.iter().any(|c| c.title == "Dave" && c.can_send())));

    let (backend, app) = loaded();
    app.answer_request().execute(ids::REQUEST, false, false).unwrap();
    pump(&backend, &app);
    assert!(app.store().read(|s| s.chats.iter().all(|c| c.title != "Dave")));
    assert!(backend.chat(ids::REQUEST).is_none());
    missing(app.answer_request().execute(ids::REQUEST, false, false));
}

// ---------------------------------------------------------------- groups

fn member(backend: &FakeBackend, name: &str) -> Member {
    Groups::members(backend, GroupId(1)).unwrap().into_iter().find(|m| m.display_name == name).unwrap()
}

#[test]
fn an_admin_manages_members_below_the_owner() {
    let (backend, app) = loaded();
    let group = GroupId(1);
    let manage = app.manage_members();

    manage.execute(group, &[member(&backend, "bob")], MemberAction::SetRole(Role::Moderator)).unwrap();
    assert_eq!(member(&backend, "bob").role, Role::Moderator);
    refused(manage.execute(group, &[member(&backend, "bob")], MemberAction::SetRole(Role::Owner)));
    refused(manage.execute(group, &[member(&backend, "carol")], MemberAction::SetRole(Role::Member)));
    refused(manage.execute(group, &[member(&backend, "bob"), member(&backend, "carol")], MemberAction::Remove));

    manage.execute(group, &[member(&backend, "frank")], MemberAction::BlockForAll(true)).unwrap();
    assert!(member(&backend, "frank").blocked_for_all);
    refused(manage.execute(group, &[member(&backend, "carol")], MemberAction::BlockForAll(true)));

    manage.execute(group, &[member(&backend, "frank")], MemberAction::Remove).unwrap();
    assert!(!member(&backend, "frank").status.is_current());
    assert!(matches!(backend.chat(ids::RUST).unwrap().kind, ChatKind::Group { members: 4, .. }));
}

#[test]
fn an_observer_manages_nobody_and_a_contact_is_not_a_group() {
    let (backend, app) = loaded();
    let editor = Groups::members(&backend, GroupId(2)).unwrap().remove(0);
    refused(app.manage_members().execute(GroupId(2), std::slice::from_ref(&editor), MemberAction::Remove));
    refused(app.manage_members().execute(GroupId(2), std::slice::from_ref(&editor), MemberAction::BlockForAll(true)));
    missing(app.manage_members().execute(GroupId(99), &[editor], MemberAction::Remove));
}

#[test]
fn a_group_needs_a_name() {
    let (backend, app) = loaded();
    refused(app.create_group().execute(&GroupDetails { display_name: "  ".into(), ..GroupDetails::default() }, false));
    let details = GroupDetails { display_name: "Book club".into(), ..GroupDetails::default() };
    let created = app.create_group().execute(&details, false).unwrap();
    let row = app.store().read(|s| s.chat(created).cloned().unwrap());
    assert_eq!(row.title, "Book club");
    assert!(matches!(row.kind, ChatKind::Group { my_role: Role::Owner, member: true, .. }) && row.can_send());
    assert_eq!(Groups::details(&backend, GroupId(match created { ChatRef::Group(id) => id.0, _ => 0 })).unwrap(), details);
}

// ---------------------------------------------------------------- profiles

#[test]
fn switching_profile_shows_its_chats_and_closes_the_conversation() {
    let (_, app) = opened(ids::BOB);
    app.switch_profile().execute(ids::WORK, None).unwrap();
    let state = app.store().snapshot();
    assert_eq!(state.active_profile().unwrap().id, ids::WORK);
    assert!(state.open.is_none() && state.chat(ids::BOB).is_none());
    assert!(state.chats.iter().any(|c| c.title == "Boss"));

    assert!(matches!(app.switch_profile().execute(ids::HIDDEN, None), Err(AppError::Core(_))));
    assert!(matches!(app.switch_profile().execute(ids::HIDDEN, Some("guess")), Err(AppError::Core(_))));
    assert_eq!(app.store().read(|s| s.active_profile().unwrap().id), ids::WORK, "a refused switch changes nothing");
    app.switch_profile().execute(ids::HIDDEN, Some(ids::HIDDEN_PASSWORD)).unwrap();
    assert_eq!(app.store().read(|s| s.active_profile().unwrap().id), ids::HIDDEN);
    missing(app.switch_profile().execute(caute_domain::ProfileId(99), None));
}

#[test]
fn a_new_profile_becomes_the_active_one() {
    let (_, app) = opened(ids::BOB);
    refused(app.create_profile().execute("", "Nobody"));
    app.create_profile().execute("travel", "").unwrap();
    let state = app.store().snapshot();
    assert_eq!(state.active_profile().unwrap().display_name, "travel");
    assert_eq!(state.profiles.len(), 4);
    assert!(state.open.is_none() && state.chats.len() == 1);
    assert!(matches!(app.create_profile().execute("travel", ""), Err(AppError::Core(_))), "the name is taken");
}

// ---------------------------------------------------------------- people: invitation, address, alias, verification

fn row(app: &App, chat: ChatRef) -> caute_domain::Chat {
    app.store().read(|state| state.chat(chat).cloned()).expect("the chat is listed")
}

#[test]
fn an_invitation_appears_in_the_list_at_once() {
    let (_, app) = loaded();
    let pending = app.create_invitation().execute(false).unwrap();
    assert!(pending.link.is_some());
    assert!(app.store().read(|state| state.chat(ChatRef::Connection(pending.id)).is_some()));
}

#[test]
fn the_address_is_created_once_and_deleted() {
    let (_, app) = loaded();
    let address = app.manage_address().create().unwrap();
    refused(app.manage_address().create());
    assert!(app.manage_address().set_auto_accept(true).unwrap().auto_accept);
    assert_eq!(app.queries().address().unwrap().map(|a| a.link), Some(address.link));
    app.manage_address().delete().unwrap();
    assert_eq!(app.queries().address().unwrap(), None);
}

#[test]
fn an_alias_renames_the_row_and_an_empty_one_brings_the_name_back() {
    let (_, app) = loaded();
    let ChatRef::Direct(bob) = ids::BOB else { unreachable!() };
    app.set_alias().execute(bob, " Bobby ").unwrap();
    assert_eq!(row(&app, ids::BOB).title, "Bobby");
    app.set_alias().execute(bob, "").unwrap();
    assert_eq!(row(&app, ids::BOB).title, app.queries().contact_details(bob).unwrap().display_name);
    missing(app.set_alias().execute(caute_domain::ContactId(999), "x"));
}

#[test]
fn a_contact_is_verified_with_its_code_only() {
    let (_, app) = loaded();
    let ChatRef::Direct(bob) = ids::BOB else { unreachable!() };
    let code = app.queries().contact_code(bob);
    assert!(!app.verify_contact().execute(bob, Some("00000")).unwrap());
    assert!(app.verify_contact().execute(bob, Some(&code)).unwrap());
    refused(app.verify_contact().execute(bob, Some("  ")));
    assert!(!app.verify_contact().execute(bob, None).unwrap());
}

// ---------------------------------------------------------------- profiles: rename, mute

#[test]
fn a_renamed_or_muted_profile_is_in_the_state_at_once() {
    let (_, app) = loaded();
    app.change_profile().rename(ids::WORK, " Office ", "").unwrap();
    let work = |app: &App| app.store().read(|state| state.profiles.iter().find(|p| p.id == ids::WORK).cloned()).unwrap();
    assert_eq!(work(&app).display_name, "Office");
    refused(app.change_profile().rename(ids::WORK, "  ", ""));
    app.change_profile().set_muted(ids::WORK, true).unwrap();
    assert!(!work(&app).notifications);
}

// ---------------------------------------------------------------- groups: membership, link, profile, invitation

#[test]
fn leaving_and_joining_change_the_row_at_once() {
    let (_, app) = loaded();
    let ChatRef::Group(rust) = ids::RUST else { unreachable!() };
    app.group_membership().leave(rust).unwrap();
    assert!(matches!(row(&app, ids::RUST).kind, ChatKind::Group { member: false, .. }));
    refused(app.group_membership().leave(rust));
    app.group_membership().join(rust).unwrap();
    assert!(matches!(row(&app, ids::RUST).kind, ChatKind::Group { member: true, invited: false, .. }));
    refused(app.group_membership().join(rust));
}

#[test]
fn the_group_link_needs_a_manager_and_never_makes_admins() {
    let (_, app) = loaded();
    let (ChatRef::Group(rust), ChatRef::Group(news)) = (ids::RUST, ids::NEWS) else { unreachable!() };
    refused(app.manage_group_link().create(rust, Role::Admin));
    assert!(!app.manage_group_link().create(rust, Role::Member).unwrap().is_empty());
    app.manage_group_link().delete(rust).unwrap();
    refused(app.manage_group_link().create(news, Role::Member));
}

#[test]
fn only_owners_change_the_group_profile() {
    let (_, app) = loaded();
    let ChatRef::Group(rust) = ids::RUST else { unreachable!() };
    let details = GroupDetails { display_name: "Rustaceans".into(), ..GroupDetails::default() };
    refused(app.update_group().execute(rust, &details));
    let created = app.create_group().execute(&GroupDetails { display_name: "Mine".into(), ..GroupDetails::default() }, false).unwrap();
    let ChatRef::Group(mine) = created else { unreachable!() };
    app.update_group().execute(mine, &details).unwrap();
    assert_eq!(row(&app, created).title, "Rustaceans");
    refused(app.update_group().execute(mine, &GroupDetails::default()));
}

#[test]
fn inviting_a_member_follows_the_role_rules() {
    let (_, app) = loaded();
    let (ChatRef::Group(rust), ChatRef::Group(news), ChatRef::Direct(mallory)) = (ids::RUST, ids::NEWS, ids::MALLORY) else { unreachable!() };
    app.invite_member().execute(rust, mallory, Role::Member).unwrap();
    refused(app.invite_member().execute(rust, mallory, Role::Owner));
    refused(app.invite_member().execute(news, mallory, Role::Member));
}

// ---------------------------------------------------------------- tags, reports, copying

#[test]
fn tags_are_created_with_a_unique_name_and_deleted_from_the_rows() {
    let (_, app) = loaded();
    app.edit_tags().create(Some(" "), " work ").unwrap();
    let tag = app.store().read(|state| state.tags.iter().find(|tag| tag.text == "work").map(|tag| tag.id)).unwrap();
    refused(app.edit_tags().create(None, "work"));
    refused(app.edit_tags().create(None, " "));
    app.change_chat().execute(ids::BOB, ChatChange::Tags(vec![tag])).unwrap();
    app.edit_tags().delete(tag).unwrap();
    assert!(app.store().read(|state| state.tags.iter().all(|known| known.id != tag)));
    assert!(!row(&app, ids::BOB).tags.contains(&tag));
}

#[test]
fn only_others_messages_are_reported() {
    let (_, app) = opened(ids::RUST);
    let ChatRef::Group(rust) = ids::RUST else { unreachable!() };
    let theirs = find(&app, |m| m.direction() == caute_domain::Direction::Received && m.is_message());
    app.report_message().execute(rust, theirs.id, "spam", " no ").unwrap();
    if let Some(mine) = messages(&app).into_iter().find(|m| m.direction() == caute_domain::Direction::Sent && m.is_message()) {
        refused(app.report_message().execute(rust, mine.id, "spam", ""));
    }
    missing(app.report_message().execute(rust, MessageId(999_999), "spam", ""));
}

#[test]
fn copied_text_reaches_the_clipboard() {
    let (backend, app) = loaded();
    app.copy_text().execute("hello").unwrap();
    assert_eq!(backend.clipboard_text().as_deref(), Some("hello"));
}

// ---------------------------------------------------------------- settings: servers, lifetime, console, front-end settings

#[test]
fn servers_are_saved_only_when_the_core_finds_no_problem() {
    let (_, app) = loaded();
    let servers = app.queries().servers().unwrap();
    app.change_servers().save(&servers).unwrap();
    let mut broken = servers.clone();
    broken.iter_mut().for_each(|server| server.enabled = false);
    refused(app.change_servers().save(&broken));
    refused(app.change_servers().accept_conditions(&[]));
    assert!(app.change_servers().test(&servers[0].address).is_ok());
}

#[test]
fn the_profile_lifetime_needs_a_time() {
    let (_, app) = loaded();
    app.set_profile_lifetime().execute(Some(86_400)).unwrap();
    assert_eq!(app.queries().profile_lifetime().unwrap(), Some(86_400));
    refused(app.set_profile_lifetime().execute(Some(0)));
    app.set_profile_lifetime().execute(None).unwrap();
}

#[test]
fn the_console_refuses_an_empty_command() {
    let (_, app) = loaded();
    refused(app.console().send("  "));
    assert!(app.console().send("/v").is_ok());
}

#[test]
fn a_front_end_writes_only_its_own_settings() {
    let (_, app) = loaded();
    app.save_setting().execute("gui.theme", "dark").unwrap();
    assert_eq!(app.queries().preference("gui.theme").as_deref(), Some("dark"));
    refused(app.save_setting().execute("privacy.encryptLocalFiles", "false"));
}

/// Bob's chat, with a decrypted copy made of its encrypted picture.
fn with_a_decrypted_copy() -> (FakeBackend, Arc<App>) {
    let (backend, app) = opened(ids::BOB);
    let encrypted = find(&app, |m| m.file.as_ref().is_some_and(|f| f.encryption.is_some()));
    app.open_file().execute(ids::BOB, encrypted.id).unwrap();
    assert_eq!(backend.decrypted_copies(), [encrypted.file.unwrap().id]);
    (backend, app)
}

#[test]
fn leaving_a_chat_removes_the_decrypted_copies_of_its_files() {
    let (backend, app) = with_a_decrypted_copy();
    app.open_chat().execute(ids::BOB).unwrap();
    assert_eq!(backend.decrypted_copies().len(), 1, "the same chat again keeps them");
    app.open_chat().execute(ids::CAROL).unwrap();
    assert!(backend.decrypted_copies().is_empty());
}

// review app-1 (usecases/chats.rs:89)
#[test]
fn decrypted_copies_do_not_outlive_the_chat_they_came_from() {
    for removal in [Removal::Clear, Removal::Delete, Removal::DeleteAndNotify] {
        let (backend, app) = with_a_decrypted_copy();
        app.remove_chat().execute(ids::CAROL, removal).unwrap();
        assert_eq!(backend.decrypted_copies().len(), 1, "another chat's removal leaves them alone");
        app.remove_chat().execute(ids::BOB, removal).unwrap();
        assert!(backend.decrypted_copies().is_empty(), "{removal:?}");
    }
}

// review app-1
#[test]
fn leaving_a_chat_removes_copies_of_messages_that_are_no_longer_loaded() {
    let (backend, app) = with_a_decrypted_copy();
    let with_file = find(&app, |m| m.file.as_ref().is_some_and(|f| f.encryption.is_some())).id;
    let oldest = backend.messages(ids::BOB)[0].id;
    app.jump_to_message().execute(ids::BOB, oldest).unwrap();
    assert!(app.store().read(|state| state.message(ids::BOB, with_file).is_none()), "the jump unloaded it");
    app.open_chat().execute(ids::CAROL).unwrap();
    assert!(backend.decrypted_copies().is_empty());
}

// review app-1
#[test]
fn deleting_all_files_deletes_their_decrypted_copies() {
    let backend = FakeBackend::seeded();
    let app = App::new(backend.ports());
    app.unlock().execute(None, false).unwrap();
    app.open_chat().execute(ids::BOB).unwrap();
    let encrypted = find(&app, |m| m.file.as_ref().is_some_and(|f| f.encryption.is_some()));
    app.open_file().execute(ids::BOB, encrypted.id).unwrap();
    assert_eq!(backend.decrypted_copies().len(), 1);
    app.delete_files().execute().unwrap();
    assert!(backend.decrypted_copies().is_empty());
}

#[test]
fn a_picture_is_read_into_memory_for_showing() {
    let (_, app) = opened(ids::BOB);
    let picture = messages(&app).into_iter().filter_map(|m| m.file).find(|f| f.name == "garden.jpg").expect("the seeded picture");
    let bytes = app.queries().file_bytes(&picture).unwrap();
    assert!(bytes.starts_with(b"\x89PNG"));
}

#[test]
fn a_failed_message_is_sent_again_and_only_a_failed_one() {
    let (backend, app) = opened(ids::BOB);
    app.send_message().execute(ids::BOB, text("will *fail*")).unwrap();
    pump(&backend, &app);
    let mut failed = find(&app, |m| m.text.to_plain() == "will fail");
    refused(app.retry_send().execute(ids::BOB, failed.id, "will *fail*"));
    failed.delivery = Delivery::Failed("no server".into());
    app.store().dispatch(&DomainEvent::MessageChanged { chat: ids::BOB, message: failed.clone() });
    let received = find(&app, |m| m.sender != Sender::Me);
    refused(app.retry_send().execute(ids::BOB, received.id, "x"));
    app.retry_send().execute(ids::BOB, failed.id, "will *fail*").unwrap();
    pump(&backend, &app);
    let now = messages(&app);
    assert!(!now.iter().any(|m| m.id == failed.id), "the failed copy is removed");
    let again = now.iter().rev().find(|m| m.text.to_plain() == "will fail").expect("sent again");
    assert!(!matches!(again.delivery, Delivery::Failed(_)));
    missing(app.retry_send().execute(ids::BOB, MessageId(987_654), "x"));
}
