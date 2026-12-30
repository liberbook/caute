//! The shell of the window front end: it owns the presenter, turns what
//! widgets report into intents, and - in [`Shell::reconcile`], the one place
//! that does it - brings the widget tree in line with the view models.
//!
//! The tree is changed by difference: what the view models said last time
//! is kept ([`Drawn`]) and only parts whose view model changed are built
//! again. The two lists are changed row by row (see [`crate::rows`]).
//!
//! It needs no window: the tests and `--render` drive it over a headless
//! [`Ui`].

use std::collections::HashMap;
use std::rc::Rc;
use std::path::PathBuf;
use std::sync::Arc;

use caute_application::App;
use caute_domain::{ChatRef, MessageId};
use caute_presentation::chat_list::FilterChip;
use caute_presentation::composer::ComposerView;
use caute_presentation::conversation::{ConversationView, Row, SearchView};
use caute_presentation::files::BrowsePurpose;
use caute_presentation::modal::{Modal, SheetLine};
use caute_presentation::{
    ClockInfo, Context, Focus, Intent, MessageAction, Presenter, Screen, SpellingIntent, StatusView, TextEdit, TextInput, UnlockStage,
};
use caute_ui::draw::{Point, Rect};
use caute_ui::{
    Anchor, Button, Event, Id, ImageSource, KeyEvent, Label, LayerId, LayerKind, Mods, Pressable, RowAlign, ScrollArea,
    Slot, Ui, VirtualList, Widget,
};

use crate::keys::{map_key, Hints, KeyAction, ViewCommand};
use crate::msg::{self, field_widget, FieldId, LayerIds, Msg};
use crate::pictures::{Pictures, Readable};
use crate::rows::{diff, Op};
use crate::script::Script;
use crate::text_sync::edits;
use crate::view::style::{self, Prompt, Status, Style};
use crate::view::{self, Shared, W};

#[path = "appearance.rs"]
mod appearance;

/// The preference keys of this front end.
pub use caute_presentation::appearance::PREF_THEME;
pub const PREF_DIVIDER: &str = "gui.list_width";

/// Rows from the top of the loaded messages at which older ones are asked for.
const LOAD_OLDER_WITHIN: usize = 8;
/// How long a notice is shown at least.
const NOTICE_MIN: std::time::Duration = std::time::Duration::from_secs(4);

/// Rows from the end of the loaded messages at which newer ones are asked
/// for, while the conversation does not reach its newest message.
const LOAD_NEWER_WITHIN: usize = 4;

type Field = caute_ui::TextInput<Msg>;
type List = VirtualList<Msg>;

/// What the shell wants from its window.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Effects {
    pub title: Option<String>,
    /// Draw the user's eye to the window: something arrived while it was in the background.
    pub attention: bool,
    pub exit: bool,
    /// The number of unread messages changed to this.
    pub unread: Option<u32>,
}

/// How the shell starts.
#[derive(Default)]
pub struct Options {
    pub dark: bool,
    /// Width of the chat list in logical pixels.
    pub divider: f32,
    /// A style and key mode asked for on the command line (for this run).
    pub style: Option<caute_presentation::UiStyle>,
    pub keys: Option<caute_presentation::KeyMode>,
    pub time_zone: caute_presentation::TimeZone,
    pub script: Script,
    /// Called when a chat was opened and its messages are there (the demo
    /// dresses its sample data up with it).
    pub chat_opened: Option<Box<dyn Fn(ChatRef)>>,
    /// Unused: pictures are read through the presenter's `FileReader` on every
    /// backend. Kept only because `main.rs` (owned elsewhere) still sets it.
    #[allow(dead_code)]
    pub readable: Option<Readable>,
    /// The window can keep running in a system tray when it is closed.
    pub tray: bool,
}

impl std::fmt::Debug for Options {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Options").field("dark", &self.dark).field("script", &self.script).finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
enum ScreenKind {
    #[default]
    None,
    Unlock(UnlockStage),
    FirstProfile,
    Main,
    Stopped,
}

/// What of the conversation is on screen besides its rows.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ConversationDrawn {
    chat: ChatRef,
    /// Title, subtitle and picture.
    head: (String, String, Option<String>),
    /// Whether the search bar is shown, its status line, and how many messages are marked.
    bars: (Option<String>, usize),
    empty: Option<String>,
    /// The message, not its row: rows get other numbers when older messages load.
    selected: Option<MessageId>,
}

/// What of the composer is on screen.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ComposerDrawn {
    /// Why nothing can be written, with the chat's prompt; `None` when one can write.
    closed: Option<(String, Option<(String, Intent)>)>,
    extras: ComposerView,
    /// The prompt the composer was built with (a style may draw it).
    prompt: Prompt,
}

/// What the widgets show now: the view models as they were last drawn.
#[derive(Debug, Default)]
struct Drawn {
    screen: ScreenKind,
    chips: Vec<FilterChip>,
    filters: Vec<FilterChip>,
    chips_width: f32,
    list_empty: Option<String>,
    list_cursor: Option<usize>,
    conversation: Option<ConversationDrawn>,
    composer: Option<ComposerDrawn>,
    status: Option<Status>,
    title: String,
    unread: u32,
    focus: Option<Id>,
    jump: bool,
    /// The loaded messages did not reach the newest one at the last reconcile.
    detached: bool,
    /// "Jump to newest" was asked while the newest messages were not
    /// loaded: once they are, the list shows its end (not the unread line).
    want_end: bool,
    /// The chat the `chat_opened` hook was last called for.
    hooked: Option<ChatRef>,
}

/// A layer on screen and the modal it shows.
struct Shown {
    modal: Modal,
    layer: LayerId,
}

pub struct Shell {
    presenter: Presenter,
    /// The style the window is drawn in, from the setting (the Strategy).
    style: Rc<dyn Style>,
    /// The style, keys and colours the widgets were built for.
    appearance: Option<caute_presentation::Appearance>,
    options: Options,
    shared: Shared,
    drawn: Drawn,
    layers: Vec<Shown>,
    /// What the presenter holds of each text field on screen, as far as
    /// this side knows: the widgets are compared with it.
    fields: HashMap<FieldId, TextInput>,
    /// The presenter was given intents since the last reconcile.
    dirty: bool,
    /// Where a menu opens: at the pointer after a click, in the middle after a key.
    menu_at: Option<Point>,
    /// This message was acted on with the mouse while the composer had the
    /// focus: give it back once the layers are gone.
    restore_composer: Option<MessageId>,
    /// The message is no longer selected, but the user did not ask for the
    /// end of the conversation: the view stays at the next reconcile.
    keep_view: bool,
    window_focused: bool,
    effects: Effects,
    loader: Option<Pictures>,
    /// Messages whose picture file was asked for.
    asked: std::collections::HashSet<MessageId>,
    /// Arrow keys pressed while the database was being opened: they are
    /// meant for the chat list that comes next, and are played to it then.
    typed_ahead: Vec<KeyEvent>,
    /// The notice on screen and since when: the presenter forgets a notice
    /// at the next intent (a click), which can be too soon to read it.
    notice: Option<(String, std::time::Instant)>,
    /// The picture shown whole over the window: its message and layer.
    viewer: Option<(MessageId, LayerId)>,
    /// A picture the script asked to show whole, until its preview is there.
    scripted_picture: Option<MessageId>,
}

impl std::fmt::Debug for Shell {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Shell").field("drawn", &self.drawn).field("layers", &self.layers.len()).finish_non_exhaustive()
    }
}

/// Whether a layer showing `old` can show `new` by changing its widgets.
fn same_layer(old: &Modal, new: &Modal) -> bool {
    match (old, new) {
        (Modal::Menu(a), Modal::Menu(b)) => a.title == b.title && a.items == b.items,
        (Modal::Confirm(a), Modal::Confirm(b)) => {
            (&a.title, &a.text, &a.confirm_label, a.danger) == (&b.title, &b.text, &b.confirm_label, b.danger)
        }
        (Modal::Form(a), Modal::Form(b)) => {
            a.title == b.title
                && a.purpose == b.purpose
                && a.fields.len() == b.fields.len()
                && a.fields.iter().zip(&b.fields).all(|(x, y)| (&x.label, x.secret, x.multiline) == (&y.label, y.secret, y.multiline))
        }
        (Modal::Sheet(a), Modal::Sheet(b)) => {
            std::mem::discriminant(&a.kind) == std::mem::discriminant(&b.kind) && a.filter.is_some() == b.filter.is_some()
        }
        (Modal::Files(a), Modal::Files(b)) => a.purpose == b.purpose,
        (Modal::Help, Modal::Help) => true,
        _ => false,
    }
}

