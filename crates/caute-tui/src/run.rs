//! The event loop: input and wake-ups in, intents to the presenter, a redraw
//! when something changed. It sleeps in `recv` otherwise - no polling.

use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use caute_application::App;
use caute_presentation::conversation::Row;
use caute_presentation::keymode::{Key, KeyPress};
use caute_presentation::{ClockInfo, Context, Focus, Intent, MessageAction, Presenter, TextEdit, TimeZone};

use crate::keys::{map_key, KeyAction};
use crate::terminal::{repaint, Screen, TerminalGuard};
use crate::ui::{self, Hit, ViewState};

enum UiEvent {
    Input(Event),
    InputFailed(io::Error),
    /// The store or a worker has something new to show.
    Wake,
}

/// Reads the terminal on its own thread, so the loop can wait for input and
/// for wake-ups in one place.
fn spawn_input(events: Sender<UiEvent>) -> io::Result<()> {
    std::thread::Builder::new().name("tui-input".to_owned()).spawn(move || loop {
        let event = match event::read() {
            Ok(event) => UiEvent::Input(event),
            Err(error) => {
                let _ = events.send(UiEvent::InputFailed(error));
                return;
            }
        };
        if events.send(event).is_err() {
            return;
        }
    })?;
    Ok(())
}

/// Keys that arrive together are text, not commands: nobody presses three
/// keys within one turn of the loop, but a paste into a terminal without
/// bracketed paste (or a script) does. Returns the text when `keys` are such
/// a burst.
///
/// * Where keys are commands, three printable keys are enough.
/// * Where text is typed anyway, it takes eight: only then is an Enter among
///   them surely part of the text and not the user's "send".
/// * `continuing`: the batch follows a burst closely and is its remainder.
/// * One key repeated is a held key, not text.
fn burst_text(keys: &[KeyEvent], takes_text: bool, continuing: bool) -> Option<String> {
    let mut text = String::new();
    for key in keys {
        if key.modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) {
            return None;
        }
        match key.code {
            KeyCode::Char(c) => text.push(c),
            KeyCode::Enter => text.push('\n'),
            KeyCode::Tab => text.push('\t'),
            _ => return None,
        }
    }
    let printable = text.chars().filter(|c| !c.is_control()).count();
    let needed = match (continuing, takes_text) {
        (true, _) => 1,
        (false, true) => 8,
        (false, false) => 3,
    };
    let mut chars = text.chars();
    let held = chars.next().is_some_and(|first| chars.all(|c| c == first));
    if printable < needed || (held && !continuing) {
        return None;
    }
    // The line break a pasted line ends with is not part of what was meant.
    Some(text.strip_suffix('\n').map_or(text.clone(), str::to_owned))
}

/// How long after a burst more keys still count as its remainder.
const BURST_TAIL: Duration = Duration::from_millis(40);

