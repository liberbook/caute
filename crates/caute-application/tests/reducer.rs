//! The reducer: what every event does to the state, and what it reports as changed.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;

use caute_application::events::DomainEvent;
use caute_application::state::{AppState, Changes, Store};
use caute_domain::{
    Chat, ChatKind, ChatRef, ChatStats, ContactId, Content, Delivery, FileId, FileTransfer, FormattedText, GroupId,
    Message, MessageId, NotificationMode, Profile, ProfileId, Sender, Tag, TagId, Timestamp, TransferDirection,
    TransferState,
};

const BOB: ChatRef = ChatRef::Direct(ContactId(1));
const CAROL: ChatRef = ChatRef::Direct(ContactId(2));
const GROUP: ChatRef = ChatRef::Group(GroupId(1));

fn chat(chat: ChatRef, title: &str, at: &str) -> Chat {
    Chat {
        image: None,
        chat,
        kind: ChatKind::Direct { ready: true },
        title: title.into(),
        last: None,
        stats: ChatStats::default(),
        updated_at: Timestamp(at.into()),
        favorite: false,
        notifications: NotificationMode::All,
        tags: Vec::new(),
        business: false,
        prepared: false,
    }
}

fn message(id: i64, text: &str, at: &str, delivery: Delivery) -> Message {
    Message {
        id: MessageId(id),
        sender: Sender::Contact,
        sent_at: Timestamp(at.into()),
        ordered_at: Timestamp(at.into()),
        content: Content::Text,
        text: FormattedText::plain(text),
        delivery,
        edited: false,
        deletion: None,
        quote: None,
        file: None,
        reactions: Vec::new(),
        disappears_after: None,
        forwarded: false,
        mentions_me: false,
        editable: false,
        deletable_for_everyone: false,
    }
}

fn with_file(mut message: Message) -> Message {
    message.file = Some(FileTransfer {
        id: FileId(9),
        name: "a.pdf".into(),
        size: 100,
        direction: TransferDirection::Receiving,
        state: TransferState::Offered,
        local_path: None,
        encryption: None,
    });
    message
}

/// Two chats (Carol newer than Bob), Bob's open with messages 10 and 20.
fn state() -> AppState {
    let mut state = AppState::default();
    state.apply(&DomainEvent::ChatList {
        chats: vec![chat(BOB, "Bob", "2026-01-01T10:00:00Z"), chat(CAROL, "Carol", "2026-01-02T10:00:00Z")],
        tags: vec![Tag { id: TagId(1), emoji: None, text: "Friends".into() }],
    });
    state.open_chat(BOB);
    state.apply(&DomainEvent::PageLoaded {
        chat: BOB,
        messages: vec![
            message(10, "ten", "2026-01-01T09:00:00Z", Delivery::Read),
            with_file(message(20, "twenty", "2026-01-01T10:00:00Z", Delivery::Unread)),
        ],
        reached_start: false,
    });
    state
}

fn open_ids(state: &AppState) -> Vec<i64> {
    state.open.as_ref().map(|open| open.messages.iter().map(|m| m.id.0).collect()).unwrap_or_default()
}

#[test]
fn profiles_replace_the_list() {
    let mut state = AppState::default();
    let profile = Profile {
        image: None,
        id: ProfileId(1),
        display_name: "alice".into(),
        full_name: String::new(),
        active: true,
        hidden: false,
        notifications: true,
    };
    assert_eq!(state.apply(&DomainEvent::Profiles(vec![profile.clone()])), Changes::PROFILES);
    assert_eq!(state.active_profile(), Some(&profile));
}

#[test]
fn chat_list_is_sorted_and_closes_a_conversation_that_is_gone() {
    let mut state = state();
    assert_eq!(state.chats[0].chat, CAROL, "newest activity first");
    assert_eq!(state.tags.len(), 1);
    let changes =
        state.apply(&DomainEvent::ChatList { chats: vec![chat(CAROL, "Carol", "2026-01-02T10:00:00Z")], tags: Vec::new() });
    assert_eq!(changes, Changes::CHAT_LIST.and(Changes::CONVERSATION));
    assert!(state.open.is_none() && state.tags.is_empty());
    // A reload that keeps the open chat leaves the conversation alone.
    let mut state = self::state();
    let changes = state.apply(&DomainEvent::ChatList { chats: vec![chat(BOB, "Bob", "")], tags: Vec::new() });
    assert_eq!(changes, Changes::CHAT_LIST);
    assert!(state.open.is_some());
}