fn set_slot(ui: &mut Ui<Msg>, id: Id, widget: W) {
    ui.with::<Slot<Msg>, _>(id, |slot| slot.set_boxed(widget));
}

impl Shell {
    pub fn new(app: Arc<App>, options: Options, wake: impl Fn() + Send + Sync + 'static) -> Self {
        let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(wake);
        let loader_wake = Arc::clone(&wake);
        let mut presenter = Presenter::new(app, ClockInfo::now(options.time_zone.clone()), move || wake());
        let loader = Some(Pictures::start(presenter.file_reader(), loader_wake));
        presenter.set_front_end(concat!("caute ", env!("CARGO_PKG_VERSION")), options.tray);
        presenter.offer_appearance(options.dark);
        presenter.force_appearance(options.style, options.keys);
        presenter.offer_spelling();
        Self {
            style: style::for_setting(presenter.appearance().style),
            appearance: None,
            loader,
            asked: std::collections::HashSet::new(),
            typed_ahead: Vec::new(),
            notice: None,
            viewer: None,
            scripted_picture: None,
            presenter,
            options,
            shared: Shared::default(),
            drawn: Drawn::default(),
            layers: Vec::new(),
            fields: HashMap::new(),
            dirty: true,
            menu_at: None,
            restore_composer: None,
            keep_view: false,
            window_focused: true,
            effects: Effects::default(),
        }
    }

    /// Whether the window shows dark colours now.
    pub fn dark(&self) -> bool {
        self.presenter.appearance().dark
    }

    pub fn presenter(&self) -> &Presenter {
        &self.presenter
    }

    /// The window's close button while the choice is "ask": the question,
    /// in the middle of the window with its title (not where a menu last was).
    pub fn ask_on_close(&mut self, ui: &mut Ui<Msg>) {
        self.heal(ui);
        self.menu_at = None;
        self.intent(Intent::Settings(caute_presentation::SettingsIntent::AskOnClose { remember: true }));
        self.settle(ui);
    }

    /// The answer to the close question, once (see [`Presenter::take_close_answer`]).
    pub fn take_close_answer(&mut self) -> Option<caute_presentation::CloseBehavior> {
        self.presenter.take_close_answer()
    }

    /// The scripted steps of the command line were all done.
    pub fn script_done(&self) -> bool {
        self.options.script.is_done()
    }

    /// What the window should do; asked for after every call into the shell.
    pub fn take_effects(&mut self) -> Effects {
        std::mem::take(&mut self.effects)
    }

    // ---- entry points

    /// The window exists: start the application.
    pub fn start(&mut self, ui: &mut Ui<Msg>) {
        self.presenter.start();
        self.settle(ui);
    }

    /// Waits until the application did everything asked so far, then
    /// draws. For scripted runs and tests.
    pub fn wait_idle(&mut self, ui: &mut Ui<Msg>) {
        self.heal(ui);
        self.presenter.wait_idle();
        self.dirty = true;
        self.settle(ui);
    }

    pub fn window_focused(&mut self, focused: bool) {
        self.window_focused = focused;
        self.presenter.set_attended(focused);
        // Coming back to the window shows what is on screen: read it.
        self.dirty |= focused;
    }

    /// A message from a widget or from another thread.
    pub fn message(&mut self, message: Msg, ui: &mut Ui<Msg>) {
        // A menu that closed because one of its items was chosen is not a
        // menu the user left: the choice itself closes it in the presenter.
        // Only the top menu's own items: every other message, also from the
        // sheet below it, comes after the user left the menu.
        if !matches!(message, Msg::Choose { depth, .. } if depth + 1 == self.layers.len()) {
            self.heal(ui);
        }
        self.push_selection(ui);
        self.on_message(message, ui);
        self.settle(ui);
    }

    /// A key press, before the widgets see it. True when it was used.
    pub fn preview_key(&mut self, key: &KeyEvent, ui: &mut Ui<Msg>) -> bool {
        self.heal(ui);
        // From Enter on the passphrase until the chats are there (the
        // stage turns busy only once the application took the passphrase).
        let busy = matches!(self.presenter.screen(), Screen::Unlock(_));
        let arrow = matches!(key.key, caute_ui::Key::Up | caute_ui::Key::Down | caute_ui::Key::PageUp | caute_ui::Key::PageDown);
        if busy && arrow && key.mods == Mods::NONE && self.typed_ahead.len() < 16 {
            self.typed_ahead.push(key.clone());
            return true;
        }
        if self.viewer.is_some() {
            // The whole picture is over everything: Esc closes it, other keys wait.
            if key.key == caute_ui::Key::Escape {
                self.close_picture(ui);
            }
            self.settle(ui);
            return true;
        }
        let context = self.presenter.context();
        if context == Context::Composer {
            // The caret may have moved without the text changing.
            self.push_text(FieldId::Composer, ui);
        }
        if context == Context::Composer && key.is_ctrl('v') && self.paste_file(ui) {
            self.settle(ui);
            return true;
        }
        self.push_selection(ui);
        // The key mode first: in vim mode NORMAL keys are its.
        if self.presenter.press(crate::keys::neutral(key)) {
            self.menu_at = None;
            self.dirty = true;
            self.settle(ui);
            return true;
        }
        let action = map_key(key, context, self.hints(context, ui));
        let used = action != KeyAction::Pass;
        if !matches!(action, KeyAction::Pass | KeyAction::Nothing) {
            self.menu_at = None;
        }
        match action {
            KeyAction::Do(intent) => self.intent(intent),
            KeyAction::View(command) => self.view_command(command, ui),
            KeyAction::SelectedChatInfo => {
                let selected = self.shared.chats.borrow().iter().find(|row| row.selected).map(|row| row.chat);
                if let Some(chat) = selected {
                    self.intent(Intent::ShowChatInfo(Some(chat)));
                }
            }
            KeyAction::FileKey => {
                // One key for "get it" and "open it": whichever the file allows now.
                let receive = self.shared.rows.borrow().iter().any(|row| match row {
                    Row::Message(message) if message.selected => {
                        message.file.as_ref().is_some_and(|file| file.actions.contains(&MessageAction::ReceiveFile))
                    }
                    _ => false,
                });
                let action = if receive { MessageAction::ReceiveFile } else { MessageAction::OpenFile };
                self.intent(Intent::Message(action));
            }
            KeyAction::Pass | KeyAction::Nothing => {}
        }
        self.settle(ui);
        used
    }

    /// A key press no widget used. Typing with the focus on a message's
    /// selected text goes to the composer, where it was meant to go.
    pub fn unused_key(&mut self, key: &KeyEvent, ui: &mut Ui<Msg>) -> bool {
        let typing = key.text.is_some() && !key.mods.is_command();
        if typing && self.presenter.context() == Context::Composer && ui.state().focus != Some(msg::COMPOSER) {
            ui.focus(Some(msg::COMPOSER));
            let used = ui.handle(&Event::Key(key.clone()));
            for message in ui.take_messages() {
                self.on_message(message, ui);
            }
            self.settle(ui);
            return used;
        }
        false
    }

    /// Ctrl+V in the composer with the path of a file on the clipboard (as
    /// file managers copy files): the file becomes the attachment. Whether
    /// the text names a file is the file browser's rule, so it is asked;
    /// when it says no, nothing happened and the text is pasted as text.
    fn paste_file(&mut self, ui: &mut Ui<Msg>) -> bool {
        let Some(text) = ui.clipboard().get_text() else {
            return false;
        };
        let line = text.trim();
        let path = match line.strip_prefix("file://") {
            Some(rest) => percent_decode(rest),
            None => line.to_owned(),
        };
        if !path.starts_with('/') || path.contains('\n') {
            return false;
        }
        let before = self.presenter.modals().len();
        self.intent(Intent::ShowAttach);
        if self.presenter.modals().len() != before + 1 {
            return false;
        }
        self.intent(Intent::Paste(path));
        if self.presenter.modals().len() > before {
            // Not a file: the browser is still open. Close it again.
            while self.presenter.modals().len() > before {
                self.intent(Intent::Back);
            }
            return false;
        }
        true
    }