/// Runs the user interface until the user quits. The terminal is restored
/// when this returns, with an error too.
pub fn run(app: &Arc<App>, time_zone: TimeZone, mouse: bool, screen: &dyn Fn() -> Screen) -> io::Result<()> {
    let (events, inbox) = channel();
    // One wake-up in the queue is enough, however many changes it stands for.
    let pending = Arc::new(AtomicBool::new(false));
    let (wake_events, wake_pending) = (events.clone(), Arc::clone(&pending));
    let mut presenter = Presenter::new(Arc::clone(app), ClockInfo::now(time_zone.clone()), move || {
        if !wake_pending.swap(true, Ordering::SeqCst) {
            let _ = wake_events.send(UiEvent::Wake);
        }
    });
    presenter.set_front_end(concat!("caute-tui ", env!("CARGO_PKG_VERSION")), false);
    let mut guard = TerminalGuard::enter(mouse, screen)?;
    spawn_input(events)?;
    presenter.start();

    let mut view = ViewState::default();
    let mut redraw = true;
    let mut last_burst: Option<Instant> = None;
    loop {
        if redraw {
            presenter.set_clock(ClockInfo::now(time_zone.clone()));
            if presenter.take_jump() {
                view.show_selected();
            }
            guard.terminal.draw(|frame| ui::draw(frame, &presenter, &mut view))?;
            presenter.set_page_size(view.page);
            ui::report_shown(&mut presenter, &mut view);
            if std::mem::take(&mut view.want_older) {
                presenter.handle(Intent::LoadOlder);
            }
            if std::mem::take(&mut view.want_newer) {
                presenter.handle(Intent::LoadNewer);
            }
        }
        let Ok(first) = inbox.recv() else {
            break;
        };
        redraw = false;
        let mut batch: Vec<UiEvent> = std::iter::once(first).chain(inbox.try_iter()).collect();
        // Text that came as a rush of keys is handed over as text.
        let keys: Vec<KeyEvent> = batch
            .iter()
            .filter_map(|event| match event {
                UiEvent::Input(Event::Key(key)) if key.kind != KeyEventKind::Release => Some(*key),
                _ => None,
            })
            .collect();
        let continuing = last_burst.is_some_and(|at: Instant| at.elapsed() < BURST_TAIL);
        if let Some(text) = burst_text(&keys, presenter.context().takes_text(), continuing) {
            batch.retain(|event| !matches!(event, UiEvent::Input(Event::Key(_))));
            presenter.handle(Intent::Paste(text));
            last_burst = Some(Instant::now());
            redraw = true;
        }
        for event in batch {
            match event {
                UiEvent::Wake => pending.store(false, Ordering::SeqCst),
                UiEvent::InputFailed(error) => return Err(error),
                UiEvent::Input(Event::Resize(..)) => redraw = true,
                UiEvent::Input(Event::FocusGained) => presenter.set_attended(true),
                UiEvent::Input(Event::FocusLost) => presenter.set_attended(false),
                // Esc stops a running script before it means anything else.
                UiEvent::Input(Event::Key(key)) if is_escape(&key) && presenter.press(KeyPress::key(Key::Escape)) => redraw = true,
                UiEvent::Input(Event::Key(key)) => match map_key(key, presenter.context()) {
                    KeyAction::Nothing => {}
                    KeyAction::Redraw => {
                        repaint(&mut guard.terminal)?;
                        redraw = true;
                    }
                    action => {
                        on_key(action, &mut presenter, &mut view);
                        redraw = true;
                    }
                },
                // The presenter knows where pasted text belongs; it is never read as keys.
                UiEvent::Input(Event::Paste(text)) => {
                    presenter.handle(Intent::Paste(text));
                    redraw = true;
                }
                UiEvent::Input(Event::Mouse(mouse)) => redraw |= on_mouse(mouse, &mut presenter, &mut view),
            }
        }
        redraw |= presenter.sync();
        if presenter.should_quit() {
            break;
        }
    }
    Ok(())
}

fn is_escape(key: &KeyEvent) -> bool {
    key.code == KeyCode::Esc && key.kind != KeyEventKind::Release
}

/// The conversation is on screen with no message selected: the page keys
/// then scroll what is shown, like the wheel, instead of selecting.
fn reading(presenter: &Presenter) -> bool {
    matches!(presenter.context(), Context::Conversation | Context::Composer)
        && presenter.conversation().is_some_and(|conversation| conversation.selected.is_none())
}

