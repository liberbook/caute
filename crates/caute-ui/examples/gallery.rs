//! Every widget of the toolkit on one page, and a chat-like screen.
//!
//! ```text
//! cargo run --release -p caute-ui --example gallery                       # a window
//! cargo run --release -p caute-ui --example gallery -- --page chat --theme dark
//! cargo run --release -p caute-ui --example gallery -- --render out.png   # no window
//! cargo run --release -p caute-ui --example gallery -- --bench            # paint timings
//! ```
//!
//! Options: `--page gallery|chat`, `--theme light|dark`, `--size WxH`,
//! `--scale F`, `--overlay menu|dialog|chooser|notice` (with `--render`),
//! `--exit-after-ms N` and `--auto` (scroll and type by itself, to
//! measure a real window).

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use caute_ui::draw::{encode_png, Align, FontSet, Point, Theme};
use caute_ui::{
    column, gap, row, spacer, App, Avatar, Badge, Button, Checkbox, CrossAlign, Dialog, FileChooser, Harness, Icon,
    IconView, Id, Image, ImageSource, Key, KeyEvent, Label, Menu, Mods, Paint, Panel, Place, Pressable,
    ProgressBar, RichSpan, RichText, RowAlign, ScrollArea, Separator, Slot, Split, Stack, TextInput, Ui,
    VirtualList, Waker, Widget, WidgetExt, Window, WindowOptions,
};