    /// A file was dropped on the window: it becomes the attachment.
    pub fn file_dropped(&mut self, path: PathBuf, ui: &mut Ui<Msg>) {
        self.heal(ui);
        if self.presenter.modals().is_empty() && self.presenter.composer().is_some_and(|composer| composer.disabled.is_none()) {
            self.intent(Intent::ShowAttach);
            self.intent(Intent::Paste(path.to_string_lossy().into_owned()));
        }
        self.settle(ui);
    }

    // ---- intents

    fn intent(&mut self, intent: Intent) {
        self.presenter.handle(intent);
        self.dirty = true;
    }

    /// A menu closes by itself when the user clicks beside it; the
    /// presenter is told here, before anything else is done.
    fn heal(&mut self, ui: &mut Ui<Msg>) {
        while self.layers.last().is_some_and(|top| matches!(top.modal, Modal::Menu(_)) && !ui.has_layer(top.layer))
            && self.presenter.context() == Context::Menu
            && self.presenter.modals().len() == self.layers.len()
        {
            self.layers.pop();
            self.intent(Intent::Back);
        }
        // What comes next (a letter) is for the composer again already.
        self.restore_focus();
    }

    fn hints(&self, context: Context, ui: &mut Ui<Msg>) -> Hints {
        let first_line = context == Context::Composer
            && ui.locate::<Field, _>(msg::COMPOSER, |field, cx| field.caret_on_first_line(cx)).unwrap_or(false);
        let multiline = match self.presenter.modals().last() {
            Some(Modal::Form(form)) => form.fields.get(form.focused).is_some_and(|field| field.multiline),
            _ => false,
        };
        let focus = ui.state().focus;
        Hints {
            conversation: self.drawn.conversation.is_some(),
            mention: self.drawn.composer.as_ref().is_some_and(|composer| composer.extras.mention.is_some()),
            first_line,
            multiline,
            selection: focus.is_some_and(|id| !self.is_field(id)),
        }
    }

    /// Whether `id` is one of the text fields this shell keeps in step.
    fn is_field(&self, id: Id) -> bool {
        [msg::PASSPHRASE, msg::LIST_SEARCH, msg::CHAT_SEARCH, msg::COMPOSER].contains(&id)
            || self.fields.keys().any(|field| field_widget(*field) == id)
    }

    fn view_command(&mut self, command: ViewCommand, ui: &mut Ui<Msg>) {
        match command {
            ViewCommand::ScrollMessages(pages) => self.scroll_messages(pages, ui),
            ViewCommand::MessagesTop => self.scroll_messages(-1000.0, ui),
            ViewCommand::ScrollHelp(pages) => {
                ui.with::<ScrollArea<Msg>, _>(msg::HELP_SCROLL, |area| {
                    let page = Widget::<Msg>::base(area).rect.h as f32;
                    area.set_offset(area.offset() + (page * pages) as i32);
                });
            }
            ViewCommand::ToggleTheme => self.intent(Intent::Appearance(caute_presentation::AppearanceIntent::ToggleTheme)),
        }
    }

    /// Scrolls the conversation as the wheel would, so that the list
    /// reports where it came to rest (older messages load, the jump button shows).
    fn scroll_messages(&mut self, pages: f32, ui: &mut Ui<Msg>) {
        let Some(rect) = ui.read::<List, _>(msg::MESSAGES, |list| Widget::<Msg>::base(list).rect) else {
            return;
        };
        let event = Event::Wheel { pos: rect.center(), dx: 0.0, dy: rect.h as f32 * pages, mods: Mods::NONE };
        ui.handle(&event);
        for message in ui.take_messages() {
            self.on_message(message, ui);
        }
    }

    /// Forgets the screen on display and the layers, so that the next
    /// reconcile builds them anew.
    fn rebuild_screen(&mut self, ui: &mut Ui<Msg>) {
        self.drawn.screen = ScreenKind::None;
        for shown in self.layers.drain(..).rev() {
            ui.close_layer(shown.layer);
        }
        self.fields.retain(|field, _| !matches!(field, FieldId::Form { .. } | FieldId::SheetFilter { .. }));
    }

    /// Builds the main screen now, so that a scroll position can be put back.
    fn reconcile_main_now(&mut self, ui: &mut Ui<Msg>) {
        self.reconcile_screen(ui);
        ui.layout_now();
    }

    fn on_message(&mut self, message: Msg, ui: &mut Ui<Msg>) {
        // Whatever came from a widget came from the pointer.
        let nobody_acted = matches!(message, Msg::Wake | Msg::ClockTick | Msg::RestOnReaction(..));
        if !nobody_acted && !matches!(message, Msg::Text(_) | Msg::Scrolled { .. }) {
            self.menu_at = Some(ui.state().pointer);
        }
        match message {
            Msg::Wake => {}
            // Not `intent`: no widget changes for it.
            Msg::RestOnReaction(message, emoji) => self.presenter.handle(Intent::HoverReaction(Some((message, emoji)))),
            Msg::ClockTick => self.clock_tick(ui),
            Msg::Do(intent) => self.intent(intent),
            // The number means something in the layer it was drawn in only.
            Msg::Choose { depth, index } | Msg::Pick { depth, index } => {
                if depth + 1 == self.presenter.modals().len() {
                    self.intent(Intent::Pick(index));
                }
            }
            Msg::ChatClicked(chat) => self.intent(Intent::OpenChat(chat)),
            Msg::ChatMenu(chat, at) => {
                self.menu_at = Some(at);
                self.intent(Intent::SelectChat(chat));
                self.intent(Intent::ShowChatMenu(Some(chat)));
            }
            Msg::MessageClicked(id) => {
                // While messages are being marked, a click marks.
                if self.drawn.conversation.as_ref().is_some_and(|drawn| drawn.bars.1 > 0) {
                    self.intent(Intent::SelectMessage(id));
                    self.intent(Intent::ToggleMark);
                }
            }
            Msg::MessageMenu(id, at) => {
                self.menu_at = Some(at);
                self.select_by_mouse(id);
                self.intent(Intent::ShowMessageMenu);
            }
            Msg::MessageAction(id, action) => {
                self.restore_later(id);
                self.intent(Intent::MessageActionOn { message: id, action });
            }
            Msg::SimplexLink(link) => self.intent(Intent::ConnectVia(link)),
            Msg::ShowPicture(id) => self.show_picture(id, ui),
            Msg::ClosePicture => self.close_picture(ui),
            Msg::Text(field) => self.push_text(field, ui),
            Msg::MarkMenu(at) => self.intent(Intent::Spelling(SpellingIntent::SuggestAt(at))),
            Msg::ComposerMenu => self.intent(Intent::ShowComposerMenu),
            Msg::FieldPressed(field) => {
                self.enter_field(field);
            }
            Msg::Scrolled { first, end, at_bottom } => {
                if self.window_focused && self.conversation_in_sight() {
                    self.presenter.rows_shown(first..end);
                }
                if first < LOAD_OLDER_WITHIN {
                    self.intent(Intent::LoadOlder);
                }
                let rows = self.shared.rows.borrow().len();
                if self.detached() && end + LOAD_NEWER_WITHIN >= rows {
                    self.intent(Intent::LoadNewer);
                }
                // While newer messages are not loaded the end of the rows is not the end.
                self.show_jump(!at_bottom || self.detached(), ui);
            }
            Msg::JumpToEnd => {
                if self.detached() {
                    // The newest page is loaded in place of what is there;
                    // the end is shown once it came.
                    self.drawn.want_end = true;
                    if self.presenter.focus() == Focus::ChatList {
                        self.intent(Intent::Focus(Focus::Conversation));
                    }
                }
                if self.presenter.focus() != Focus::ChatList {
                    // Follow the end again (and load it, after a jump back in time).
                    self.intent(Intent::Bottom);
                }
                ui.with::<List, _>(msg::MESSAGES, List::scroll_to_bottom);
                self.show_jump(false, ui);
            }
            Msg::Send => {
                if self.enter_field(FieldId::Composer) {
                    self.push_text(FieldId::Composer, ui);
                    self.intent(Intent::Activate);
                }
            }
            Msg::Mention(index) => {
                if self.enter_field(FieldId::Composer) {
                    self.intent(Intent::PickMention(index));
                }
            }
            Msg::SubmitForm => self.submit_form(),
            Msg::FileChosen(path) => self.file_chosen(&path),
            Msg::Divider(width) => {
                self.options.divider = width;
                self.dirty = true;
                let value = format!("{width:.0}");
                self.presenter.remember(PREF_DIVIDER, value);
            }
            // The window's own business; the shell is not asked.
            Msg::Window(_) => {}
        }
    }