fn on_key(action: KeyAction, presenter: &mut Presenter, view: &mut ViewState) {
    match action {
        KeyAction::Do(intent) => {
            if intent == Intent::ShowHelp {
                view.help_top = 0;
            }
            // In a sheet the page keys also scroll what is shown, so that a
            // long text below the last choice can be read.
            if matches!(presenter.context(), Context::Sheet | Context::SheetSearch) {
                match intent {
                    Intent::PageDown => view.sheet_top += 10,
                    Intent::PageUp => view.sheet_top = view.sheet_top.saturating_sub(10),
                    _ => {}
                }
            }
            // The lines of the message are those on screen; the presenter
            // knows only the ones the user broke.
            if let (Intent::Edit(way @ (TextEdit::Up | TextEdit::Down)), Context::Composer) = (&intent, presenter.context()) {
                let composer = presenter.composer().filter(|composer| composer.mention.is_none());
                if let Some(at) = composer.and_then(|composer| ui::line_beside(&composer, view, *way == TextEdit::Up)) {
                    presenter.handle(Intent::Edit(TextEdit::SetCursor(at)));
                    return;
                }
            }
            let scroll = &mut view.conversation;
            let page = scroll.height.saturating_sub(2).max(1);
            match intent {
                Intent::PageUp if reading(presenter) => {
                    scroll.from_bottom = (scroll.from_bottom + page).min(scroll.max);
                    return;
                }
                Intent::PageDown if reading(presenter) => {
                    scroll.from_bottom = scroll.from_bottom.saturating_sub(page);
                    return;
                }
                // Scrolled back and nothing selected: selecting starts with
                // what is in view, not with the newest message far below.
                Intent::Up | Intent::Edit(TextEdit::Up) if scroll.from_bottom > 0 && reading(presenter) => {
                    let empty = presenter.composer().is_none_or(|composer| composer.text.is_empty());
                    if let (true, Some(message)) = (empty || presenter.context() == Context::Conversation, scroll.last_visible) {
                        presenter.handle(Intent::SelectMessage(message));
                        return;
                    }
                }
                // The end of the conversation, wherever the view was.
                Intent::Bottom | Intent::Activate if reading(presenter) => scroll.from_bottom = 0,
                _ => {}
            }
            presenter.handle(intent);
        }
        KeyAction::SelectedChatInfo => {
            let list = presenter.chat_list();
            if let Some(row) = list.selected.and_then(|index| list.rows.get(index)) {
                presenter.handle(Intent::ShowChatInfo(Some(row.chat)));
            }
        }
        KeyAction::FileKey => {
            // One key for "get it" and "open it": whichever the file allows now.
            let actions = presenter.conversation().and_then(|conversation| {
                conversation.rows.into_iter().find_map(|row| match row {
                    Row::Message(message) if message.selected => Some(message.file.map(|f| f.actions).unwrap_or_default()),
                    _ => None,
                })
            });
            let action = match actions {
                Some(actions) if actions.contains(&MessageAction::ReceiveFile) => MessageAction::ReceiveFile,
                _ => MessageAction::OpenFile,
            };
            presenter.handle(Intent::Message(action));
        }
        KeyAction::HelpScroll(by) => view.help_top = view.help_top.saturating_add_signed(by as isize),
        KeyAction::Redraw | KeyAction::Nothing => {}
    }
}