#[test]
fn chat_changed_updates_a_row_or_adds_one_and_reorders() {
    let mut state = state();
    let renamed = chat(BOB, "Robert", "2026-01-03T10:00:00Z");
    assert_eq!(state.apply(&DomainEvent::ChatChanged(renamed)), Changes::CHAT_LIST.and(Changes::CONVERSATION));
    assert_eq!((state.chats.len(), state.chats[0].title.as_str()), (2, "Robert"));
    let new = chat(GROUP, "Group", "2026-01-04T10:00:00Z");
    assert_eq!(state.apply(&DomainEvent::ChatChanged(new)), Changes::CHAT_LIST);
    assert_eq!((state.chats.len(), state.chats[0].chat), (3, GROUP));
}

#[test]
fn chat_removed_drops_the_row_and_closes_it_when_open() {
    let mut state = state();
    assert_eq!(state.apply(&DomainEvent::ChatRemoved { chat: CAROL, replaced_by: None }), Changes::CHAT_LIST);
    assert!(state.chat(CAROL).is_none() && state.open.is_some());
    let changes = state.apply(&DomainEvent::ChatRemoved { chat: BOB, replaced_by: Some(CAROL) });
    assert_eq!(changes, Changes::CHAT_LIST.and(Changes::CONVERSATION));
    assert!(state.chats.is_empty() && state.open.is_none());
}

#[test]
fn messages_added_update_preview_counters_order_and_the_open_conversation() {
    let mut state = state();
    let mut mention = message(30, "hi @alice", "2026-01-05T10:00:00Z", Delivery::Unread);
    mention.mentions_me = true;
    let read = message(31, "seen", "2026-01-05T10:01:00Z", Delivery::Read);
    let changes = state.apply(&DomainEvent::MessagesAdded { chat: BOB, messages: vec![mention, read] });
    assert_eq!(changes, Changes::CHAT_LIST.and(Changes::CONVERSATION));
    let row = state.chat(BOB).unwrap();
    assert_eq!(row.last.as_ref().unwrap().id, MessageId(31));
    assert_eq!((row.stats.unread, row.stats.unread_mentions), (1, 1));
    assert_eq!(row.updated_at.0, "2026-01-05T10:01:00Z");
    assert_eq!(state.chats[0].chat, BOB, "the chat moved to the top");
    assert_eq!(open_ids(&state), [10, 20, 30, 31]);
    assert_eq!(state.unread_total(), 1);

    // A chat that is not open only changes the list.
    let other = message(40, "lunch?", "2026-01-06T10:00:00Z", Delivery::Unread);
    assert_eq!(state.apply(&DomainEvent::MessagesAdded { chat: CAROL, messages: vec![other] }), Changes::CHAT_LIST);
    assert_eq!(open_ids(&state), [10, 20, 30, 31]);
    // Nothing added, nothing changed; an unknown chat is ignored.
    assert_eq!(state.apply(&DomainEvent::MessagesAdded { chat: BOB, messages: Vec::new() }), Changes::NONE);
    let stray = message(50, "?", "", Delivery::Unread);
    assert_eq!(state.apply(&DomainEvent::MessagesAdded { chat: GROUP, messages: vec![stray] }), Changes::NONE);
}

#[test]
fn an_older_message_does_not_replace_a_newer_preview() {
    let mut state = state();
    let newer = message(60, "newer", "2026-01-07T10:00:00Z", Delivery::Read);
    state.apply(&DomainEvent::MessagesAdded { chat: BOB, messages: vec![newer] });
    let older = message(15, "older", "2026-01-01T09:30:00Z", Delivery::Read);
    state.apply(&DomainEvent::MessagesAdded { chat: BOB, messages: vec![older] });
    assert_eq!(state.chat(BOB).unwrap().last.as_ref().unwrap().id, MessageId(60));
    assert_eq!(open_ids(&state), [10, 15, 20, 60], "merged in order of id");
}