    /// Shows the picture of a message whole over the window: the bubble's
    /// picture at once, the file's own once the loader has read it.
    fn show_picture(&mut self, id: MessageId, ui: &mut Ui<Msg>) {
        let file = self.shared.rows.borrow().iter().find_map(|row| match row {
            Row::Message(message) if message.id == id => message.picture.as_ref().and_then(|picture| picture.file.clone()),
            _ => None,
        });
        let shown = self.shared.pictures.borrow().get(&id).cloned();
        let (Some(file), Some(shown)) = (file, shown) else {
            return;
        };
        self.close_picture(ui);
        if let Some(loader) = &self.loader {
            loader.request_whole(id, &file);
        }
        let layer = ui.open_layer(LayerKind::Modal, Anchor::Center, view::picture::picture_layer(shown, msg::PICTURE));
        self.viewer = Some((id, layer));
    }

    fn close_picture(&mut self, ui: &mut Ui<Msg>) {
        if let Some((_, layer)) = self.viewer.take() {
            ui.close_layer(layer);
        }
    }

    /// Puts a whole picture that was read in place of the preview shown.
    fn take_whole_pictures(&mut self, ui: &mut Ui<Msg>) {
        let read = self.loader.as_ref().map(Pictures::take_whole).unwrap_or_default();
        for (id, bytes) in read {
            if self.viewer.is_some_and(|(shown, _)| shown == id) {
                set_slot(ui, msg::PICTURE, view::picture::picture_view(ImageSource::from_bytes(bytes)));
            }
        }
    }

    /// What the status line says in the place of its hints.
    #[cfg(test)]
    pub fn notice_shown(&self) -> Option<&str> {
        self.drawn.status.as_ref()?.line.notice.as_deref()
    }

    /// Whether the whole picture of a message is over the window.
    #[cfg(test)]
    pub fn picture_shown(&self) -> Option<MessageId> {
        self.viewer.map(|(id, _)| id)
    }

    /// The decoded pictures of contacts and groups.
    #[cfg(test)]
    pub fn avatars(&self) -> &view::Avatars {
        &self.shared.avatars
    }

    /// The open conversation does not reach its newest message.
    fn detached(&self) -> bool {
        self.presenter.state().open.as_ref().is_some_and(|open| open.detached)
    }

    fn select_by_mouse(&mut self, id: MessageId) {
        self.restore_later(id);
        self.intent(Intent::SelectMessage(id));
    }

    /// Message `id` is acted on with the mouse: from the composer, one goes back to it.
    fn restore_later(&mut self, id: MessageId) {
        if self.presenter.focus() == Focus::Composer || self.restore_composer.is_some() {
            self.restore_composer = Some(id);
        }
    }

    /// Presses the submit button of the form on screen: Enter in its last field.
    fn submit_form(&mut self) {
        let position = match (self.presenter.screen(), self.presenter.modals().last()) {
            (Screen::FirstProfile(form), _) => Some((form.focused, form.fields.len())),
            (_, Some(Modal::Form(form))) => Some((form.focused, form.fields.len())),
            _ => None,
        };
        if let Some((focused, count)) = position {
            for _ in focused + 1..count {
                self.intent(Intent::FocusNext);
            }
            self.intent(Intent::Activate);
        }
    }

    /// The file chooser answered: a file to attach, or where to save one.
    fn file_chosen(&mut self, path: &std::path::Path) {
        let text = path.to_string_lossy().into_owned();
        let purpose = match self.presenter.modals().last() {
            Some(Modal::Files(browser)) => browser.purpose.clone(),
            _ => return,
        };
        match purpose {
            BrowsePurpose::Attach => self.intent(Intent::Paste(text)),
            // The typed-path form asks before replacing a file; go through it.
            BrowsePurpose::Save { .. } => {
                self.intent(Intent::ShowPathForm);
                if matches!(self.presenter.modals().last(), Some(Modal::Form(_))) {
                    self.intent(Intent::Edit(TextEdit::Clear));
                    self.intent(Intent::Edit(TextEdit::Insert(text)));
                    self.intent(Intent::Activate);
                }
            }
        }
    }

    // ---- text fields

    /// Makes the presenter's focus stand on `field`. False when it cannot.
    fn enter_field(&mut self, field: FieldId) -> bool {
        let top = self.presenter.modals().len().checked_sub(1);
        match field {
            FieldId::Passphrase => self.presenter.context() == Context::Unlock,
            FieldId::Composer => {
                if top.is_none() && self.presenter.context() != Context::Composer {
                    self.intent(Intent::Focus(Focus::Composer));
                }
                self.presenter.context() == Context::Composer
            }
            FieldId::ListSearch => {
                if top.is_none() && self.presenter.context() != Context::ListSearch {
                    self.intent(Intent::StartListSearch);
                }
                self.presenter.context() == Context::ListSearch
            }
            FieldId::ChatSearch => {
                if top.is_none() && self.presenter.context() != Context::ChatSearch {
                    self.intent(Intent::StartChatSearch);
                }
                self.presenter.context() == Context::ChatSearch
            }
            FieldId::SheetFilter { depth } => top == Some(depth) && self.presenter.context() == Context::SheetSearch,
            FieldId::FirstProfile(index) => self.focus_form_field(index, |presenter| match presenter.screen() {
                Screen::FirstProfile(form) => Some(form.focused),
                _ => None,
            }),
            FieldId::Form { depth, index } => {
                top == Some(depth)
                    && self.focus_form_field(index, |presenter| match presenter.modals().last() {
                        Some(Modal::Form(form)) => Some(form.focused),
                        _ => None,
                    })
            }
        }
    }

    fn focus_form_field(&mut self, index: usize, focused: impl Fn(&Presenter) -> Option<usize>) -> bool {
        for _ in 0..32 {
            match focused(&self.presenter) {
                Some(at) if at == index => return true,
                Some(at) => self.intent(if at < index { Intent::FocusNext } else { Intent::FocusPrev }),
                None => return false,
            }
        }
        false
    }

    /// The widget of `field` changed: the presenter's field follows.
    fn push_text(&mut self, field: FieldId, ui: &mut Ui<Msg>) {
        let read = ui.read::<Field, _>(field_widget(field), |widget| (widget.text().to_owned(), widget.buffer().cursor()));
        let Some((mut text, cursor)) = read else {
            return;
        };
        if field == FieldId::Passphrase {
            // No copy of a passphrase is kept here: the presenter's field is
            // set anew from the widget, and the view draws from its length.
            if self.enter_field(field) {
                self.intent(Intent::Edit(TextEdit::Clear));
                self.intent(Intent::Edit(TextEdit::Insert(std::mem::take(&mut text))));
            }
            return;
        }
        let known = self.fields.entry(field).or_default();
        let changes = edits(known, &text, cursor);
        if changes.is_empty() || !self.enter_field(field) {
            return;
        }
        let known = self.fields.entry(field).or_default();
        for edit in &changes {
            known.apply(edit);
        }
        for edit in changes {
            self.intent(Intent::Edit(edit));
        }
    }

    /// What is selected in the composer, for a command that works on it.
    fn push_selection(&mut self, ui: &mut Ui<Msg>) {
        let selection = ui.read::<Field, _>(msg::COMPOSER, |widget| widget.buffer().selection());
        self.presenter.set_selection(selection.unwrap_or_default());
    }

    /// The presenter's field holds `text`: the widget follows when it differs.
    fn pull_text(&mut self, field: FieldId, text: &str, ui: &mut Ui<Msg>) {
        let known = self.fields.entry(field).or_default();
        if known.text() != text {
            *known = TextInput::with_text(text);
            ui.with::<Field, _>(field_widget(field), |widget| widget.set_text(text));
        }
    }

    /// Changes the presenter made (a suggestion was picked, a script ran) become
    /// edits of the widget, so they can be undone and the caret stays.
    fn pull_corrections(&mut self, ui: &mut Ui<Msg>) {
        for edit in self.presenter.take_corrections() {
            let Some(known) = self.fields.get_mut(&FieldId::Composer) else { continue };
            let done = ui.with::<Field, _>(msg::COMPOSER, |widget| {
                widget.text() == known.text()
                    && match &edit {
                        TextEdit::Replace { start, end, text } => widget.replace_range(*start..*end, text),
                        // The caret goes there and nothing stays selected.
                        TextEdit::SetCursor(at) => {
                            widget.set_caret(*at);
                            true
                        }
                        _ => false,
                    }
            });
            if done == Some(true) {
                known.apply(&edit);
            }
        }
    }