/// Turns a click or a turn of the wheel into intents or scrolling. Returns
/// true when the screen should be drawn again.
fn on_mouse(mouse: MouseEvent, presenter: &mut Presenter, view: &mut ViewState) -> bool {
    let hit = view.hit(mouse.column, mouse.row).cloned();
    match mouse.kind {
        MouseEventKind::Down(MouseButton::Left) => {
            let intent = match hit {
                Some(Hit::Chat(chat)) => Intent::OpenChat(chat),
                Some(Hit::Button(intent)) => intent,
                Some(Hit::Message(message)) => Intent::SelectMessage(message),
                Some(Hit::Composer) => Intent::Focus(Focus::Composer),
                Some(Hit::ListPane) => Intent::Focus(Focus::ChatList),
                Some(Hit::ConversationPane) => Intent::Focus(Focus::Conversation),
                Some(Hit::LayerLine(index)) => Intent::Pick(index),
                Some(Hit::Outside) => Intent::Back,
                Some(Hit::Layer) | None => return false,
            };
            presenter.handle(intent);
            true
        }
        MouseEventKind::Down(MouseButton::Right) => {
            match hit {
                Some(Hit::Chat(chat)) => {
                    presenter.handle(Intent::SelectChat(chat));
                    presenter.handle(Intent::ShowChatMenu(Some(chat)));
                }
                Some(Hit::Message(message)) => {
                    presenter.handle(Intent::SelectMessage(message));
                    presenter.handle(Intent::ShowMessageMenu);
                }
                _ => return false,
            }
            true
        }
        MouseEventKind::ScrollUp | MouseEventKind::ScrollDown => {
            let up = mouse.kind == MouseEventKind::ScrollUp;
            match hit {
                Some(Hit::Chat(_) | Hit::ListPane | Hit::Button(_)) => {
                    view.list_top = if up { view.list_top.saturating_sub(2) } else { view.list_top + 2 };
                }
                Some(Hit::Message(_) | Hit::ConversationPane | Hit::Composer) => {
                    let scroll = &mut view.conversation;
                    scroll.from_bottom =
                        if up { (scroll.from_bottom + 3).min(scroll.max) } else { scroll.from_bottom.saturating_sub(3) };
                }
                Some(Hit::LayerLine(_) | Hit::Layer | Hit::Outside) if presenter.context() == Context::Help => {
                    view.help_top = if up { view.help_top.saturating_sub(3) } else { view.help_top + 3 };
                }
                Some(Hit::LayerLine(_) | Hit::Layer | Hit::Outside) => {
                    presenter.handle(if up { Intent::Up } else { Intent::Down });
                }
                None => return false,
            }
            true
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(text: &str) -> Vec<KeyEvent> {
        text.chars()
            .map(|c| match c {
                '\n' => KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
                c => KeyEvent::new(KeyCode::Char(c), if c.is_uppercase() { KeyModifiers::SHIFT } else { KeyModifiers::NONE }),
            })
            .collect()
    }

    #[test]
    fn keys_that_arrive_together_are_text() {
        // Where keys are commands, a few of them at once are a paste.
        assert_eq!(burst_text(&keys("spq"), false, false).as_deref(), Some("spq"));
        assert_eq!(burst_text(&keys("Hi there\n"), false, false).as_deref(), Some("Hi there"));
        assert_eq!(burst_text(&keys("sp"), false, false), None, "two keys can be a fast hand");
        assert_eq!(burst_text(&keys("jjjj"), false, false), None, "a held key repeats");
        // In a text field typing is typing; only a long rush is a paste, and then its Enter is text.
        assert_eq!(burst_text(&keys("ok\n"), true, false), None);
        assert_eq!(burst_text(&keys("two lines\nof text\n"), true, false).as_deref(), Some("two lines\nof text"));
        // What follows a burst closely belongs to it, however short.
        assert_eq!(burst_text(&keys("q"), false, true).as_deref(), Some("q"));
        // Anything that is not text makes the batch keys again.
        let mut mixed = keys("abc");
        mixed.push(KeyEvent::new(KeyCode::Up, KeyModifiers::NONE));
        assert_eq!(burst_text(&mixed, false, false), None);
        let ctrl = [KeyEvent::new(KeyCode::Char('q'), KeyModifiers::CONTROL); 3];
        assert_eq!(burst_text(&ctrl, false, false), None);
        assert_eq!(burst_text(&[], false, true), None);
    }

    // review shell.rs:477, the same in this client
    #[test]
    fn up_and_down_walk_the_lines_of_a_wrapped_message() {
        use caute_application::testing::{ids, FakeBackend};
        let app = App::new(FakeBackend::seeded().ports());
        let clock = ClockInfo { today: "2026-12-21".into(), zone: 0.into(), now: None };
        let mut presenter = Presenter::new(Arc::clone(&app), clock, || {});
        presenter.start();
        presenter.wait_idle();
        presenter.handle(Intent::OpenChat(ids::CAROL));
        presenter.wait_idle();
        let text = "many words that fill the line ".repeat(8);
        presenter.handle(Intent::Edit(TextEdit::Insert(text.clone())));
        let mut view = ViewState::default();
        let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(100, 30)).unwrap();
        let mut key = |presenter: &mut Presenter, code: KeyCode| {
            terminal.draw(|frame| ui::draw(frame, presenter, &mut view)).unwrap();
            let action = map_key(KeyEvent::new(code, KeyModifiers::NONE), presenter.context());
            on_key(action, presenter, &mut view);
        };
        let cursor = |presenter: &Presenter| presenter.composer().unwrap().cursor;
        key(&mut presenter, KeyCode::Up);
        assert_eq!(presenter.context(), Context::Composer, "one line up, still in the text");
        let up = cursor(&presenter);
        assert!(up < text.len() && up > 0, "{up}");
        key(&mut presenter, KeyCode::Down);
        assert!(cursor(&presenter) > up);
        key(&mut presenter, KeyCode::Up);
        assert_eq!(cursor(&presenter), up, "the column is kept");
        // From the first line it leaves for the messages, as before.
        for _ in 0..8 {
            key(&mut presenter, KeyCode::Up);
        }
        assert_eq!(presenter.context(), Context::Conversation);
        assert_eq!(presenter.composer().unwrap().text, text);
        app.shutdown();
    }
}