#[test]
fn message_changed_replaces_the_message_and_the_preview() {
    let mut state = state();
    let added = message(30, "frist", "2026-01-05T10:00:00Z", Delivery::Read);
    state.apply(&DomainEvent::MessagesAdded { chat: BOB, messages: vec![added.clone()] });
    let mut fixed = added;
    fixed.text = FormattedText::plain("first");
    fixed.edited = true;
    let changes = state.apply(&DomainEvent::MessageChanged { chat: BOB, message: fixed.clone() });
    assert_eq!(changes, Changes::CHAT_LIST.and(Changes::CONVERSATION));
    assert_eq!(state.message(BOB, MessageId(30)), Some(&fixed));
    assert_eq!(state.chat(BOB).unwrap().last.as_ref(), Some(&fixed));
    // Not the preview: only the conversation changes. Not loaded: nothing does.
    let ten = message(10, "TEN", "2026-01-01T09:00:00Z", Delivery::Read);
    assert_eq!(state.apply(&DomainEvent::MessageChanged { chat: BOB, message: ten }), Changes::CONVERSATION);
    let unknown = message(99, "?", "", Delivery::Read);
    assert_eq!(state.apply(&DomainEvent::MessageChanged { chat: CAROL, message: unknown }), Changes::NONE);
}

#[test]
fn messages_removed_leave_the_conversation_and_fix_the_preview() {
    let mut state = state();
    let added = message(30, "last", "2026-01-05T10:00:00Z", Delivery::Read);
    state.apply(&DomainEvent::MessagesAdded { chat: BOB, messages: vec![added] });
    let changes = state.apply(&DomainEvent::MessagesRemoved { chat: BOB, ids: vec![MessageId(30), MessageId(10)] });
    assert_eq!(changes, Changes::CHAT_LIST.and(Changes::CONVERSATION));
    assert_eq!(open_ids(&state), [20]);
    assert_eq!(state.chat(BOB).unwrap().last.as_ref().unwrap().id, MessageId(20), "the preview falls back");
    assert_eq!(state.apply(&DomainEvent::MessagesRemoved { chat: CAROL, ids: vec![MessageId(1)] }), Changes::NONE);
}

#[test]
fn file_progress_moves_the_transfer_of_a_loaded_message() {
    let mut state = state();
    let running = TransferState::Running { done: 40, total: 100 };
    let event = |message, file| DomainEvent::FileProgress { chat: BOB, message, file, state: running.clone() };
    assert_eq!(state.apply(&event(MessageId(20), FileId(9))), Changes::CONVERSATION);
    let file = state.message(BOB, MessageId(20)).unwrap().file.clone().unwrap();
    assert_eq!((file.percent(), file.state), (Some(40), running.clone()));
    assert_eq!(state.apply(&event(MessageId(20), FileId(1))), Changes::NONE, "another file");
    assert_eq!(state.apply(&event(MessageId(10), FileId(9))), Changes::NONE, "a message without a file");
    assert_eq!(state.apply(&event(MessageId(77), FileId(9))), Changes::NONE, "a message not loaded");
}

#[test]
fn chat_read_clears_counters_and_marks_loaded_messages_read() {
    let mut state = state();
    state.update_chat(BOB, |row| {
        row.stats = ChatStats { unread: 4, unread_mentions: 1, marked_unread: true, reports: 2 };
    });
    assert_eq!(state.apply(&DomainEvent::ChatRead(BOB)), Changes::CHAT_LIST.and(Changes::CONVERSATION));
    // Reading the chat does not put the waiting reports away.
    assert_eq!(state.chat(BOB).unwrap().stats, ChatStats { reports: 2, ..ChatStats::default() });
    assert!(state.open.as_ref().unwrap().messages.iter().all(|m| !m.is_unread()));
    assert_eq!(state.apply(&DomainEvent::ChatRead(CAROL)), Changes::CHAT_LIST);
    assert_eq!(state.apply(&DomainEvent::ChatRead(GROUP)), Changes::NONE);
}