    /// The composer's caret, where the presenter has it.
    fn pull_caret(&mut self, cursor: usize, ui: &mut Ui<Msg>) {
        let known = self.fields.entry(FieldId::Composer).or_default();
        if known.cursor() != cursor {
            known.set_cursor(cursor);
            ui.repaint_with::<Field>(msg::COMPOSER, |widget| widget.set_caret(cursor));
        }
    }

    // ---- reconciliation

    fn settle(&mut self, ui: &mut Ui<Msg>) {
        self.settle_once(ui);
        let waiting = matches!(&self.drawn.screen, ScreenKind::Unlock(stage) if matches!(stage, UnlockStage::Busy | UnlockStage::Prompt));
        if !self.typed_ahead.is_empty() && !waiting {
            let keys = std::mem::take(&mut self.typed_ahead);
            if self.drawn.screen == ScreenKind::Main {
                for key in keys {
                    if let KeyAction::Do(intent) = map_key(&key, self.presenter.context(), self.hints(self.presenter.context(), ui)) {
                        self.intent(intent);
                    }
                }
                self.settle_once(ui);
            }
        }
    }

    fn settle_once(&mut self, ui: &mut Ui<Msg>) {
        self.take_whole_pictures(ui);
        if !ui.pointer_rests() {
            self.presenter.handle(Intent::HoverReaction(None));
        }
        for _ in 0..8 {
            let synced = self.presenter.sync();
            // A scripted step may be waiting for time to pass, not for a change.
            if !self.options.script.is_done() && self.options.script.step(&mut self.presenter) {
                self.dirty = true;
            }
            if !(synced || std::mem::take(&mut self.dirty)) {
                break;
            }
            self.reconcile(ui);
            self.restore_focus();
        }
        if let Some(id) = self.options.script.take_picture() {
            self.scripted_picture = Some(id);
        }
        if let Some(id) = self.scripted_picture.filter(|id| self.shared.pictures.borrow().contains_key(id)) {
            self.scripted_picture = None;
            self.show_picture(id, ui);
        }
        if self.presenter.should_quit() {
            self.effects.exit = true;
        }
        self.report_shown(ui);
        match self.presenter.reaction_tip() {
            Some(words) => ui.show_tip(&words),
            None => ui.hide_tip(),
        }
    }

    /// A narrow window shows the chat list or the conversation (which keeps
    /// its rows meanwhile), as of the last layout.
    fn conversation_in_sight(&self) -> bool {
        !self.shared.panes.narrow.get() || self.shared.panes.show_conversation.get()
    }

    /// Tells the presenter which conversation rows are on screen, so they are
    /// marked read. Only while the window has the user's attention: a window
    /// behind others shows nothing to anyone.
    fn report_shown(&mut self, ui: &mut Ui<Msg>) {
        if !self.window_focused || self.drawn.screen != ScreenKind::Main {
            return;
        }
        ui.layout_now();
        if !self.conversation_in_sight() {
            return;
        }
        if let Some(rows) = ui.read::<List, _>(msg::MESSAGES, List::visible_rows).filter(|rows| !rows.is_empty()) {
            self.presenter.rows_shown(rows);
        }
    }

    /// After a message was acted on with the mouse: back to writing.
    fn restore_focus(&mut self) {
        if !self.presenter.modals().is_empty() {
            return;
        }
        let Some(acted_on) = self.restore_composer.take() else {
            return;
        };
        let idle = self.drawn.conversation.as_ref().is_some_and(|drawn| drawn.bars == (None, 0));
        if self.presenter.context() == Context::Conversation && idle {
            // Selected only to act on it; one that was gone to (a quote) stays.
            if self.drawn.conversation.as_ref().is_some_and(|drawn| drawn.selected == Some(acted_on)) {
                self.intent(Intent::Deselect);
                self.keep_view = true;
            }
            self.intent(Intent::BackToWriting);
        }
    }

    /// Brings the widgets in line with the view models.
    fn reconcile(&mut self, ui: &mut Ui<Msg>) {
        self.presenter.set_clock(ClockInfo::now(self.options.time_zone.clone()));
        self.presenter.set_page_size(10);
        self.reconcile_appearance(ui);
        let screen = self.reconcile_screen(ui);
        self.reconcile_layers(ui);
        self.prune_avatars();
        self.reconcile_window();
        self.reconcile_focus(&screen, ui);
    }

    /// The screen and, on the main screen, its panes.
    fn reconcile_screen(&mut self, ui: &mut Ui<Msg>) -> Screen {
        let screen = self.presenter.screen();
        let kind = match &screen {
            Screen::Unlock(view) => ScreenKind::Unlock(view.stage.clone()),
            Screen::FirstProfile(_) => ScreenKind::FirstProfile,
            Screen::Main => ScreenKind::Main,
            Screen::Stopped => ScreenKind::Stopped,
        };
        if kind != self.drawn.screen {
            let root = match &screen {
                Screen::Unlock(view) => view::unlock::unlock(view),
                Screen::FirstProfile(form) => view::unlock::first_profile(form),
                Screen::Main => self.style.main_screen(&self.shared, self.options.divider),
                Screen::Stopped => view::unlock::stopped(),
            };
            set_slot(ui, msg::SCREEN, root);
            // Everything that was on the old screen is gone.
            let title = std::mem::take(&mut self.drawn.title);
            self.drawn = Drawn { screen: kind, title, ..Drawn::default() };
            self.fields.clear();
            self.shared.chats.borrow_mut().clear();
            self.shared.rows.borrow_mut().clear();
            self.close_picture(ui);
        }
        match &screen {
            Screen::Unlock(view) => {
                // No copy of it is kept to compare with: the widget is asked.
                let shown = ui.read::<Field, _>(msg::PASSPHRASE, |widget| !widget.text().is_empty());
                if view.typed == 0 && shown == Some(true) {
                    ui.with::<Field, _>(msg::PASSPHRASE, |widget| widget.set_text(""));
                }
            }
            Screen::FirstProfile(form) => {
                for (index, field) in form.fields.iter().enumerate() {
                    self.pull_text(FieldId::FirstProfile(index), field.input.text(), ui);
                }
            }
            Screen::Main => self.reconcile_main(ui),
            Screen::Stopped => {}
        }
        screen
    }

    fn reconcile_main(&mut self, ui: &mut Ui<Msg>) {
        self.reconcile_chat_list(ui);
        match self.presenter.conversation() {
            Some(view) => self.reconcile_conversation(view, ui),
            None => {
                if self.drawn.conversation.take().is_some() || self.drawn.hooked.take().is_some() || self.drawn.composer.is_none() {
                    set_slot(ui, msg::CONVERSATION, self.style.placeholder());
                    self.shared.rows.borrow_mut().clear();
                    self.shared.pictures.borrow_mut().clear();
                    self.close_picture(ui);
                    self.fields.remove(&FieldId::Composer);
                    self.fields.remove(&FieldId::ChatSearch);
                    // Marks the placeholder as drawn.
                    self.drawn.composer = Some(ComposerDrawn { closed: None, extras: blank_composer(), prompt: Prompt::default() });
                }
            }
        }
        // In a narrow window the conversation shows while it has the focus.
        let show = self.drawn.conversation.is_some() && self.presenter.focus() != Focus::ChatList;
        if self.shared.panes.show_conversation.replace(show) != show {
            ui.request_layout();
        }
        self.reconcile_status(ui);
    }

    /// The status line, drawn again when it changed. Its clock ticks at the
    /// start of each minute ([`Msg::ClockTick`]), the window's only wake-up
    /// while nothing else happens.
    fn reconcile_status(&mut self, ui: &mut Ui<Msg>) {
        let mut line = self.presenter.status_line();
        let mut view = self.notice_kept(self.presenter.status());
        // Not held on screen like a notice: it is gone when it is done.
        view.notice = view.running.take().or(view.notice);
        line.notice.clone_from(&view.notice);
        let status = Status { view, line, dark: self.presenter.appearance().dark };
        if self.drawn.status.as_ref() != Some(&status) {
            let ticker = caute_ui::WidgetExt::with_id(caute_ui::Ticker::new(self.style.status(&status), Msg::ClockTick), msg::CLOCK);
            set_slot(ui, msg::STATUS, caute_ui::WidgetExt::boxed(ticker));
            ui.request_timer(msg::CLOCK, caute_presentation::until_next_minute_now());
            self.drawn.status = Some(status);
        }
    }

