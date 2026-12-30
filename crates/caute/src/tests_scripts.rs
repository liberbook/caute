//! Headless tests of the user's scripts in the window: real key and
//! pointer events through the shell, over scripts that are functions. What
//! a script gets, where its result goes and what the user sees meanwhile,
//! in both styles and both key modes.

use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use caute_application::ports::{ScriptEnd, ScriptProblem};
use caute_application::testing::{ids, FakeBackend};
use caute_application::App;
use caute_domain::ChatRef;
use caute_presentation::modal::Modal;
use caute_presentation::{Context, Intent, KeyMode, Screen, UiStyle};
use caute_ui::draw::{FixedFonts, Rect, Theme};
use caute_ui::{Key, Mods};

use crate::driver::Headless;
use crate::msg::{self, Msg};
use crate::shell::Options;

type Field = caute_ui::TextInput<Msg>;

const CTRL: Mods = Mods { ctrl: true, ..Mods::NONE };
const SHIFT: Mods = Mods { shift: true, ..Mods::NONE };
const STYLES: [UiStyle; 2] = [UiStyle::Normal, UiStyle::Minimal];

struct Rig {
    backend: FakeBackend,
    app: Arc<App>,
    h: Headless,
}

impl Drop for Rig {
    fn drop(&mut self) {
        self.app.shutdown();
    }
}

fn scripts() -> FakeBackend {
    FakeBackend::seeded()
        .with_dictionary("en_US", "hello world the fine day")
        .with_text_script("bang", |text| format!("{text}!"))
        .with_script("fail.sh", |_| ScriptEnd::Exited { code: Some(2), output: Vec::new(), errors: b"no word list\nmore".to_vec() })
        .with_text_script("fix", |text| text.replace("wrold", "world"))
        .with_text_script("upper.sh", str::to_uppercase)
        .with_unusable_script("new.sh", ScriptProblem::NotExecutable)
}

fn rig_with(backend: FakeBackend, style: UiStyle, keys: KeyMode) -> Rig {
    let app = App::new(backend.ports());
    let options = Options { divider: 320.0, style: Some(style), keys: Some(keys), ..Options::default() };
    let h = Headless::new(Arc::clone(&app), options, (1000, 700), Theme::light(), Rc::new(FixedFonts));
    let mut rig = Rig { backend, app, h };
    rig.until(|h| h.shell.presenter().screen() == Screen::Main);
    rig.open(ids::BOB);
    if rig.context() != Context::Composer {
        rig.key(Key::Char('i'));
    }
    assert_eq!(rig.context(), Context::Composer);
    rig
}

/// The same test in every style and key mode.
fn everywhere(test: impl Fn(&mut Rig)) {
    for style in STYLES {
        for keys in [KeyMode::Standard, KeyMode::Vim] {
            test(&mut rig_with(scripts(), style, keys));
        }
    }
}