#[test]
fn unread_changed_sets_the_counters() {
    let mut state = state();
    let event = DomainEvent::UnreadChanged { chat: CAROL, unread: 7, marked_unread: true };
    assert_eq!(state.apply(&event), Changes::CHAT_LIST);
    let row = state.chat(CAROL).unwrap();
    assert!(row.stats.unread == 7 && row.stats.marked_unread && row.is_unread());
    assert_eq!(state.unread_total(), 7);
    state.update_chat(CAROL, |row| row.notifications = NotificationMode::Muted);
    assert_eq!(state.unread_total(), 0, "muted chats are not counted");
}

#[test]
fn page_loaded_merges_into_the_open_conversation_only() {
    let mut state = AppState::default();
    state.apply(&DomainEvent::ChatList { chats: vec![chat(BOB, "Bob", "")], tags: Vec::new() });
    assert_eq!(state.open_chat(BOB), Changes::CONVERSATION);
    assert!(state.open.as_ref().unwrap().loading);
    let page = |ids: &[i64], reached_start| DomainEvent::PageLoaded {
        chat: BOB,
        messages: ids.iter().map(|id| message(*id, "m", "", Delivery::Read)).collect(),
        reached_start,
    };
    assert_eq!(state.apply(&page(&[30, 40], false)), Changes::CONVERSATION);
    let open = state.open.clone().unwrap();
    assert!(!open.loading && !open.reached_start);
    assert_eq!(state.apply(&page(&[10, 20, 30], true)), Changes::CONVERSATION);
    assert_eq!(open_ids(&state), [10, 20, 30, 40], "older page goes first, known messages are not doubled");
    assert!(state.open.as_ref().unwrap().reached_start);
    assert!(state.apply(&page(&[], false)).conversation && state.open.as_ref().unwrap().reached_start, "the start stays reached");
    let other = DomainEvent::PageLoaded { chat: CAROL, messages: Vec::new(), reached_start: true };
    assert_eq!(state.apply(&other), Changes::NONE);
    assert_eq!(state.close_chat(), Changes::CONVERSATION);
    assert_eq!(state.apply(&page(&[1], true)), Changes::NONE);
}

#[test]
fn network_call_and_problem() {
    let mut state = AppState::default();
    assert_eq!(state.apply(&DomainEvent::Network { connected: 2, total: 3 }), Changes::NETWORK);
    assert_eq!(state.network, (2, 3));
    let call = DomainEvent::IncomingCall { contact: ContactId(1), name: "Bob".into(), video: false };
    let before = state.clone();
    assert_eq!(state.apply(&call), Changes::NONE);
    assert_eq!(state, before, "calls are for the call handler, not the state");
    assert_eq!(state.apply(&DomainEvent::Problem("relay down".into())), Changes::NOTICE);
    assert_eq!(state.notice.as_deref(), Some("relay down"));
}

#[test]
fn the_store_tells_observers_only_about_real_changes() {
    let store = Store::new();
    let seen = Arc::new(AtomicU32::new(0));
    let counter = Arc::clone(&seen);
    store.subscribe(move |changes| {
        assert!(changes.any());
        counter.fetch_add(1, Ordering::Relaxed);
    });
    store.dispatch(&DomainEvent::Network { connected: 1, total: 1 });
    store.dispatch(&DomainEvent::ChatRead(BOB));
    store.dispatch(&DomainEvent::Notice("hello".into()));
    // An event that changes nothing tells nobody.
    store.dispatch(&DomainEvent::PageRequested(BOB));
    assert_eq!(seen.load(Ordering::Relaxed), 2);
    assert_eq!(store.read(|state| state.network), (1, 1));
    assert_eq!(store.snapshot().notice.as_deref(), Some("hello"));
}