    /// A new minute: only the clock of the status line changes.
    fn clock_tick(&mut self, ui: &mut Ui<Msg>) {
        if self.drawn.status.is_none() {
            return;
        }
        if self.presenter.tick_clock(ClockInfo::now(self.options.time_zone.clone())) {
            self.reconcile_status(ui);
        }
        ui.request_timer(msg::CLOCK, caute_presentation::until_next_minute_now());
    }

    /// A notice stays on screen for [`NOTICE_MIN`] at least, though the
    /// presenter dropped it; it goes at the first change after that.
    fn notice_kept(&mut self, mut status: StatusView) -> StatusView {
        let now = std::time::Instant::now();
        match &status.notice {
            Some(text) => {
                if self.notice.as_ref().is_none_or(|(shown, _)| shown != text) {
                    self.notice = Some((text.clone(), now));
                }
            }
            None => match &self.notice {
                Some((text, since)) if now.duration_since(*since) < NOTICE_MIN => status.notice = Some(text.clone()),
                _ => self.notice = None,
            },
        }
        status
    }

    fn reconcile_chat_list(&mut self, ui: &mut Ui<Msg>) {
        let list = self.presenter.chat_list();
        let (changed, old_len, new_len) = {
            let old = self.shared.chats.borrow();
            let changed: Vec<usize> = (0..old.len().min(list.rows.len())).filter(|i| old[*i] != list.rows[*i]).collect();
            (changed, old.len(), list.rows.len())
        };
        // Another filter is another list: it is shown from its top. Only a
        // move of the cursor within one list scrolls to the cursor (a filter
        // moves the selected chat's index too, and centring it hid the top
        // of the list after "all").
        let refiltered = !self.drawn.filters.is_empty() && list.filters != self.drawn.filters;
        let cursor = list.selected.filter(|_| !refiltered && self.drawn.list_cursor != list.selected);
        self.drawn.list_cursor = list.selected;
        *self.shared.chats.borrow_mut() = list.rows;
        if !changed.is_empty() || old_len != new_len || cursor.is_some() || refiltered {
            ui.with::<List, _>(msg::CHAT_LIST, |widget| {
                for row in &changed {
                    widget.invalidate(*row);
                }
                if new_len > old_len {
                    widget.append(new_len - old_len);
                }
                for row in (new_len..old_len).rev() {
                    widget.remove(row);
                }
                if refiltered {
                    widget.scroll_to(0, RowAlign::Top);
                } else if let Some(cursor) = cursor.filter(|cursor| !widget.visible_rows().contains(cursor)) {
                    widget.scroll_to(cursor, RowAlign::Center);
                }
            });
        }
        // The chips break into lines by the width of the pane.
        let window = ui.size().w as f32 / ui.theme().scale.max(0.1);
        let width = if window < crate::widgets::NARROW { window } else { self.options.divider.clamp(220.0, (window - 340.0).max(220.0)) };
        if (&list.chips, &list.filters) != (&self.drawn.chips, &self.drawn.filters) || width != self.drawn.chips_width {
            set_slot(ui, msg::CHAT_CHIPS, self.style.chips(&list.chips, &list.filters, width));
            self.drawn.chips = list.chips;
            self.drawn.filters = list.filters;
            self.drawn.chips_width = width;
        }
        let empty = (new_len == 0).then_some(list.empty);
        if empty != self.drawn.list_empty {
            set_slot(ui, msg::CHAT_EMPTY, self.style.list_empty(empty.as_deref().unwrap_or("")));
            self.drawn.list_empty = empty;
        }
        let search = list.search.map(|(text, _)| text).unwrap_or_default();
        self.pull_text(FieldId::ListSearch, &search, ui);
    }

    /// Thumbnails of pictures that arrived with the messages, and the
    /// pictures read from their files in their place. Returns the messages
    /// that got one now.
    fn collect_pictures(&mut self, rows: &[Row]) -> Vec<MessageId> {
        let mut pictures = self.shared.pictures.borrow_mut();
        let mut added = Vec::new();
        let shown = |id: MessageId| rows.iter().any(|row| matches!(row, Row::Message(message) if message.id == id && message.picture.is_some()));
        // Pictures read from their files take the place of the thumbnails.
        for (id, bytes) in self.loader.as_ref().map(Pictures::take).unwrap_or_default() {
            if shown(id) {
                pictures.insert(id, ImageSource::from_bytes(bytes));
                added.push(id);
            }
        }
        for row in rows {
            let Row::Message(message) = row else { continue };
            let Some(picture) = &message.picture else {
                // Removed since: its picture goes too.
                if pictures.remove(&message.id).is_some() {
                    added.push(message.id);
                }
                continue;
            };
            if let (Some(file), Some(loader)) = (&picture.file, &self.loader) {
                if self.asked.insert(message.id) {
                    loader.request(message.id, file);
                }
            }
            if pictures.contains_key(&message.id) {
                continue;
            }
            if let Some(source) = ImageSource::from_data_uri(&picture.preview).filter(|source| source.natural_size().is_some()) {
                pictures.insert(message.id, source);
                added.push(message.id);
            }
        }
        added
    }