#[derive(Debug, Clone)]
enum Msg {
    Page(Page),
    ToggleTheme,
    ContextMenu(Point),
    AskDelete,
    OpenFile,
    SaveFile,
    Notice(String),
    ChatSelected(usize),
    Send(String),
    Link(u32),
    FileChosen(PathBuf),
    JumpToBottom,
    Scrolled { at_bottom: bool },
    /// From the `--auto` thread.
    Auto(u32),
    Nothing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Page {
    Gallery,
    Chat,
}

const PAGE: Id = Id::named(1);
const MESSAGES: Id = Id::named(2);
const COMPOSER: Id = Id::named(3);
const CHATS: Id = Id::named(4);
const JUMP: Id = Id::named(5);

/// Rows in the demo conversation: enough to show that the list does not
/// care how many there are.
const HISTORY: usize = 100_000;

// ----- demo content -----

/// A picture made on the spot: a gradient with a sun, as a PNG file.
fn demo_picture(width: u32, height: u32, seed: u32) -> Vec<u8> {
    let mut pixels = Vec::with_capacity((width * height) as usize);
    let (sun_x, sun_y, sun_r) = (width as f32 * 0.7, height as f32 * 0.35, height as f32 * 0.18);
    for y in 0..height {
        for x in 0..width {
            let t = y as f32 / height as f32;
            let hill = height as f32 * (0.72 + 0.08 * ((x as f32 / width as f32 * 6.3 + seed as f32).sin()));
            let (r, g, b) = if (y as f32) > hill {
                (40.0 + 30.0 * t, 110.0 + 40.0 * (1.0 - t), 70.0)
            } else if (x as f32 - sun_x).hypot(y as f32 - sun_y) < sun_r {
                (255.0, 225.0, 120.0)
            } else {
                let shift = (seed % 3) as f32 * 30.0;
                (90.0 + 120.0 * t + shift, 150.0 + 60.0 * t, 235.0 - 60.0 * t)
            };
            pixels.push(((r.min(255.0) as u32) << 16) | ((g.min(255.0) as u32) << 8) | b.min(255.0) as u32);
        }
    }
    encode_png(&pixels, width, height).unwrap_or_default()
}

/// The picture as a `data:` URI, the form in which chat thumbnails arrive.
fn data_uri(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::from("data:image/png;base64,");
    for chunk in bytes.chunks(3) {
        let n = chunk.iter().fold(0u32, |n, b| (n << 8) | u32::from(*b)) << (8 * (3 - chunk.len()));
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(ALPHABET[((n >> (18 - 6 * i)) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

const NAMES: [&str; 12] = [
    "Alice Liddell",
    "Борис Пастернак",
    "Charlie Chaplin",
    "Design team",
    "Ελένη Παπαδοπούλου",
    "田中 太郎",
    "Grace Hopper",
    "Family 👨\u{200d}👩\u{200d}👧",
    "Ivan",
    "SimpleX users group",
    "Notes to self",
    "Katherine Johnson",
];

const PREVIEWS: [&str; 8] = [
    "See you tomorrow at ten, then.",
    "Отправил файл, посмотри когда будет время",
    "😀 That was a good one!",
    "The build is green again after the last fix",
    "Photo",
    "こんにちは、元気ですか？",
    "Can you review my changes before lunch? They touch the layout code and the list.",
    "ok 👍",
];

struct Shared {
    /// Pictures used by the demo, decoded on demand by the widgets.
    photo: ImageSource,
    thumbnail: ImageSource,
    portrait: ImageSource,
    /// Messages typed into the composer, after the generated history.
    sent: RefCell<Vec<String>>,
    selected_chat: RefCell<usize>,
}

fn shared() -> Rc<Shared> {
    let thumbnail = data_uri(&demo_picture(96, 64, 1));
    Rc::new(Shared {
        photo: ImageSource::from_bytes(demo_picture(480, 320, 0)),
        thumbnail: ImageSource::from_data_uri(&thumbnail).expect("a valid data URI"),
        portrait: ImageSource::from_bytes(demo_picture(120, 120, 2)),
        sent: RefCell::new(Vec::new()),
        selected_chat: RefCell::new(2),
    })
}

// ----- the chat screen -----

fn chat_row(index: usize, shared: &Rc<Shared>) -> Box<dyn Widget<Msg>> {
    let name = NAMES[index % NAMES.len()];
    let unread = match index % 5 {
        1 => 3,
        3 => 128,
        _ => 0,
    };
    let avatar = Avatar::new(name).size(44.0).image((index % 4 == 2).then(|| shared.portrait.clone()));
    let mut title = row::<Msg>().gap(6.0).flex(1, Label::new(name).bold());
    title = title.child(Label::new(format!("{:02}:{:02}", 23 - index % 24, (index * 7) % 60)).size(12.0).muted());
    let mut preview = row::<Msg>().gap(6.0).flex(1, Label::new(PREVIEWS[index % PREVIEWS.len()]).size(13.0).muted());
    if unread > 0 {
        let badge = Badge::count(unread);
        preview = preview.child(if index % 10 == 3 { badge.muted() } else { badge });
    }
    let content = row()
        .gap(10.0)
        .padding((12.0, 8.0))
        .child(avatar)
        .flex(1, column().gap(3.0).child(title).child(preview));
    Pressable::new(content)
        .selected(*shared.selected_chat.borrow() == index)
        .on_click(move || Msg::ChatSelected(index))
        .on_context(Msg::ContextMenu)
        .boxed()
}

/// The text of a generated message, as styled runs.
fn message_runs(index: usize) -> Vec<RichSpan> {
    match index % 9 {
        0 => vec![RichSpan::new("Good morning! Did you see the "), RichSpan::new("release notes").bold(), RichSpan::new("?")],
        1 => vec![
            RichSpan::new("Yes — the part about "),
            RichSpan::new("virtual lists").italic(),
            RichSpan::new(" is what we needed. Details: "),
            RichSpan::new("https://simplex.chat/blog").link(1),
        ],
        2 => vec![RichSpan::new("Привет! Как дела? Сегодня отличная погода, пойдём гулять в парк после работы.")],
        3 => vec![
            RichSpan::new("Run "),
            RichSpan::new("cargo test -p caute-ui").code(),
            RichSpan::new(" and then "),
            RichSpan::new("cargo clippy").code(),
            RichSpan::new(" before you push."),
        ],
        4 => vec![RichSpan::new("😀🎉👍 Emoji work, also in sequences: 👨\u{200d}👩\u{200d}👧 🇫🇷 👍🏽 ✅ ⭐")],
        5 => vec![
            RichSpan::new("日本語のテキストも折り返されます。漢字、ひらがな、カタカナ。"),
            RichSpan::new(" 中文也可以。").color(Paint::Muted),
        ],
        6 => vec![
            RichSpan::new("This one was "),
            RichSpan::new("wrong").strike(),
            RichSpan::new(" corrected, and it is long enough to wrap over several lines in a bubble of ordinary width, which is the common case for the messages people actually write to each other."),
        ],
        7 => vec![RichSpan::new("ok")],
        _ => vec![
            RichSpan::new("Unshaped scripts are drawn letter by letter: "),
            RichSpan::new("مرحبا بالعالم").color(Paint::Muted),
            RichSpan::new(" · "),
            RichSpan::new("नमस्ते").color(Paint::Muted),
        ],
    }
}

fn message_row(index: usize, shared: &Rc<Shared>) -> Box<dyn Widget<Msg>> {
    let typed = index.checked_sub(HISTORY).and_then(|i| shared.sent.borrow().get(i).cloned());
    let sent = typed.is_some() || index.is_multiple_of(3);
    let mut content = column::<Msg>().gap(5.0).align(CrossAlign::Start);
    if !sent {
        let name = NAMES[index % 4];
        content = content.child(Label::new(name).size(12.5).bold().color(Paint::Accent));
    }
    match (typed, index % 14) {
        (Some(text), _) => content = content.child(RichText::plain(text).selectable()),
        (None, 5) => {
            content = content
                .child(Image::new(shared.photo.clone()).max_size(360.0, 260.0).radius(10.0))
                .child(RichText::plain("The view from the hill this morning.").selectable());
        }
        (None, 10) => {
            // A file being received.
            let file = row()
                .gap(10.0)
                .child(Panel::new(IconView::new(Icon::File).color(Paint::Accent)).padding(8.0).background(Paint::Background).radius(8.0))
                .child(
                    column()
                        .gap(5.0)
                        .align(CrossAlign::Start)
                        .child(Label::new("holiday-photos.zip").bold())
                        .child(Panel::new(ProgressBar::new((index % 100) as f32 / 100.0)).width(220.0))
                        .child(Label::new(format!("{} of 12.4 MB", caute_ui::format_size(124_000 * (index % 100) as u64))).size(12.0).muted()),
                );
            content = content.child(file);
        }
        (None, 12) => {
            content = content
                .child(Image::new(shared.thumbnail.clone()).radius(8.0))
                .child(RichText::plain("A thumbnail that arrived as a data URI.").selectable());
        }
        (None, _) => {
            content = content.child(RichText::new(message_runs(index)).selectable().on_link(Msg::Link));
        }
    }
    let mut meta = row::<Msg>().gap(4.0).child(
        Label::new(format!("{:02}:{:02}", (index / 60) % 24, index % 60)).size(11.5).muted(),
    );
    if sent {
        let (icon, tint) = if index.is_multiple_of(2) { (Icon::DoubleCheck, Paint::Accent) } else { (Icon::Check, Paint::Muted) };
        meta = meta.child(IconView::new(icon).size(15.0).color(tint));
    }
    content = content.child_aligned(CrossAlign::End, meta);

    let fill = if sent { Paint::Selection } else { Paint::SurfaceHover };
    let bubble = Panel::new(content).padding((12.0, 8.0)).background(fill).radius(14.0).max_width(520.0);
    let bubble = Pressable::new(bubble).no_highlight().on_context(Msg::ContextMenu);
    Panel::new(bubble).align_x(if sent { Place::End } else { Place::Start }).padding((14.0, 3.0)).boxed()
}

fn chat_page(shared: &Rc<Shared>) -> Box<dyn Widget<Msg>> {
    let for_list = Rc::clone(shared);
    let chats = VirtualList::new(400, move |index| chat_row(index, &for_list)).with_id(CHATS);
    let left = column()
        .child(
            row()
                .gap(8.0)
                .padding((12.0, 10.0))
                .flex(1, TextInput::field().placeholder("Search"))
                .child(Button::icon(Icon::Plus).on_click(|| Msg::Notice("New chat".into()))),
        )
        .child(Separator::horizontal())
        .flex(1, chats);
    let left = Panel::new(left).background(Paint::Surface);

    let header = row()
        .gap(10.0)
        .padding((14.0, 8.0))
        .child(Avatar::new(NAMES[2]).size(36.0).image(Some(shared.portrait.clone())))
        .flex(
            1,
            column()
                .gap(1.0)
                .child(Label::new(NAMES[2]).bold())
                .child(Label::new("connected · end-to-end encrypted").size(12.0).muted()),
        )
        .child(Button::icon(Icon::Search).on_click(|| Msg::Notice("Search in chat".into())))
        .child(Button::icon(Icon::More).on_click(|| Msg::ContextMenu(Point::new(100_000, 60))));

    let for_messages = Rc::clone(shared);
    let total = HISTORY + shared.sent.borrow().len();
    let messages = VirtualList::new(total, move |index| message_row(index, &for_messages))
        .chat()
        .on_scroll(|_, at_bottom| Some(Msg::Scrolled { at_bottom }))
        .with_id(MESSAGES);
    // The "jump to bottom" button floats over the list's corner.
    let jump = Slot::new(spacer::<Msg>()).with_id(JUMP);
    let conversation = Stack::new().child(messages).placed(Place::End, Place::End, Panel::new(jump).padding(18.0));

    let composer = row()
        .gap(8.0)
        .padding((12.0, 10.0))
        .align(CrossAlign::End)
        .child(Button::icon(Icon::Attach).on_click(|| Msg::OpenFile))
        .flex(
            1,
            TextInput::area()
                .placeholder("Message")
                .lines(1, 6)
                .submit_on_enter()
                .on_submit(|text| Msg::Send(text.to_owned()))
                .with_id(COMPOSER),
        )
        .child(Button::icon(Icon::Smile).on_click(|| Msg::Notice("Emoji".into())))
        .child(Button::new("Send").with_icon(Icon::ArrowUp).primary().on_click(|| Msg::Send(String::new())));

    let right = column()
        .child(Panel::new(header).background(Paint::Surface))
        .child(Separator::horizontal())
        .flex(1, conversation)
        .child(Separator::horizontal())
        .child(Panel::new(composer).background(Paint::Surface));

    Split::new(left, right, 320.0).min_sizes(220.0, 360.0).boxed()
}

fn jump_button() -> Panel<Msg> {
    let button = Button::icon(Icon::ChevronDown).on_click(|| Msg::JumpToBottom);
    Panel::new(button).background(Paint::Surface).border(Paint::Border).radius(18.0).padding(2.0)
}

// ----- the gallery page -----

fn section(title: &str, content: impl Widget<Msg> + 'static) -> impl Widget<Msg> {
    column()
        .gap(10.0)
        .child(Label::new(title).size(12.0).bold().color(Paint::Muted))
        .child(Panel::new(content).align_x(Place::Start))
}

fn gallery_page(shared: &Rc<Shared>) -> Box<dyn Widget<Msg>> {
    let buttons = row()
        .gap(10.0)
        .child(Button::new("Primary").primary().on_click(|| Msg::Notice("Primary pressed".into())))
        .child(Button::new("Secondary").on_click(|| Msg::AskDelete))
        .child(Button::new("Delete").danger().with_icon(Icon::Trash).on_click(|| Msg::AskDelete))
        .child(Button::new("Flat").flat().on_click(|| Msg::Nothing))
        .child(Button::new("Disabled").enabled(false))
        .child(Button::new("Open…").with_icon(Icon::Folder).on_click(|| Msg::OpenFile))
        .child(Button::new("Save as…").on_click(|| Msg::SaveFile))
        .child(Button::icon(Icon::Attach).on_click(|| Msg::Nothing))
        .child(Button::icon(Icon::Settings).on_click(|| Msg::Nothing));

    let checks = row()
        .gap(22.0)
        .child(Checkbox::new("Checkbox", true))
        .child(Checkbox::new("Unchecked", false))
        .child(Checkbox::toggle("Toggle on", true))
        .child(Checkbox::toggle("Toggle off", false))
        .child(Badge::count(3))
        .child(Badge::count(128))
        .child(Badge::count(7).muted())
        .child(Badge::new("new").colors(Paint::Success, Paint::OnAccent));

    let avatars = row()
        .gap(12.0)
        .child(Avatar::new("Alice Liddell").size(48.0))
        .child(Avatar::new("Борис Пастернак").size(48.0))
        .child(Avatar::new("田中 太郎").size(48.0))
        .child(Avatar::new("Grace").size(48.0).image(Some(shared.portrait.clone())))
        .child(Avatar::new("Ivan").size(32.0))
        .child(Avatar::new("Small one").size(24.0))
        .child(gap(8.0, 1.0))
        .child(
            column()
                .gap(8.0)
                .child(Panel::new(ProgressBar::new(0.0)).width(220.0))
                .child(Panel::new(ProgressBar::new(0.35)).width(220.0))
                .child(Panel::new(ProgressBar::new(1.0)).width(220.0)),
        );

    let fields = row()
        .gap(12.0)
        .align(CrossAlign::Start)
        .child(Panel::new(TextInput::field().placeholder("Text field")).width(200.0))
        .child(Panel::new(TextInput::field().text_value("With text 😀 и кириллица")).width(220.0))
        .child(Panel::new(TextInput::password().text_value("secret")).width(140.0))
        .child(
            Panel::new(TextInput::area().lines(3, 5).text_value("A text area.\nIt grows with its content\nup to five lines, then scrolls."))
                .width(260.0),
        );

    let labels = column()
        .gap(4.0)
        .child(Label::new("Heading, 20 px bold").size(20.0).bold())
        .child(Label::new("Body text, 14 px. Ελληνικά, Кириллица, 日本語, 한국어."))
        .child(Label::new("Muted secondary text, 12 px").size(12.0).muted())
        .child(Label::new("Monospace: fn main() { println!(\"hi\"); }").mono())
        .child(Panel::new(Label::new("A long single line is cut with an ellipsis when it does not fit the room it is given")).width(360.0))
        .child(
            Panel::new(Label::new("A wrapped label breaks into as many lines as it needs to show all of its words.").wrap())
                .width(360.0),
        );

    let rich = Panel::new(
        RichText::new(vec![
            RichSpan::new("Rich text: "),
            RichSpan::new("bold").bold(),
            RichSpan::new(", "),
            RichSpan::new("italic").italic(),
            RichSpan::new(", "),
            RichSpan::new("bold italic").bold().italic(),
            RichSpan::new(", "),
            RichSpan::new("struck").strike(),
            RichSpan::new(", "),
            RichSpan::new("underlined").underline(),
            RichSpan::new(", "),
            RichSpan::new("inline code").code(),
            RichSpan::new(", a "),
            RichSpan::new("link").link(1),
            RichSpan::new(", "),
            RichSpan::new("coloured").color(Paint::Danger),
            RichSpan::new(", "),
            RichSpan::new("larger").size(1.4),
            RichSpan::new(".\nEmoji 😀 🎉 👍🏽 👨\u{200d}👩\u{200d}👧 🇯🇵 ✅ ❤\u{fe0f} · CJK 漢字かな · Arabic مرحبا · Hindi नमस्ते · tabs\tand\ttabs.\nSelect this text with the mouse; Ctrl+C copies."),
        ])
        .selectable()
        .on_link(Msg::Link),
    )
    .width(640.0);

    let mut icons = row::<Msg>().gap(10.0);
    for icon in Icon::ALL {
        icons = icons.child(IconView::new(icon));
    }

    let pictures = row()
        .gap(12.0)
        .align(CrossAlign::Start)
        .child(Image::new(shared.photo.clone()).max_size(210.0, 140.0).radius(8.0))
        .child(Image::new(shared.photo.clone()).cover(100.0, 140.0).radius(8.0))
        .child(Image::new(shared.thumbnail.clone()))
        .child(Image::new(ImageSource::from_bytes(b"broken".to_vec())));

    let bubbles = row()
        .gap(12.0)
        .align(CrossAlign::Start)
        .child(
            Panel::new(RichText::plain("A received bubble").selectable())
                .padding((12.0, 8.0))
                .background(Paint::SurfaceHover)
                .radius(14.0),
        )
        .child(Panel::new(RichText::plain("A sent bubble")).padding((12.0, 8.0)).background(Paint::Selection).radius(14.0))
        .child(Panel::new(Label::new("Bordered panel")).padding((12.0, 8.0)).border(Paint::Border).radius(8.0))
        .child(Panel::new(Label::new("Centred").align(Align::Center)).width(120.0).padding((0.0, 8.0)).background(Paint::Surface).radius(8.0));

    let page = column()
        .gap(22.0)
        .padding(24.0)
        .child(section("BUTTONS", buttons))
        .child(section("CHECKS, TOGGLES, BADGES", checks))
        .child(section("AVATARS, PROGRESS", avatars))
        .child(section("TEXT INPUT", fields))
        .child(section("LABELS", labels))
        .child(section("RICH TEXT", rich))
        .child(section("ICONS", icons))
        .child(section("PICTURES", pictures))
        .child(section("PANELS", bubbles));
    ScrollArea::new(page).boxed()
}

fn page(which: Page, shared: &Rc<Shared>) -> Box<dyn Widget<Msg>> {
    match which {
        Page::Gallery => gallery_page(shared),
        Page::Chat => chat_page(shared),
    }
}

fn root(which: Page, shared: &Rc<Shared>) -> Box<dyn Widget<Msg>> {
    let bar = row()
        .gap(8.0)
        .padding((12.0, 6.0))
        .child(Button::new("Gallery").flat().on_click(|| Msg::Page(Page::Gallery)))
        .child(Button::new("Chat").flat().on_click(|| Msg::Page(Page::Chat)))
        .flex(1, spacer())
        .child(Button::new("Menu").flat().on_click(|| Msg::ContextMenu(Point::new(100_000, 44))))
        .child(Button::new("Dialog").flat().on_click(|| Msg::AskDelete))
        .child(Button::new("Light / dark").flat().on_click(|| Msg::ToggleTheme));
    let mut slot = Slot::new(spacer::<Msg>()).with_id(PAGE);
    slot.set_boxed(page(which, shared));
    column()
        .child(Panel::new(bar).background(Paint::Surface))
        .child(Separator::horizontal())
        .flex(1, slot)
        .boxed()
}

// ----- behaviour -----

fn context_menu() -> Menu<Msg> {
    Menu::new()
        .item_with_icon(Icon::Reply, "Reply", || Msg::Notice("Reply".into()))
        .entry("Copy", Some(Icon::Copy), "Ctrl+C", false, true, || Msg::Notice("Copied".into()))
        .item_with_icon(Icon::Edit, "Edit", || Msg::Notice("Edit".into()))
        .entry("Forward", None, "", false, false, || Msg::Nothing)
        .separator()
        .danger(Icon::Trash, "Delete", || Msg::AskDelete)
}

fn delete_dialog() -> Dialog<Msg> {
    Dialog::confirm(
        "Delete message?",
        "The message will be deleted for you. This cannot be undone.",
        "Delete",
        || Msg::Notice("Deleted".into()),
        || Msg::Nothing,
    )
}

struct Demo {
    shared: Rc<Shared>,
    last_dir: PathBuf,
}

impl Demo {
    fn apply(&mut self, message: Msg, ui: &mut Ui<Msg>) {
        match message {
            Msg::Page(which) => {
                let content = page(which, &self.shared);
                ui.with::<Slot<Msg>, _>(PAGE, |slot| slot.set_boxed(content));
            }
            Msg::ToggleTheme => {
                let scale = ui.theme().scale;
                let next = if ui.theme().dark { Theme::light() } else { Theme::dark() };
                ui.set_theme(next.with_scale(scale));
            }
            Msg::ContextMenu(at) => {
                ui.show_menu(context_menu(), at);
            }
            Msg::AskDelete => {
                ui.show_dialog(delete_dialog());
            }
            Msg::OpenFile => {
                ui.show_dialog(FileChooser::open(&self.last_dir, Msg::FileChosen));
            }
            Msg::SaveFile => {
                ui.show_dialog(FileChooser::save(&self.last_dir, "picture.png", Msg::FileChosen));
            }
            Msg::FileChosen(path) => {
                if let Some(dir) = path.parent() {
                    self.last_dir = dir.to_path_buf();
                }
                let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                ui.show_notice(format!("Chosen: {name}"), Duration::from_secs(3));
            }
            Msg::Notice(text) => {
                ui.show_notice(text, Duration::from_secs(2));
            }
            Msg::ChatSelected(index) => {
                *self.shared.selected_chat.borrow_mut() = index;
                ui.with::<VirtualList<Msg>, _>(CHATS, |list| list.invalidate_all());
            }
            Msg::Send(text) => {
                // The button sends what is in the composer.
                let text = if text.is_empty() {
                    ui.with::<TextInput<Msg>, _>(COMPOSER, |composer| composer.text().to_owned()).unwrap_or_default()
                } else {
                    text
                };
                if text.trim().is_empty() {
                    return;
                }
                self.shared.sent.borrow_mut().push(text.trim().to_owned());
                ui.with::<TextInput<Msg>, _>(COMPOSER, |composer| composer.clear());
                ui.with::<VirtualList<Msg>, _>(MESSAGES, |list| {
                    list.append(1);
                    list.scroll_to_bottom();
                });
                ui.focus(Some(COMPOSER));
            }
            Msg::Link(id) => {
                ui.show_notice(format!("Link {id} clicked"), Duration::from_secs(2));
            }
            Msg::JumpToBottom => {
                ui.with::<VirtualList<Msg>, _>(MESSAGES, |list| list.scroll_to_bottom());
                ui.with::<Slot<Msg>, _>(JUMP, |slot| slot.set(spacer::<Msg>()));
            }
            Msg::Scrolled { at_bottom } => {
                // Only touch the tree when the button has to come or go.
                let shown = ui.with::<Slot<Msg>, _>(JUMP, |_| ()).is_some() && self.jump_shown(ui);
                if at_bottom == shown {
                    ui.with::<Slot<Msg>, _>(JUMP, |slot| {
                        if at_bottom {
                            slot.set(spacer::<Msg>());
                        } else {
                            slot.set(jump_button());
                        }
                    });
                }
            }
            Msg::Auto(step) => {
                if step == 250 {
                    // Memory while everything is loaded and on screen.
                    println!("RSS while running: {} MB", rss_kb().map_or(0, |kb| kb / 1024));
                }
                // Scroll a little each step; every so often type a letter.
                ui.with::<VirtualList<Msg>, _>(MESSAGES, |list| list.scroll_pages(if step % 200 < 100 { -0.08 } else { 0.08 }));
                if step % 5 == 0 {
                    ui.with::<TextInput<Msg>, _>(COMPOSER, |composer| composer.insert("a"));
                }
            }
            Msg::Nothing => {}
        }
    }

    fn jump_shown(&self, ui: &mut Ui<Msg>) -> bool {
        ui.with::<Slot<Msg>, _>(JUMP, |slot| slot.base().rect.w > 0).unwrap_or(false)
    }
}

impl App<Msg> for Demo {
    fn start(&mut self, ui: &mut Ui<Msg>, _window: &mut Window) {
        if ui.contains(COMPOSER) {
            ui.focus(Some(COMPOSER));
        }
    }

    fn update(&mut self, message: Msg, ui: &mut Ui<Msg>, _window: &mut Window) {
        self.apply(message, ui);
    }

    fn key(&mut self, key: &KeyEvent, ui: &mut Ui<Msg>, window: &mut Window) -> bool {
        match key.key {
            // Paging keys the composer did not use scroll the conversation.
            Key::PageUp | Key::PageDown => {
                let pages = if key.key == Key::PageUp { -0.9 } else { 0.9 };
                ui.with::<VirtualList<Msg>, _>(MESSAGES, |list| list.scroll_pages(pages)).is_some()
            }
            Key::Char('q') if key.mods == Mods::CTRL => {
                window.exit();
                true
            }
            Key::Escape => ui.close_top_layer(),
            _ => false,
        }
    }

    fn file_dropped(&mut self, path: PathBuf, _pos: Point, ui: &mut Ui<Msg>, _window: &mut Window) {
        ui.show_notice(format!("Dropped: {}", path.display()), Duration::from_secs(3));
    }

    fn close_requested(&mut self, _ui: &mut Ui<Msg>, _window: &mut Window) -> bool {
        true
    }
}

// ----- command line -----

struct Options {
    page: Page,
    dark: bool,
    size: (u32, u32),
    scale: f32,
    render: Option<PathBuf>,
    overlay: Option<String>,
    exit_after: Option<Duration>,
    auto: bool,
    bench: bool,
    scroll_to: Option<usize>,
}

fn options() -> Result<Options, String> {
    let mut options = Options {
        page: Page::Gallery,
        dark: false,
        size: (1280, 800),
        scale: 1.0,
        render: None,
        overlay: None,
        exit_after: None,
        auto: false,
        bench: false,
        scroll_to: None,
    };
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut value = |name: &str| args.next().ok_or(format!("{name} needs a value"));
        match arg.as_str() {
            "--page" => {
                options.page = match value("--page")?.as_str() {
                    "gallery" => Page::Gallery,
                    "chat" => Page::Chat,
                    other => return Err(format!("unknown page {other}")),
                }
            }
            "--theme" => options.dark = value("--theme")? == "dark",
            "--size" => {
                let text = value("--size")?;
                let (w, h) = text.split_once('x').ok_or("--size takes WxH")?;
                options.size = (w.parse().map_err(|_| "bad width")?, h.parse().map_err(|_| "bad height")?);
            }
            "--scale" => options.scale = value("--scale")?.parse().map_err(|_| "bad scale")?,
            "--render" => options.render = Some(PathBuf::from(value("--render")?)),
            "--overlay" => options.overlay = Some(value("--overlay")?),
            "--scroll-to" => options.scroll_to = Some(value("--scroll-to")?.parse().map_err(|_| "bad row")?),
            "--exit-after-ms" => {
                let ms: u64 = value("--exit-after-ms")?.parse().map_err(|_| "bad time")?;
                options.exit_after = Some(Duration::from_millis(ms));
            }
            "--auto" => options.auto = true,
            "--bench" => options.bench = true,
            other => return Err(format!("unknown option {other}")),
        }
    }
    Ok(options)
}

fn theme(options: &Options) -> Theme {
    let theme = if options.dark { Theme::dark() } else { Theme::light() };
    theme.with_scale(options.scale)
}

/// Where the demo's file chooser starts: a scratch folder with a few
/// files, so that screenshots show no real directory.
fn demo_folder() -> PathBuf {
    let dir = std::env::temp_dir().join("caute-ui-gallery");
    for sub in ["Documents", "Pictures", "Music"] {
        let _ = std::fs::create_dir_all(dir.join(sub));
    }
    let _ = std::fs::write(dir.join("notes.txt"), "notes\n");
    let _ = std::fs::write(dir.join("report-2026.pdf"), vec![0u8; 348_211]);
    let _ = std::fs::write(dir.join("holiday.jpg"), vec![0u8; 2_400_000]);
    dir
}

fn headless(options: &Options, shared: &Rc<Shared>) -> Harness<Msg> {
    let (width, height) = options.size;
    Harness::with(
        root(options.page, shared),
        (width as f32 * options.scale) as i32,
        (height as f32 * options.scale) as i32,
        theme(options),
        Rc::new(FontSet::system()),
    )
}

fn render(options: &Options, path: &std::path::Path) -> Result<(), String> {
    let shared = shared();
    let mut harness = headless(options, &shared);
    let mut demo = Demo { shared, last_dir: demo_folder() };
    let width = harness.ui.size().w.max(1) as f32;
    harness.render();
    if options.page == Page::Chat {
        harness.ui.focus(Some(COMPOSER));
        if let Some(row) = options.scroll_to {
            harness.ui.with::<VirtualList<Msg>, _>(MESSAGES, |list| list.scroll_to(row, RowAlign::Top));
            demo.apply(Msg::Scrolled { at_bottom: false }, &mut harness.ui);
        }
        harness.type_text("Typing a reply 😀");
        // Something selected and something under the pointer.
        harness.pointer_move((width * 0.1) as i32, harness.ui.size().h / 2);
    }
    match options.overlay.as_deref() {
        Some("menu") => demo.apply(Msg::ContextMenu(Point::new(harness.ui.size().w / 2, harness.ui.size().h / 3)), &mut harness.ui),
        Some("dialog") => demo.apply(Msg::AskDelete, &mut harness.ui),
        Some("chooser") => demo.apply(Msg::OpenFile, &mut harness.ui),
        Some("notice") => demo.apply(Msg::Notice("Message deleted".into()), &mut harness.ui),
        Some(other) => return Err(format!("unknown overlay {other}")),
        None => {}
    }
    if options.overlay.as_deref() == Some("menu") {
        harness.key(Key::Down, Mods::NONE);
        harness.key(Key::Down, Mods::NONE);
    }
    harness.save_png(path).map_err(|e| format!("{}: {e}", path.display()))
}

fn rss_kb() -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let line = status.lines().find(|line| line.starts_with("VmRSS:"))?;
    line.split_whitespace().nth(1)?.parse().ok()
}

fn report(what: &str, stats: caute_ui::FrameStats) {
    let average = |total: Duration, frames: u32| {
        if frames == 0 {
            0.0
        } else {
            total.as_secs_f64() * 1e3 / f64::from(frames)
        }
    };
    println!(
        "{what}: {} full frames, average {:.2} ms, worst {:.2} ms; {} partial frames, average {:.2} ms, worst {:.2} ms; present average {:.2} ms; RSS {} MB",
        stats.full_frames,
        average(stats.full_total, stats.full_frames),
        stats.full_max.as_secs_f64() * 1e3,
        stats.partial_frames,
        average(stats.partial_total, stats.partial_frames),
        stats.partial_max.as_secs_f64() * 1e3,
        average(stats.present_total, stats.full_frames + stats.partial_frames),
        rss_kb().map_or(0, |kb| kb / 1024),
    );
}

/// Paint timings without a window: the same code path as on screen
/// except for the copy to the display.
fn bench(options: &Options) {
    let started = Instant::now();
    let shared = shared();
    let mut harness = headless(options, &shared);
    harness.render();
    println!("first frame (fonts loaded, glyphs rasterised, pictures decoded): {:.1} ms", started.elapsed().as_secs_f64() * 1e3);
    let time = |name: &str, runs: u32, harness: &mut Harness<Msg>, f: &mut dyn FnMut(&mut Harness<Msg>, u32)| {
        let mut total = Duration::ZERO;
        let mut worst = Duration::ZERO;
        for run in 0..runs {
            let started = Instant::now();
            f(harness, run);
            let took = started.elapsed();
            total += took;
            worst = worst.max(took);
        }
        println!("{name}: average {:.3} ms, worst {:.3} ms over {runs} runs", total.as_secs_f64() * 1e3 / f64::from(runs), worst.as_secs_f64() * 1e3);
    };
    let (w, h) = (harness.ui.size().w, harness.ui.size().h);
    time("full repaint", 200, &mut harness, &mut |h, _| {
        h.render();
    });
    time("full layout + repaint", 200, &mut harness, &mut |h, _| {
        h.ui.request_layout();
        h.render();
    });
    time("resize by a few pixels (every text wrapped again) + repaint", 100, &mut harness, &mut |hn, run| {
        hn.resize(w - 40 + (run as i32 % 5) * 10, h);
        hn.render();
    });
    harness.resize(w, h);
    harness.render();
    if options.page == Page::Chat {
        time("wheel notch in the conversation (event + layout of new rows + paint)", 300, &mut harness, &mut |hn, run| {
            hn.wheel(w * 2 / 3, h / 2, if run % 100 < 50 { -120.0 } else { 120.0 });
            hn.paint_damage();
        });
        time("jump to a random row (all rows new)", 100, &mut harness, &mut |hn, run| {
            let row = (run as usize * 7919) % HISTORY;
            hn.ui.with::<VirtualList<Msg>, _>(MESSAGES, |list| list.scroll_to(row, RowAlign::Center));
            hn.paint_damage();
        });
        harness.ui.focus(Some(COMPOSER));
        time("typing a character in the composer (event + paint of the damage)", 300, &mut harness, &mut |hn, run| {
            if run % 60 == 59 {
                hn.key(Key::Char('a'), Mods::CTRL);
                hn.key(Key::Backspace, Mods::NONE);
            } else {
                hn.type_text("a");
            }
            hn.paint_damage();
        });
        time("pointer move over the chat list (hover repaint)", 300, &mut harness, &mut |hn, run| {
            hn.pointer_move(100, 120 + (run as i32 * 13) % (h - 200));
            hn.paint_damage();
        });
    }
    println!("RSS {} MB, image cache {} KB", rss_kb().map_or(0, |kb| kb / 1024), harness.ui.images().bytes() / 1024);
}

fn main() {
    let options = match options() {
        Ok(options) => options,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(2);
        }
    };
    if options.bench {
        bench(&options);
        return;
    }
    if let Some(path) = &options.render {
        if let Err(error) = render(&options, path) {
            eprintln!("{error}");
            std::process::exit(1);
        }
        return;
    }
    let window = WindowOptions {
        title: "caute-ui gallery".into(),
        size: options.size,
        min_size: Some((480, 360)),
        theme: theme(&options),
        exit_after: options.exit_after,
        ..WindowOptions::default()
    };
    let auto = options.auto;
    let which = options.page;
    let result = caute_ui::run(window, move |waker: Waker<Msg>| {
        let shared = shared();
        if auto {
            // A background thread drives the window through the waker,
            // as the chat core's receiver thread will.
            std::thread::spawn(move || {
                let mut step = 0;
                loop {
                    std::thread::sleep(Duration::from_millis(16));
                    if !waker.send(Msg::Auto(step)) {
                        break;
                    }
                    step += 1;
                }
            });
        }
        let tree = root(which, &shared);
        (Demo { shared, last_dir: demo_folder() }, tree)
    });
    match result {
        Ok(stats) => report("window", stats),
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    }
}