#[test]
fn messages_stand_in_the_cores_order_which_is_not_always_the_order_of_sending() {
    // A message sent earlier that arrives later stands after what was
    // written meanwhile, as the chat core lists it; loading older messages
    // is anchored on the first one, so the first must be the core's first.
    let mut state = AppState::default();
    state.apply(&DomainEvent::ChatList { chats: vec![chat(BOB, "Bob", "2026-12-21T10:00:00Z")], tags: Vec::new() });
    state.open_chat(BOB);
    let mut late = message(10, "sent early, arrived late", "2026-12-21T10:00:09Z", Delivery::Read);
    late.ordered_at = Timestamp("2026-12-21T10:00:19.000000000Z".into());
    let mut own = message(9, "written meanwhile", "2026-12-21T10:00:18Z", Delivery::Read);
    own.ordered_at = Timestamp("2026-12-21T10:00:18.000000000Z".into());
    state.apply(&DomainEvent::PageLoaded { chat: BOB, messages: vec![own.clone(), late.clone()], reached_start: false });
    let ids = |state: &AppState| state.open.as_ref().unwrap().messages.iter().map(|m| m.id.0).collect::<Vec<_>>();
    assert_eq!(ids(&state), [9, 10]);
    // An older page goes in front, whatever its sending times say.
    let mut older = message(8, "older", "2026-12-21T10:00:30Z", Delivery::Read);
    older.ordered_at = Timestamp("2026-12-21T10:00:12.000000000Z".into());
    state.apply(&DomainEvent::PageLoaded { chat: BOB, messages: vec![older], reached_start: true });
    assert_eq!(ids(&state), [8, 9, 10]);
    // The same page again changes nothing.
    state.apply(&DomainEvent::PageLoaded { chat: BOB, messages: vec![own, late], reached_start: false });
    assert_eq!(ids(&state), [8, 9, 10]);
    // The preview follows the order too.
    assert_eq!(state.chat(BOB).unwrap().last, None);
    let mut newest = message(11, "newest", "2026-12-21T10:00:01Z", Delivery::Read);
    newest.ordered_at = Timestamp("2026-12-21T10:00:20.000000000Z".into());
    state.apply(&DomainEvent::MessagesAdded { chat: BOB, messages: vec![newest] });
    assert_eq!(state.chat(BOB).unwrap().last.as_ref().unwrap().id, MessageId(11));
    assert_eq!(ids(&state), [8, 9, 10, 11]);
}

// review app-6 (state.rs:333)
#[test]
fn a_cleared_chat_is_empty_and_read() {
    let mut state = state();
    state.update_chat(BOB, |row| row.stats = ChatStats { unread: 3, unread_mentions: 1, marked_unread: true, reports: 2 });
    // Cleared while the user had jumped back in time.
    state.open.as_mut().unwrap().detached = true;
    state.apply(&DomainEvent::ChatCleared(BOB));
    assert_eq!(state.chat(BOB).unwrap().stats, ChatStats::default());
    assert_eq!(state.unread_total(), 0);
    assert!(open_ids(&state).is_empty());
    // Nothing newer is left to load: what arrives now is shown.
    state.apply(&DomainEvent::MessagesAdded { chat: BOB, messages: vec![message(30, "new", "2026-01-03T10:00:00Z", Delivery::Unread)] });
    assert_eq!(open_ids(&state), [30]);
    assert_eq!(state.chat(BOB).unwrap().stats.unread, 1);
}

// review app-7 (usecases/chats.rs:206): in a group a message is placed by the
// time it was sent, so one that was long on its way belongs between older ones.
#[test]
fn a_late_message_is_shown_only_between_loaded_messages() {
    let late = |id, at: &str| DomainEvent::MessagesAdded { chat: BOB, messages: vec![message(id, "late", at, Delivery::Unread)] };
    let mut state = state(); // 10 (09:00) and 20 (10:00) are loaded, older ones are not
    state.apply(&late(30, "2026-01-01T09:30:00Z"));
    assert_eq!(open_ids(&state), [10, 30, 20]);
    // Shown first it would become the start of the next older page, and what
    // lies between it and 10 would never be loaded. That page brings it.
    state.apply(&late(31, "2026-01-01T07:00:00Z"));
    assert_eq!(open_ids(&state), [10, 30, 20]);
    assert_eq!(state.chat(BOB).unwrap().stats.unread, 2, "counted all the same");
    state.open.as_mut().unwrap().reached_start = true;
    state.apply(&late(32, "2026-01-01T07:30:00Z"));
    assert_eq!(open_ids(&state), [32, 10, 30, 20], "nothing older is left to load");
    // Not loaded to the end: loading forward starts after 20 and would not
    // bring what belongs before it.
    state.open.as_mut().unwrap().detached = true;
    state.apply(&late(33, "2026-01-01T09:45:00Z"));
    state.apply(&late(34, "2026-01-01T11:00:00Z"));
    assert_eq!(open_ids(&state), [32, 10, 30, 33, 20]);
}