    fn reconcile_conversation(&mut self, view: ConversationView, ui: &mut Ui<Msg>) {
        let new_chat = self.drawn.conversation.as_ref().map(|drawn| drawn.chat) != Some(view.chat);
        if new_chat {
            self.shared.rows.borrow_mut().clear();
            self.shared.pictures.borrow_mut().clear();
            self.asked.clear();
            self.close_picture(ui);
            self.fields.remove(&FieldId::Composer);
            self.fields.remove(&FieldId::ChatSearch);
            self.drawn.composer = None;
            self.drawn.conversation = None;
            self.drawn.jump = false;
            self.drawn.detached = false;
            self.drawn.want_end = false;
            set_slot(ui, msg::CONVERSATION, self.style.conversation_pane(&self.shared));
        }
        let ConversationView { chat, title, image, subtitle, rows, selected, marked, search, empty, first_unread, prompt, loading, .. } = view;
        let with_picture = self.collect_pictures(&rows);

        let mut ops = diff(&self.shared.rows.borrow(), &rows);
        for (index, row) in rows.iter().enumerate() {
            if matches!(row, Row::Message(message) if with_picture.contains(&message.id)) && !ops.contains(&Op::Rebuild(index)) {
                ops.push(Op::Rebuild(index));
            }
        }
        let sent = matches!(ops.first(), Some(Op::Append(_))) && matches!(rows.last(), Some(Row::Message(last)) if last.mine);
        let was = self.drawn.conversation.as_ref().and_then(|drawn| drawn.selected);
        let selected_id = selected.and_then(|row| match rows.get(row) {
            Some(Row::Message(message)) => Some(message.id),
            _ => None,
        });
        let jumped = self.presenter.take_jump();
        let moved = selected_id != was;
        // Deselected by the user on the way back to the end, where one
        // writes; not because the message was acted on, or is gone.
        let to_end = !std::mem::take(&mut self.keep_view)
            && selected.is_none()
            && was.is_some_and(|was| rows.iter().any(|row| matches!(row, Row::Message(message) if message.id == was)));
        let old_len = self.shared.rows.borrow().len();
        let now_detached = self.detached();
        let was_detached = std::mem::replace(&mut self.drawn.detached, now_detached);
        let want_end = self.drawn.want_end;
        // Asked for until the newest page is there.
        self.drawn.want_end &= self.drawn.detached || loading;
        let end_came = want_end && !self.drawn.want_end;
        *self.shared.rows.borrow_mut() = rows;
        if !ops.is_empty() || moved {
            ui.with::<List, _>(msg::MESSAGES, |list| {
                // At the end of the loaded rows, but not of the conversation:
                // newer rows come in below without moving what is on screen.
                let keep_view = was_detached && !sent && list.is_at_bottom() && old_len > 0;
                for op in &ops {
                    match *op {
                        Op::Reset(len) => {
                            list.reset(len);
                            // A chat opens at its first unread message;
                            // "jump to newest" shows the end.
                            if let Some(row) = first_unread.filter(|_| selected.is_none() && !want_end) {
                                list.scroll_to(row, RowAlign::Top);
                            }
                        }
                        Op::Append(count) if keep_view => {
                            list.append(count);
                            list.scroll_to(old_len - 1, RowAlign::Bottom);
                        }
                        Op::Append(count) => list.append(count),
                        Op::Insert { at, count } => list.insert_before(at, count),
                        Op::Remove { at, count } => (0..count).for_each(|_| list.remove(at)),
                        Op::Rebuild(row) => list.invalidate(row),
                    }
                }
                if end_came || (selected.is_none() && (to_end || sent)) {
                    list.scroll_to_bottom();
                }
            });
            if sent || to_end {
                self.show_jump(self.drawn.detached, ui);
            }
        }
        if let Some(row) = selected.filter(|_| (moved || jumped) && !end_came) {
            // Laid out first: until then the list tells which rows were in
            // view before the ones above came in.
            ui.layout_now();
            // The first and the last row may be cut off: enough for a step
            // of the selection, not for a message that was gone to.
            let seen = ui.read::<List, _>(msg::MESSAGES, |list| match list.visible_rows() {
                rows if jumped => rows.start < row && row + 1 < rows.end,
                rows => rows.contains(&row),
            });
            if seen == Some(false) {
                ui.with::<List, _>(msg::MESSAGES, |list| list.scroll_to(row, RowAlign::Center));
            }
        }
        if self.drawn.detached {
            // The newest messages are not loaded: there is an end to jump to.
            self.show_jump(true, ui);
        }

        // Header, bars, the words of an empty chat.
        let now = ConversationDrawn {
            chat,
            head: (title.clone(), subtitle.clone(), image.clone()),
            bars: (search.as_ref().map(|search| search.status.clone()), marked),
            empty: self.shared.rows.borrow().is_empty().then_some(empty),
            selected: selected_id,
        };
        let before = self.drawn.conversation.as_ref();
        let head_changed = before.map(|drawn| &drawn.head) != Some(&now.head);
        let bars_changed = before.map(|drawn| &drawn.bars) != Some(&now.bars);
        let empty_changed = before.map(|drawn| &drawn.empty) != Some(&now.empty);
        if head_changed {
            let head = ConversationView {
                chat,
                icon: view.icon,
                prefix: view.prefix,
                title,
                image,
                subtitle,
                rows: Vec::new(),
                selected: None,
                loading,
                reached_start: false,
                marked,
                search: None,
                empty: String::new(),
                first_unread: None,
                prompt: None,
            };
            set_slot(ui, msg::HEADER, self.style.header(&head, &self.shared.panes, &self.shared.avatars));
        }
        if bars_changed {
            self.fields.remove(&FieldId::ChatSearch);
            if let Some(SearchView { text, .. }) = &search {
                self.fields.insert(FieldId::ChatSearch, TextInput::with_text(text.as_str()));
            }
            set_slot(ui, msg::BARS, self.style.bars(search.as_ref(), marked));
            // A field built anew has to be told that it has the focus.
            self.drawn.focus = None;
        } else if let Some(search) = &search {
            self.pull_text(FieldId::ChatSearch, &search.text, ui);
        }
        if empty_changed {
            let words = match &now.empty {
                Some(text) => self.style.conversation_empty(text),
                None => caute_ui::spacer::<Msg>().boxed_widget(),
            };
            set_slot(ui, msg::EMPTY, words);
        }
        self.drawn.conversation = Some(now);

        self.reconcile_composer(prompt, ui);
        if self.drawn.hooked != Some(chat) && !loading && !self.shared.rows.borrow().is_empty() {
            self.drawn.hooked = Some(chat);
            if let Some(hook) = &self.options.chat_opened {
                hook(chat);
            }
        }
    }

    fn reconcile_composer(&mut self, prompt: Option<(String, Intent)>, ui: &mut Ui<Msg>) {
        let Some(view) = self.presenter.composer() else {
            // Nothing is ever written here (a request, a pending connection).
            let closed = Some((String::new(), prompt));
            if self.drawn.composer.as_ref().map(|drawn| &drawn.closed) != Some(&closed) {
                let (reason, prompt) = closed.clone().unwrap_or_default();
                set_slot(ui, msg::COMPOSER_SLOT, self.style.composer_closed(&reason, prompt.as_ref()));
                self.drawn.composer = Some(ComposerDrawn { closed, extras: blank_composer(), prompt: Prompt::default() });
            }
            return;
        };
        self.pull_corrections(ui);
        let closed = view.disabled.clone().map(|reason| (reason, prompt));
        let before = self.drawn.composer.take();
        let prompt = self.prompt();
        let rebuilt = before.as_ref().map(|drawn| (&drawn.closed, &drawn.prompt)) != Some((&closed, &prompt));
        if rebuilt {
            self.fields.remove(&FieldId::Composer);
            // The same text goes on in the new field, with its undo steps.
            let buffer = ui.read::<Field, _>(msg::COMPOSER, |old| old.buffer().clone()).filter(|buffer| buffer.text() == view.text);
            let content = match &closed {
                Some((reason, prompt)) => self.style.composer_closed(reason, prompt.as_ref()),
                None => {
                    self.fields.insert(FieldId::Composer, TextInput::with_text(view.text.as_str()));
                    self.style.composer(&view, &prompt)
                }
            };
            set_slot(ui, msg::COMPOSER_SLOT, content);
            if let (Some(buffer), None) = (buffer, &closed) {
                // Its caret is known, too: put there anew, it would drop the selection.
                if let Some(known) = self.fields.get_mut(&FieldId::Composer) {
                    known.set_cursor(buffer.cursor());
                }
                ui.with::<Field, _>(msg::COMPOSER, |field| field.set_buffer(buffer));
            }
            self.drawn.focus = None;
        }
        if closed.is_none() {
            let old = before.as_ref().filter(|_| !rebuilt).map(|drawn| &drawn.extras);
            let parts = |view: &ComposerView| (view.banner.clone(), view.attachment.clone(), view.mention.clone(), view.commands.clone());
            if old.map(parts) != Some(parts(&view)) {
                set_slot(ui, msg::COMPOSER_EXTRAS, self.style.composer_extras(&view));
            }
            if old.map(|old| &old.timer) != Some(&view.timer) {
                set_slot(ui, msg::TIMER, self.style.timer(&view));
            }
            if old.is_some_and(|old| old.action != view.action) {
                let label = self.style.send_label(view.action, prompt.words);
                ui.with::<Button<Msg>, _>(msg::SEND, |button| button.set_label(label));
            }
            self.pull_text(FieldId::Composer, &view.text, ui);
            self.pull_caret(view.cursor, ui);
            let (marks, current) = (self.presenter.spelling_marks(), self.presenter.current_mark());
            ui.repaint_with::<Field>(msg::COMPOSER, |field| field.set_marks(marks, current));
        }
        self.drawn.composer = Some(ComposerDrawn { closed, extras: view, prompt });
    }

    /// Who writes where, for a composer that says so.
    fn prompt(&self) -> Prompt {
        let line = self.presenter.status_line();
        Prompt {
            user: line.profile,
            chat: line.chat.unwrap_or((' ', String::new())),
            vim_normal: line.mode == Some("NORMAL"),
            line: line.prompt,
            words: line.words,
        }
    }

    fn show_jump(&mut self, show: bool, ui: &mut Ui<Msg>) {
        if self.drawn.jump != show {
            self.drawn.jump = show;
            let button = if show { self.style.jump_button() } else { caute_ui::spacer::<Msg>().boxed_widget() };
            set_slot(ui, msg::JUMP, button);
        }
    }

    // ---- layers

    /// Forgets the decoded pictures of contacts and groups that nothing
    /// on screen shows any more.
    fn prune_avatars(&self) {
        let chats = self.shared.chats.borrow();
        let mut used: std::collections::HashSet<&str> = chats.iter().filter_map(|row| row.image.as_deref()).collect();
        let head = self.drawn.conversation.as_ref().and_then(|drawn| drawn.head.2.as_deref());
        used.extend(head);
        // The authors' pictures beside the messages.
        let rows = self.shared.rows.borrow();
        used.extend(rows.iter().filter_map(|row| match row {
            Row::Message(message) => message.avatar.as_deref(),
            _ => None,
        }));
        for shown in &self.layers {
            if let Modal::Sheet(sheet) = &shown.modal {
                used.extend(sheet.lines.iter().filter_map(|line| match line {
                    SheetLine::Person { image, .. } => image.as_deref(),
                    _ => None,
                }));
            }
        }
        self.shared.avatars.keep_only(&used);
    }