impl Rig {
    fn until(&mut self, what: impl Fn(&Headless) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            self.h.idle();
            if what(&self.h) {
                return;
            }
            assert!(Instant::now() < deadline, "timed out; {:?}, {:?}", self.context(), self.notice());
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn open(&mut self, chat: ChatRef) {
        self.h.shell.message(Msg::Do(Intent::OpenChat(chat)), &mut self.h.harness.ui);
        self.until(|h| h.shell.presenter().conversation().is_some_and(|view| view.chat == chat && !view.loading));
    }

    fn context(&self) -> Context {
        self.h.shell.presenter().context()
    }

    fn write(&mut self, text: &str) {
        self.h.type_text(text);
        self.h.idle();
    }

    fn key(&mut self, key: Key) {
        self.key_with(key, Mods::NONE);
    }

    fn key_with(&mut self, key: Key, mods: Mods) {
        self.h.key(key, mods);
        self.h.idle();
    }

    fn field<R>(&mut self, look: impl FnOnce(&Field) -> R) -> R {
        self.h.harness.ui.layout_now();
        self.h.harness.ui.read::<Field, _>(msg::COMPOSER, look).expect("the composer")
    }

    /// The text, caret and selected part of the field; the presenter must
    /// agree with the first two.
    fn state(&mut self) -> (String, usize, String) {
        let state = self.field(|field| (field.text().to_owned(), field.buffer().cursor(), field.buffer().selected_text().to_owned()));
        let view = self.h.shell.presenter().composer().unwrap();
        assert_eq!((view.text.as_str(), view.cursor), (state.0.as_str(), state.1));
        state
    }

    fn text(&mut self) -> String {
        self.state().0
    }

    fn marked(&mut self) -> Vec<String> {
        self.field(|field| field.marks().iter().map(|mark| field.text()[mark.clone()].to_owned()).collect())
    }

    fn labels(&self) -> Vec<String> {
        match self.h.shell.presenter().modals().last() {
            Some(Modal::Menu(menu)) => menu.items.iter().map(|item| item.label.clone()).collect(),
            _ => Vec::new(),
        }
    }

    fn notice(&self) -> String {
        self.h.shell.notice_shown().unwrap_or_default().to_owned()
    }

    fn runs(&self) -> bool {
        self.h.shell.presenter().status().running.is_some()
    }

    /// Opens the list with F9 and picks a script by its digit.
    fn start(&mut self, label: &str) {
        self.key(Key::F(9));
        let at = self.labels().iter().position(|item| item == label).unwrap_or_else(|| panic!("no {label} in {:?}", self.labels()));
        self.key(Key::Char(char::from(b'1' + at as u8)));
        assert!(self.labels().is_empty());
    }

    fn run(&mut self, label: &str) {
        self.start(label);
        self.until(|h| h.shell.presenter().status().running.is_none());
    }

    fn select_left(&mut self, chars: usize) {
        for _ in 0..chars {
            self.key_with(Key::Left, SHIFT);
        }
    }

    fn place_of(&mut self, part: &str) -> Rect {
        let place = self.h.harness.ui.locate::<Field, _>(msg::COMPOSER, |field, cx| {
            let at = field.text().find(part).expect("it is there");
            field.range_rect(cx, at..at + part.len())
        });
        place.flatten().expect("it is on screen")
    }
}

#[test]
fn f9_lists_the_scripts_beside_the_caret() {
    everywhere(|rig| {
        rig.write("hello");
        rig.key(Key::F(9));
        assert_eq!(rig.labels(), ["bang", "fail", "fix", "upper", "new.sh is not executable", "Scripts folder…"]);
        let (caret, menu) = (rig.place_of("o"), rig.h.harness.ui.top_layer_rect().expect("a menu"));
        assert!(menu.bottom() == caret.y || menu.y == caret.bottom(), "{menu:?} {caret:?}");
        assert!(rig.backend.script_runs().is_empty(), "looking runs nothing");
        rig.key(Key::Escape);
        assert_eq!(rig.context(), Context::Composer);
    });
}

#[test]
fn the_whole_text_is_replaced_in_one_step() {
    everywhere(|rig| {
        rig.write("hello day");
        rig.key(Key::Home);
        rig.run("upper");
        assert_eq!(rig.state(), ("HELLO DAY".into(), 9, String::new()), "the caret after it, nothing selected");
        assert_eq!(rig.backend.script_runs(), [("upper.sh".to_owned(), "hello day".to_owned())]);
        rig.write("s");
        assert_eq!(rig.text(), "HELLO DAYs", "typing goes on");
        rig.key(Key::Backspace);
        rig.run("bang");
        assert_eq!(rig.text(), "HELLO DAY!", "one after the other");
        for before in ["HELLO DAY", "HELLO DAYs", "HELLO DAY", "hello day"] {
            rig.key_with(Key::Char('z'), CTRL);
            assert_eq!(rig.text(), before);
        }
    });
}

#[test]
fn only_the_selected_part_is_given_and_replaced() {
    everywhere(|rig| {
        rig.write("one two ж");
        rig.key(Key::Left);
        rig.key(Key::Left);
        rig.select_left(3);
        rig.run("upper");
        assert_eq!(rig.backend.script_runs()[0].1, "two");
        assert_eq!(rig.state(), ("one TWO ж".into(), 7, String::new()));
        rig.key_with(Key::Char('z'), CTRL);
        assert_eq!(rig.state(), ("one two ж".into(), 4, "two".into()), "the selection comes back as well");
        // Selected from the other end, picked with Enter and Down.
        rig.key(Key::F(9));
        for _ in 0..3 {
            rig.key(Key::Down);
        }
        rig.key(Key::Enter);
        rig.until(|h| h.shell.presenter().status().running.is_none());
        assert_eq!(rig.text(), "one TWO ж");
    });
}

#[test]
fn the_mouse_reaches_the_list_and_keeps_the_selection() {
    everywhere(|rig| {
        rig.write("hello day");
        rig.select_left(3);
        let at = rig.place_of("hello").center();
        rig.h.right_click(at.x, at.y);
        rig.h.idle();
        assert_eq!(rig.labels()[0], "Run a script…");
        let click = |rig: &mut Rig, index: i32| {
            rig.h.harness.render();
            let menu = rig.h.harness.ui.top_layer_rect().unwrap();
            // Rows of 30 inside a pad of 5; the list has a title (30) and a line (9).
            let title = if rig.labels()[0] == "Run a script…" { 0 } else { 39 };
            rig.h.click(menu.x + 20, menu.y + 5 + title + 30 * index + 15);
            rig.h.idle();
        };
        click(rig, 0);
        assert_eq!(rig.labels()[3], "upper");
        click(rig, 3);
        rig.until(|h| h.shell.presenter().status().running.is_none());
        assert_eq!(rig.text(), "hello DAY");
        assert_eq!(rig.context(), Context::Composer);
        rig.write("S");
        assert_eq!(rig.text(), "hello DAYS");
    });
}

#[test]
fn the_window_goes_on_while_a_script_runs_and_esc_stops_it() {
    everywhere(|rig| {
        rig.write("hello");
        rig.backend.hold_scripts();
        rig.start("fix");
        assert_eq!(rig.notice(), "running “fix”… Esc cancels");
        rig.write(" day");
        assert_eq!(rig.text(), "hello day");
        assert_eq!(rig.notice(), "running “fix”… Esc cancels", "typing does not hide it");
        rig.key(Key::F(9));
        assert!(rig.labels().is_empty(), "one at a time");
        rig.key(Key::Escape);
        assert!(!rig.runs());
        assert_eq!(rig.notice(), "“fix” was cancelled.");
        assert_eq!((rig.context(), rig.backend.cancelled_scripts()), (Context::Composer, 1), "Esc did nothing else");
        rig.h.idle();
        assert_eq!(rig.text(), "hello day");
        // The next one can start at once.
        rig.backend.release_scripts();
        rig.run("upper");
        assert_eq!(rig.text(), "HELLO DAY");
        assert_ne!(rig.notice(), "running “upper”… Esc cancels", "gone as soon as it is done");
    });
}

#[test]
fn a_failure_keeps_the_text_and_says_why() {
    everywhere(|rig| {
        rig.write("hello day");
        rig.select_left(3);
        rig.run("fail");
        assert_eq!(rig.notice(), "“fail” failed: no word list");
        assert_eq!(rig.state(), ("hello day".into(), 6, "day".into()));
    });
}

#[test]
fn text_written_after_the_part_meanwhile_is_kept() {
    everywhere(|rig| {
        rig.write("hello");
        rig.backend.hold_scripts();
        rig.start("upper");
        rig.write(" day");
        rig.backend.release_scripts();
        rig.until(|h| h.shell.presenter().status().running.is_none());
        assert_eq!(rig.text(), "HELLO day");
    });
}

#[test]
fn a_changed_part_is_left_alone_and_the_result_is_offered() {
    everywhere(|rig| {
        rig.write("hello");
        rig.backend.hold_scripts();
        rig.start("upper");
        rig.key(Key::Backspace);
        rig.write("p");
        rig.backend.release_scripts();
        rig.until(|h| h.shell.presenter().status().running.is_none());
        assert_eq!(rig.text(), "hellp");
        assert_eq!(rig.notice(), "Your text changed while “upper” ran, so it was left alone. F9 offers the result.");
        rig.write(" ");
        rig.start("Insert the result of “upper” at the cursor");
        assert_eq!(rig.state(), ("hellp HELLO".into(), 11, String::new()));
        rig.key(Key::F(9));
        assert_eq!(rig.labels()[0], "bang", "offered until it is taken");
        rig.key(Key::Escape);
        rig.key_with(Key::Char('z'), CTRL);
        assert_eq!(rig.text(), "hellp ");
    });
}

#[test]
fn a_result_never_lands_in_another_chat() {
    everywhere(|rig| {
        rig.write("hello");
        rig.backend.hold_scripts();
        rig.start("upper");
        rig.open(ids::CAROL);
        if rig.context() != Context::Composer {
            rig.key(Key::Char('i'));
        }
        rig.backend.release_scripts();
        rig.until(|h| h.shell.presenter().status().running.is_none());
        assert_eq!(rig.text(), "");
        assert_eq!(rig.notice(), "“upper” is done. F9 offers its result in the chat it was started in.");
        rig.key(Key::F(9));
        assert_eq!(rig.labels()[0], "bang", "not offered here");
        rig.key(Key::Escape);
        rig.open(ids::BOB);
        assert_eq!(rig.text(), "hello", "the draft as it was");
        rig.start("Put in the result of “upper”");
        assert_eq!(rig.text(), "HELLO");
    });
}

#[test]
fn spelling_marks_follow_the_result() {
    everywhere(|rig| {
        rig.write("hello wrold ");
        assert_eq!(rig.marked(), ["wrold"]);
        rig.run("fix");
        assert_eq!((rig.text().as_str(), rig.marked().len()), ("hello world ", 0));
        rig.key_with(Key::Char('z'), CTRL);
        assert_eq!(rig.marked(), ["wrold"]);
        // A right click on a mark is still about the word.
        let at = rig.place_of("wrold").center();
        rig.h.right_click(at.x, at.y);
        rig.h.idle();
        assert_eq!(rig.labels()[0], "world");
    });
}

#[test]
fn vim_runs_a_script_from_normal_and_stays_there() {
    for style in STYLES {
        let mut rig = rig_with(scripts(), style, KeyMode::Vim);
        rig.write("hello day");
        rig.key(Key::Escape);
        assert_eq!(rig.context(), Context::Conversation);
        rig.h.type_text("!");
        rig.h.idle();
        assert_eq!(rig.labels()[3], "upper");
        rig.key(Key::Char('4'));
        rig.until(|h| h.shell.presenter().status().running.is_none());
        assert_eq!((rig.text().as_str(), rig.context()), ("HELLO DAY", Context::Conversation));
        // Esc stops the next one, and moves nothing.
        rig.backend.hold_scripts();
        rig.h.type_text("!");
        rig.h.idle();
        rig.key(Key::Char('1'));
        assert!(rig.runs());
        rig.key(Key::Escape);
        assert_eq!((rig.runs(), rig.context()), (false, Context::Conversation));
        rig.key(Key::Char('i'));
        rig.write("!");
        assert_eq!(rig.text(), "HELLO DAY!", "in INSERT it is a character");
    }
}

#[test]
fn a_command_in_the_output_is_only_text() {
    let backend = scripts().with_text_script("zquit", |_| "/quit".to_owned()).with_text_script("zat", |_| "@bo".to_owned());
    let mut rig = rig_with(backend, UiStyle::Normal, KeyMode::Standard);
    let sent = rig.backend.messages(ids::BOB).len();
    rig.write("hello");
    rig.run("zquit");
    assert_eq!(rig.text(), "/quit");
    assert!(!rig.h.shell.presenter().should_quit());
    assert_eq!(rig.backend.messages(ids::BOB).len(), sent, "nothing is sent");
    rig.open(ids::RUST);
    rig.write("x");
    rig.run("zat");
    assert_eq!(rig.text(), "@bo");
    assert!(rig.h.shell.presenter().composer().unwrap().mention.is_none(), "Enter must not pick a name nobody typed");
}

#[test]
fn an_empty_folder_explains_itself() {
    for style in STYLES {
        let mut rig = rig_with(FakeBackend::seeded(), style, KeyMode::Standard);
        rig.key(Key::F(9));
        assert_eq!(rig.context(), Context::Sheet);
        rig.h.harness.render();
        assert_eq!(rig.backend.shown_script_folder(), 0, "nothing is made before it is asked for");
        rig.key(Key::Enter);
        assert_eq!(rig.backend.shown_script_folder(), 1);
        // A script was put there: "Look again" lists it.
        rig.backend = rig.backend.clone().with_text_script("upper", str::to_uppercase);
        rig.key(Key::Down);
        rig.key(Key::Enter);
        assert_eq!(rig.labels(), ["upper", "Scripts folder…"]);
    }
}

#[test]
fn where_nothing_can_be_written_no_script_runs() {
    let mut rig = rig_with(scripts(), UiStyle::Normal, KeyMode::Standard);
    rig.open(ids::NEWS);
    rig.key(Key::F(9));
    assert!(rig.labels().is_empty());
    assert_eq!(rig.notice(), "Scripts work on a message being written. Open a chat you can write in.");
}

/// The pictures of this feature, with the system's fonts:
/// `CAUTE_SHOTS=<folder> cargo test ... -- --ignored script_screenshots`.
#[test]
#[ignore = "writes screenshots"]
fn script_screenshots() {
    let folder = std::path::PathBuf::from(std::env::var("CAUTE_SHOTS").expect("CAUTE_SHOTS names the folder"));
    let looks = [(UiStyle::Normal, "normal"), (UiStyle::Minimal, "minimal")];
    for (style, name) in looks {
        for (dark, colours) in [(false, "light"), (true, "dark")] {
            let shot = |what: &str, backend: FakeBackend, steps: &dyn Fn(&mut Rig)| {
                let app = App::new(backend.ports());
                let options = Options { divider: 320.0, dark, style: Some(style), ..Options::default() };
                let theme = if dark { Theme::dark() } else { Theme::light() };
                let h = Headless::new(Arc::clone(&app), options, (1100, 700), theme, Rc::new(caute_ui::draw::FontSet::system()));
                let mut rig = Rig { backend, app, h };
                rig.until(|h| h.shell.presenter().screen() == Screen::Main);
                rig.open(ids::BOB);
                steps(&mut rig);
                rig.h.harness.render();
                rig.h.save_png(&folder.join(format!("{what}-{name}-{colours}.png"))).expect("saved");
            };
            shot("list", scripts(), &|rig| {
                rig.write("hello wrold, see you tomorrow ");
                rig.key(Key::F(9));
            });
            shot("menu", scripts(), &|rig| {
                rig.write("hello wrold, see you tomorrow ");
                let at = rig.place_of("tomorrow").center();
                rig.h.right_click(at.x, at.y);
                rig.h.idle();
            });
            shot("running", scripts(), &|rig| {
                rig.write("hello wrold, see you tomorrow ");
                rig.backend.hold_scripts();
                rig.start("fix");
            });
            shot("failure", scripts(), &|rig| {
                rig.write("hello wrold, see you tomorrow ");
                rig.run("fail");
            });
            shot("empty", FakeBackend::seeded(), &|rig| rig.key(Key::F(9)));
            shot("problems", scripts().with_unusable_script("shared", ScriptProblem::WritableByOthers), &|rig| {
                rig.key(Key::F(9));
                rig.key(Key::End);
                rig.key(Key::Enter);
            });
        }
    }
}