    fn reconcile_layers(&mut self, ui: &mut Ui<Msg>) {
        if self.layers.is_empty() && self.presenter.modals().is_empty() {
            return;
        }
        let modals = self.presenter.modals().to_vec();
        let keep = (0..self.layers.len().min(modals.len()))
            .find(|i| !same_layer(&self.layers[*i].modal, &modals[*i]) || !ui.has_layer(self.layers[*i].layer))
            .unwrap_or(self.layers.len().min(modals.len()));
        for shown in self.layers.drain(keep..).rev() {
            ui.close_layer(shown.layer);
        }
        self.fields.retain(|field, _| match field {
            FieldId::Form { depth, .. } | FieldId::SheetFilter { depth } => *depth < keep,
            _ => true,
        });
        for (depth, modal) in modals.iter().enumerate().take(keep) {
            if self.layers[depth].modal != *modal {
                self.update_layer(depth, modal, ui);
                self.layers[depth].modal = modal.clone();
            }
        }
        for (depth, modal) in modals.into_iter().enumerate().skip(keep) {
            let layer = self.open_layer(depth, &modal, ui);
            self.layers.push(Shown { modal, layer });
        }
    }

    /// Room for the scrolling part of a dialog, in logical pixels.
    fn dialog_room(ui: &Ui<Msg>) -> f32 {
        (ui.size().h as f32 / ui.theme().scale.max(0.1) - 230.0).clamp(140.0, 560.0)
    }

    fn open_layer(&mut self, depth: usize, modal: &Modal, ui: &mut Ui<Msg>) -> LayerId {
        match modal {
            Modal::Menu(menu) => {
                // About a word being written: under it, however it was asked for.
                let word = menu.about.clone().and_then(|range| ui.locate::<Field, _>(msg::COMPOSER, |field, cx| field.range_rect(cx, range)).flatten());
                let anchor = match (word, self.menu_at) {
                    (Some(word), _) => Anchor::Below(word),
                    (None, Some(at)) => Anchor::At(at),
                    (None, None) => Anchor::Center,
                };
                let widget = view::layers::menu(menu, depth, self.menu_at.is_none() || menu.about.is_some());
                ui.open_layer(LayerKind::Menu, anchor, Box::new(widget))
            }
            Modal::Confirm(confirm) => ui.show_dialog(view::layers::confirm(confirm, depth)),
            Modal::Form(form) => {
                for (index, field) in form.fields.iter().enumerate() {
                    self.fields.insert(FieldId::Form { depth, index }, field.input.clone());
                }
                ui.show_dialog(view::layers::form(form, depth))
            }
            Modal::Sheet(sheet) => {
                if let Some(filter) = &sheet.filter {
                    self.fields.insert(FieldId::SheetFilter { depth }, filter.clone());
                }
                ui.show_dialog(view::layers::sheet(sheet, depth, Self::dialog_room(ui), &self.shared.avatars))
            }
            Modal::Files(browser) => ui.show_dialog(view::layers::files(browser)),
            Modal::Help => ui.show_dialog(view::layers::help(Self::dialog_room(ui))),
        }
    }

    fn update_layer(&mut self, depth: usize, modal: &Modal, ui: &mut Ui<Msg>) {
        let ids = LayerIds::at(depth);
        match modal {
            Modal::Confirm(confirm) => set_slot(ui, ids.buttons(), view::layers::confirm_buttons(confirm, depth)),
            Modal::Form(form) => {
                ui.with::<Label, _>(ids.note(), |label| label.set_text(form.note.as_str()));
                for (index, field) in form.fields.iter().enumerate() {
                    self.pull_text(FieldId::Form { depth, index }, field.input.text(), ui);
                }
            }
            Modal::Sheet(sheet) => {
                let moved = !matches!(&self.layers[depth].modal, Modal::Sheet(old) if old.selected == sheet.selected);
                ui.with::<Label, _>(ids.title(), |label| label.set_text(sheet.title.as_str()));
                set_slot(ui, ids.body(), view::layers::sheet_lines(sheet, depth, &self.shared.avatars));
                if let Some(filter) = &sheet.filter {
                    self.pull_text(FieldId::SheetFilter { depth }, filter.text(), ui);
                }
                if moved {
                    Self::reveal_line(ids, sheet.selected, ui);
                }
            }
            // A menu walks its own entries; the chooser its own folders.
            Modal::Menu(_) | Modal::Files(_) | Modal::Help => {}
        }
    }

    /// Scrolls a sheet so that its selected line is in view.
    fn reveal_line(ids: LayerIds, line: usize, ui: &mut Ui<Msg>) {
        ui.layout_now();
        let rect = |widget: &dyn Widget<Msg>| widget.base().rect;
        let found = ui.read::<Pressable<Msg>, _>(ids.line(line), |widget| rect(widget));
        let area = ui.read::<ScrollArea<Msg>, _>(ids.scroll(), |area| (rect(area), area.offset()));
        let (Some(line), Some((area, offset))): (Option<Rect>, _) = (found, area) else {
            return;
        };
        let shift = if line.y < area.y {
            line.y - area.y
        } else if line.bottom() > area.bottom() {
            line.bottom() - area.bottom()
        } else {
            return;
        };
        ui.with::<ScrollArea<Msg>, _>(ids.scroll(), |area| area.set_offset(offset + shift));
    }

    // ---- window and focus

    fn reconcile_window(&mut self) {
        let status = self.presenter.status();
        let chat = self.drawn.conversation.as_ref().map(|drawn| drawn.head.0.as_str()).unwrap_or_default();
        let title = match (status.unread, chat.is_empty()) {
            (0, true) => "Caute".to_owned(),
            (0, false) => format!("{chat} - Caute"),
            (unread, true) => format!("({unread}) Caute"),
            (unread, false) => format!("({unread}) {chat} - Caute"),
        };
        if title != self.drawn.title {
            self.effects.title = Some(title.clone());
            self.drawn.title = title;
        }
        if status.unread > self.drawn.unread && !self.window_focused {
            self.effects.attention = true;
        }
        if status.unread != self.drawn.unread {
            self.effects.unread = Some(status.unread);
        }
        self.drawn.unread = status.unread;
    }

    /// The widget that should have the keys, by what the presenter says
    /// has the focus. `None`: no text field (keys go to the key map).
    fn wanted_focus(&self, screen: &Screen) -> Option<Id> {
        let top = self.presenter.modals().len().checked_sub(1);
        Some(field_widget(match (self.presenter.context(), screen, self.presenter.modals().last()) {
            (Context::Unlock, Screen::Unlock(view), _) if view.stage != UnlockStage::Busy => FieldId::Passphrase,
            (Context::FirstProfile, Screen::FirstProfile(form), _) => FieldId::FirstProfile(form.focused),
            (Context::ListSearch, ..) => FieldId::ListSearch,
            (Context::ChatSearch, ..) => FieldId::ChatSearch,
            (Context::Composer, ..) => FieldId::Composer,
            (Context::Form, _, Some(Modal::Form(form))) => FieldId::Form { depth: top?, index: form.focused },
            (Context::SheetSearch, ..) => FieldId::SheetFilter { depth: top? },
            _ => return None,
        }))
    }

    fn reconcile_focus(&mut self, screen: &Screen, ui: &mut Ui<Msg>) {
        let wanted = self.wanted_focus(screen);
        let current = ui.state().focus;
        let ours = current.is_none_or(|id| self.is_field(id));
        if wanted != self.drawn.focus {
            // The presenter moved the focus: the widgets follow.
            self.drawn.focus = wanted;
            if wanted.is_some() || ours {
                ui.focus(None);
                ui.focus(wanted);
            }
        } else if wanted.is_some() && current != wanted && ours {
            ui.focus(wanted);
        }
    }
}

/// `%20` and the like in the path of a `file://` address.
fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let escaped = (bytes[at] == b'%').then(|| text.get(at + 1..at + 3).and_then(|hex| u8::from_str_radix(hex, 16).ok())).flatten();
        match escaped {
            Some(byte) => {
                out.push(byte);
                at += 3;
            }
            None => {
                out.push(bytes[at]);
                at += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn blank_composer() -> ComposerView {
    ComposerView {
        text: String::new(),
        cursor: 0,
        banner: None,
        attachment: None,
        timer: None,
        mention: None,
        commands: None,
        disabled: None,
        action: "",
    }
}

/// `boxed` under a name that does not collide with the builder method.
trait BoxedWidget {
    fn boxed_widget(self) -> W;
}

impl<T: Widget<Msg> + 'static> BoxedWidget for T {
    fn boxed_widget(self) -> W {
        Box::new(self)
    }
}
