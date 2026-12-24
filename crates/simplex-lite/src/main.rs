//! The window front end of the lightweight SimpleX Chat client.
//!
//! This file is the composition root: the only place that chooses what
//! stands behind the application's ports. Everything else draws view models
//! and turns input into intents, whatever the backend is.
//!
//! * `shell` - owns the presenter; maps view models to widget changes.
//! * `keys` - the key map. `msg` - what widgets report, and widget names.
//! * `view` - one module per part of the screen: functions from view
//!   models to widgets.
//! * `rows`, `text_sync` - the two differences worked out apart from
//!   widgets: list rows, and text fields.
//! * `driver` - the shell without a window (`--render`, `--bench`, tests).

mod args;
mod art;
mod clipboard;
#[cfg(feature = "demo")]
mod demo;
mod driver;
mod instance;
mod keys;
mod msg;
mod pictures;
mod rows;
mod script;
mod shell;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_keys;
#[cfg(test)]
mod tests_spelling;
#[cfg(test)]
mod tests_scripts;
mod text_sync;
mod view;
mod widgets;

/// A build without the `demo` feature has no demo data (the in-memory
/// backend and its seed data do not ship in release builds): this stands
/// in for the demo type so the code that uses one compiles, and can never
/// be made.
#[cfg(not(feature = "demo"))]
mod demo {
    use sx_application::Ports;
    use sx_domain::ChatRef;

    #[derive(Debug, Clone)]
    pub enum Demo {}

    impl Demo {
        pub fn ports(&self) -> Ports {
            match *self {}
        }
        pub fn chat_opened(&self, _chat: ChatRef) {
            match *self {}
        }
        pub fn receive(&self, _chat: ChatRef, _text: &str) {
            match *self {}
        }
        pub fn play(&self) {
            match *self {}
        }
    }
}

/// What a build without demo data says to `--demo`, `--render` and `--bench`.
#[cfg(not(feature = "demo"))]
const NO_DEMO: &str = "this build has no demo data; build with --features demo";

/// The demo backend when asked for (and built in).
fn demo_backend(asked: bool) -> Option<Demo> {
    #[cfg(feature = "demo")]
    return asked.then(Demo::new);
    #[cfg(not(feature = "demo"))]
    {
        let _ = asked;
        None
    }
}

/// The help text; without demo data its demo-only options are left out.
fn usage() -> String {
    let demo_only = ["--demo", "--render", "--bench", "--passphrase-demo"];
    args::USAGE
        .lines()
        .filter(|line| cfg!(feature = "demo") || !demo_only.iter().any(|option| line.trim_start().starts_with(option)))
        .collect::<Vec<_>>()
        .join("\n")
}

use std::path::PathBuf;
use std::process::{Command, ExitCode};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use sx_application::{App, Ports};
use sx_presentation::files::{PREF_ATTACH_DIR, PREF_SAVE_DIR};
use sx_presentation::{close_decision, CloseBehavior, CloseDecision, Intent, Screen, SettingsIntent, SpellingIntent, TextEdit};
use sx_tray::{Tray, TrayConfig, TrayEvent, TrayState};
use sx_ui::draw::{Align, FontSet, Point, Theme};
use sx_wiring::CoreOutput;
use sx_ui::{column, Button, CrossAlign, Icon, IconView, KeyEvent, Label, Paint, Panel, Place, Ui, Waker, WidgetExt, Window, WindowOptions};

use args::Args;
use demo::Demo;
use driver::Headless;
use msg::{Msg, WindowAction};
use script::Script;
use shell::{Options, Shell, PREF_DIVIDER, PREF_THEME};

/// The shell behind a real window.
struct Gui {
    shell: Shell,
    /// A wake-up is on its way to the window: one stands for any number of changes.
    waking: Arc<AtomicBool>,
    /// The scripted steps are still running (their ticker stops with them).
    scripting: Arc<AtomicBool>,
    /// The tray icon: shown whenever a tray host exists (not with `--no-tray`),
    /// whatever closing the window does.
    tray: Option<Tray>,
    /// What the tray menu's check item last showed.
    close_to_tray: bool,
    /// For starting the tray icon (`None` with `--no-tray`).
    waker: Option<Waker<Msg>>,
}

impl Gui {
    fn apply(&mut self, window: &mut Window) {
        if self.shell.script_done() {
            self.scripting.store(false, Ordering::SeqCst);
        }
        let effects = self.shell.take_effects();
        if let Some(title) = effects.title {
            window.set_title(title);
        }
        if effects.attention {
            window.request_attention();
        }
        if let (Some(unread), Some(tray)) = (effects.unread, &self.tray) {
            tray.set_unread(unread);
            tray.set_tooltip(&tooltip(unread));
        }
        if effects.exit {
            window.exit();
        }
        self.follow_close_choice(window);
        if let Some(tray) = &self.tray {
            tray.set_dark(self.shell.dark());
        }
    }

    /// Starts the tray icon once, and keeps its check item ("keep running
    /// in tray when closed") in step with the setting. An answer to the
    /// close question that keeps the program running hides the window.
    fn follow_close_choice(&mut self, window: &mut Window) {
        if self.tray.is_none() {
            if let Some(waker) = self.waker.take() {
                let tray = start_tray(waker, self.shell.presenter().close_to_tray());
                tray.set_window_visible(window.is_visible());
                tray.set_dark(self.shell.dark());
                self.tray = Some(tray);
            }
        }
        let wanted = self.shell.presenter().close_to_tray();
        if wanted != self.close_to_tray {
            self.close_to_tray = wanted;
            if let Some(tray) = &self.tray {
                tray.set_close_to_tray(wanted);
            }
        }
        if self.shell.take_close_answer() == Some(CloseBehavior::Tray) {
            self.hide(window);
        }
    }

    /// Whether a tray shows the icon now: only then may the window be hidden,
    /// or the user could not get it back.
    fn tray_shown(&self) -> bool {
        self.tray.as_ref().is_some_and(Tray::available)
    }

    fn window_action(&mut self, action: WindowAction, window: &mut Window) {
        match action {
            WindowAction::Show => self.show(window),
            WindowAction::Hide => self.hide(window),
            // Through the presenter, which keeps the preference (handled in `update`).
            WindowAction::ToggleCloseToTray => {}
            // The tray went away while the window was hidden: bring it back.
            WindowAction::TrayAvailable(false) if !window.is_visible() => self.show(window),
            WindowAction::TrayAvailable(_) => {}
        }
    }

    fn show(&mut self, window: &mut Window) {
        window.show();
        if let Some(tray) = &self.tray {
            tray.set_window_visible(true);
        }
    }

    fn hide(&mut self, window: &mut Window) {
        if !self.tray_shown() {
            return;
        }
        window.hide();
        // Hidden is not looking: messages that arrive now are notified.
        self.shell.window_focused(false);
        if let Some(tray) = &self.tray {
            tray.set_window_visible(false);
        }
    }
}

fn tooltip(unread: u32) -> String {
    match unread {
        0 => "SimpleX Lite".to_owned(),
        1 => "SimpleX Lite: 1 unread message".to_owned(),
        n => format!("SimpleX Lite: {n} unread messages"),
    }
}

/// The tray icon, telling the window through `waker` what the user did.
fn start_tray(waker: Waker<Msg>, close_to_tray: bool) -> Tray {
    let config = TrayConfig {
        id: "simplex-lite".to_owned(),
        title: "SimpleX Lite".to_owned(),
        // No themed name: a host would show the installed launcher icon
        // (with its plate) instead of the tray design drawn for its panel.
        icon_name: String::new(),
        icon: Arc::new(|side, look: sx_tray::IconLook| art::tray_icon(side, look.unread, look.dark_backdrop)),
    };
    let state = TrayState { unread: 0, tooltip: tooltip(0), window_visible: true, close_to_tray, dark: false };
    Tray::start(config, state, move |event| {
        let message = match event {
            // A click on the icon shows the window, as in the official app.
            TrayEvent::Activate => Msg::Window(WindowAction::Show),
            TrayEvent::ShowWindow => Msg::Window(WindowAction::Show),
            TrayEvent::HideWindow => Msg::Window(WindowAction::Hide),
            TrayEvent::ToggleCloseToTray => Msg::Window(WindowAction::ToggleCloseToTray),
            TrayEvent::Available(shown) => Msg::Window(WindowAction::TrayAvailable(shown)),
            // The same way out as Ctrl+Q: the core is stopped and the data let go.
            TrayEvent::Quit => Msg::Do(Intent::Quit),
        };
        waker.send(message);
    })
}

impl sx_ui::App<Msg> for Gui {
    fn start(&mut self, ui: &mut Ui<Msg>, window: &mut Window) {
        self.shell.start(ui);
        self.apply(window);
    }

    fn update(&mut self, message: Msg, ui: &mut Ui<Msg>, window: &mut Window) {
        if message == Msg::Window(WindowAction::ToggleCloseToTray) {
            let flipped = !self.shell.presenter().close_to_tray();
            self.shell.message(Msg::Do(Intent::Settings(SettingsIntent::SetCloseToTray(flipped))), ui);
            self.apply(window);
            return;
        }
        if let Msg::Window(action) = message {
            self.window_action(action, window);
            return;
        }
        if message == Msg::Wake {
            self.waking.store(false, Ordering::SeqCst);
        }
        self.shell.message(message, ui);
        self.apply(window);
    }

    fn preview_key(&mut self, key: &KeyEvent, ui: &mut Ui<Msg>, window: &mut Window) -> bool {
        let used = self.shell.preview_key(key, ui);
        self.apply(window);
        used
    }

    fn key(&mut self, key: &KeyEvent, ui: &mut Ui<Msg>, window: &mut Window) -> bool {
        let used = self.shell.unused_key(key, ui);
        self.apply(window);
        used
    }

    fn window_focused(&mut self, focused: bool, _ui: &mut Ui<Msg>, _window: &mut Window) {
        self.shell.window_focused(focused);
    }

    fn file_dropped(&mut self, path: PathBuf, _pos: Point, ui: &mut Ui<Msg>, window: &mut Window) {
        self.shell.file_dropped(path, ui);
        self.apply(window);
    }

    fn close_requested(&mut self, ui: &mut Ui<Msg>, window: &mut Window) -> bool {
        match close_decision(self.tray_shown(), self.shell.presenter().close_behavior()) {
            CloseDecision::Hide => {
                self.hide(window);
                false
            }
            CloseDecision::Quit => true,
            // The question is asked on the main screen; before the chats are
            // open (unlocking) there is nothing to keep running yet.
            CloseDecision::Ask if self.shell.presenter().screen() == Screen::Main => {
                window.show();
                self.shell.ask_on_close(ui);
                self.apply(window);
                false
            }
            CloseDecision::Ask => true,
        }
    }
}

/// A window that only says why the program cannot start.
struct Refusal;

impl sx_ui::App<Msg> for Refusal {
    fn update(&mut self, _message: Msg, _ui: &mut Ui<Msg>, window: &mut Window) {
        window.exit();
    }

    fn key(&mut self, _key: &KeyEvent, _ui: &mut Ui<Msg>, window: &mut Window) -> bool {
        window.exit();
        true
    }
}

fn refusal(problem: &str, theme: Theme, output: &CoreOutput) {
    let words = column::<Msg>()
        .gap(14.0)
        .align(CrossAlign::Center)
        .child(IconView::new(Icon::Warning).size(34.0).color(Paint::Danger))
        .child(Label::new("SimpleX Lite cannot start").size(18.0).bold().align(Align::Center))
        .child(Label::new(problem).wrap().max_lines(12))
        .child(Button::new("Close").primary().on_click(|| Msg::Do(Intent::Quit)));
    let tree = Panel::new(Panel::new(words).max_width(520.0)).align(Place::Center, Place::Center).padding(24.0).boxed();
    let options = WindowOptions { title: "SimpleX Lite".into(), size: (600, 320), theme, app_id: Some("simplex-lite".to_owned()), ..WindowOptions::default() };
    if let Err(error) = sx_ui::run(options, |_| (Refusal, tree)) {
        output.say(&format!("simplex-lite: {error}"));
    }
}

/// Local time minus UTC in minutes, asked from the system's `date`, which
/// knows the time zone rules. UTC when it cannot be found out.
fn local_offset_minutes() -> i32 {
    let output = Command::new("date").arg("+%z").output().ok();
    let text = output.map(|out| String::from_utf8_lossy(&out.stdout).trim().to_owned()).unwrap_or_default();
    parse_offset(&text).unwrap_or(0)
}

/// `+0130` -> 90, `-0500` -> -300.
fn parse_offset(text: &str) -> Option<i32> {
    let sign = match text.get(..1)? {
        "+" => 1,
        "-" => -1,
        _ => return None,
    };
    let hours: i32 = text.get(1..3)?.parse().ok()?;
    let minutes: i32 = text.get(3..5)?.parse().ok()?;
    Some(sign * (hours * 60 + minutes))
}

/// A scratch folder with a few files, so that the demo's file chooser
/// shows no real folder.
fn demo_folder(ports: &Ports) {
    let dir = std::env::temp_dir().join("simplex-lite-demo");
    for sub in ["Documents", "Pictures"] {
        let _ = std::fs::create_dir_all(dir.join(sub));
    }
    let _ = std::fs::write(dir.join("notes.txt"), "notes\n");
    let _ = std::fs::write(dir.join("report-2026.pdf"), vec![0u8; 348_211]);
    let _ = std::fs::write(dir.join("holiday.jpg"), vec![0u8; 2_400_000]);
    let dir = dir.to_string_lossy();
    let _ = ports.preferences.set(PREF_ATTACH_DIR, &dir);
    let _ = ports.preferences.set(PREF_SAVE_DIR, &dir);
}

fn theme(dark: bool) -> Theme {
    if dark {
        Theme::dark()
    } else {
        Theme::light()
    }
}

fn milliseconds(time: Duration) -> f64 {
    time.as_secs_f64() * 1e3
}

fn rss_mb() -> u64 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let line = status.lines().find(|line| line.starts_with("VmRSS:"));
    line.and_then(|line| line.split_whitespace().nth(1)?.parse::<u64>().ok()).map_or(0, |kb| kb / 1024)
}

/// A line on the terminal the program was started from.
fn print(output: &CoreOutput, text: &str) {
    use std::io::Write;
    let _ = writeln!(output.terminal_out(), "{text}");
}

/// Runs `f` a number of times and prints how long it took.
fn time(output: &CoreOutput, headless: &mut Headless, name: &str, runs: u32, f: &mut dyn FnMut(&mut Headless, u32) -> Duration) {
    let (mut total, mut worst) = (Duration::ZERO, Duration::ZERO);
    for run in 0..runs {
        let took = f(headless, run);
        total += took;
        worst = worst.max(took);
    }
    print(output, &format!("{name}: average {:.3} ms, worst {:.3} ms over {runs} runs", milliseconds(total) / f64::from(runs), milliseconds(worst)));
}

/// Paint timings without a window: the same code as on screen except for
/// the copy to the display.
fn bench(output: &CoreOutput, headless: &mut Headless, demo: &Demo, started: Instant) {
    headless.harness.render();
    print(output, &format!("first frame (fonts loaded, glyphs drawn): {:.1} ms after start", milliseconds(started.elapsed())));
    headless.run_script(Duration::from_secs(10));
    headless.harness.render();
    let timed = |f: &mut dyn FnMut()| {
        let started = Instant::now();
        f();
        started.elapsed()
    };
    time(output, headless, "full repaint", 100, &mut |h, _| timed(&mut || {
        h.harness.render();
    }));
    time(output, headless, "full layout + repaint", 100, &mut |h, _| {
        timed(&mut || {
            h.harness.ui.request_layout();
            h.harness.render();
        })
    });
    // Off until its own turn, so that nothing is loaded before.
    headless.shell.message(Msg::Do(Intent::Spelling(SpellingIntent::SetOn(false))), &mut headless.harness.ui);
    time(output, headless, "typing a character (key map, field, presenter, paint of the damage)", 200, &mut |h, _| {
        timed(&mut || {
            h.type_text("a");
            h.harness.paint_damage();
        })
    });
    // Words this time, about one in four of them misspelled.
    let words = "hello my frend привет как дила this is teh message ";
    for (on, name, marked) in [
        (false, "typing words, spelling off", ""),
        (true, "typing words, spelling on", "a word finished, until its mark is painted (the check included)"),
    ] {
        headless.shell.message(Msg::Do(Intent::Spelling(SpellingIntent::SetOn(on))), &mut headless.harness.ui);
        headless.shell.message(Msg::Do(Intent::Edit(TextEdit::Clear)), &mut headless.harness.ui);
        headless.type_text("hello ");
        // The dictionaries are loaded here, on their own threads.
        headless.idle();
        headless.harness.paint_damage();
        print(output, &format!("RSS {} MB, spelling {}", rss_mb(), if on { "on" } else { "off" }));
        let mut letters = words.chars().cycle();
        time(output, headless, name, 200, &mut |h, _| {
            let letter = letters.next().unwrap_or(' ').to_string();
            timed(&mut || {
                h.type_text(&letter);
                h.harness.paint_damage();
            })
        });
        headless.idle();
        if on {
            time(output, headless, marked, 50, &mut |h, run| {
                // A word not seen before, so nothing comes from memory.
                h.type_text(&format!("wrol{}{}", char::from(b'a' + (run % 26) as u8), char::from(b'q' + (run / 26) as u8)));
                h.idle();
                h.harness.paint_damage();
                timed(&mut || {
                    h.type_text(" ");
                    h.idle();
                    h.harness.paint_damage();
                })
            });
        }
    }
    time(output, headless, "a wheel notch in the conversation (rows built, paint)", 200, &mut |h, run| {
        let size = h.harness.ui.size();
        timed(&mut || {
            h.wheel(size.w * 2 / 3, size.h / 2, if run % 60 < 30 { -120.0 } else { 120.0 });
            h.harness.paint_damage();
        })
    });
    headless.shell.message(Msg::JumpToEnd, &mut headless.harness.ui);
    headless.idle();
    headless.harness.paint_damage();
    let open = headless.shell.presenter().state().open.as_ref().map(|open| open.chat);
    if let Some(chat) = open {
        time(output, headless, "an incoming message (state, view models, one row appended, layout, paint)", 50, &mut |h, run| {
            demo.receive(chat, &format!("Incoming message number {run}, long enough to need a second line in its bubble when the window is narrow."));
            // The event travels through the application's own thread first.
            std::thread::sleep(Duration::from_millis(40));
            timed(&mut || {
                h.shell.message(Msg::Wake, &mut h.harness.ui);
                h.harness.paint_damage();
            })
        });
    }
    print(output, &format!("RSS {} MB", rss_mb()));
}

fn run(args: Args, started: Instant, output: &CoreOutput) -> ExitCode {
    let headless = args.render.is_some() || args.bench;
    // A window the user started (not a scripted or headless run) is the one
    // window of its data: a second start shows the first one instead.
    let mut listener = None;
    let mut socket = None;
    if !headless && args.steps.is_empty() && args.exit_after.is_none() {
        let env = |name: &str| std::env::var(name).ok();
        let key = if args.demo { "demo".to_owned() } else { instance::data_key(args.data_dir.as_deref(), env) };
        // No private folder for the socket: every start is a first start.
        let users = instance::Users { own_uid: sx_wiring::own_uid(), peer_uid: sx_wiring::peer_uid };
        let claimed = instance::runtime_dir(env, users.own_uid).map(|dir| instance::claim(&instance::socket_path(&dir, &key), users));
        match claimed.unwrap_or_else(|| Err(std::io::Error::other("no private folder for it"))) {
            Ok(instance::Claim::Shown) => {
                print(output, "simplex-lite: already running on this data; its window was shown");
                return ExitCode::SUCCESS;
            }
            Ok(instance::Claim::First(found)) => {
                socket = Some(found.socket_file());
                listener = Some(found);
            }
            // Without the socket the data lock still keeps a second copy out.
            Err(error) => output.say(&format!("simplex-lite: cannot listen for other starts: {error}")),
        }
    }
    let demo = demo_backend(args.demo);
    // A click on a notification, or the official app asking for the
    // running copy, shows the window. The window's waker exists only once
    // the window does; until then such a request is dropped.
    let window_waker: Arc<std::sync::Mutex<Option<Waker<Msg>>>> = Arc::default();
    let show_window: sx_wiring::Hook = Arc::new({
        let slot = Arc::clone(&window_waker);
        move || {
            if let Some(waker) = slot.lock().unwrap_or_else(|p| p.into_inner()).as_ref() {
                waker.send(Msg::Window(WindowAction::Show));
            }
        }
    });
    let ports = match &demo {
        // Spelling with the real dictionaries, which are the system's and no
        // data of the user's; added words stay in memory.
        Some(demo) => Ok(sx_wiring::with_system_spelling(demo.ports())),
        None => {
            // The clipboard the window uses, for the application's copies too.
            let clipboard = clipboard::SessionClipboard::start(sx_ui::system_clipboard);
            let options = sx_wiring::Options { data_dir: args.data_dir.clone(), core_lib: args.core_lib.clone() };
            let hooks = sx_wiring::Hooks { notification_clicked: Some(Arc::clone(&show_window)), show_requested: Some(show_window) };
            sx_wiring::build_with(&options, Some(Arc::new(clipboard)), hooks)
        }
    };
    let ports = match ports {
        Ok(ports) => ports,
        Err(problem) => {
            output.say(&format!("simplex-lite: {problem}"));
            refusal(&problem, theme(args.dark.unwrap_or(false)), output);
            return ExitCode::from(2);
        }
    };
    if demo.is_some() {
        demo_folder(&ports);
    }
    let dark = args.dark.unwrap_or_else(|| ports.preferences.get(PREF_THEME).is_some_and(|value| value == "dark"));
    let divider = ports.preferences.get(PREF_DIVIDER).and_then(|value| value.parse().ok()).unwrap_or(320.0);
    let chat_opened = demo.clone().map(|demo| Box::new(move |chat| demo.chat_opened(chat)) as Box<dyn Fn(_)>);
    // Only the real backend keeps files; the demo's pictures are thumbnails.
    let files = Arc::clone(&ports.local_files);
    let readable = demo.is_none().then(|| Arc::new(move |file: &sx_domain::FileTransfer| files.readable(file).ok()) as pictures::Readable);
    let mut steps = args.steps.clone();
    if args.bench && !steps.iter().any(|step| matches!(step, script::Step::OpenChat(_))) {
        // Typing, the wheel and incoming messages need an open chat; the
        // demo's longest one stands in when none was named.
        steps.push(script::Step::OpenChat("Bob".to_owned()));
    }
    let options = Options { dark, divider, style: args.style, keys: args.keys, offset_minutes: local_offset_minutes(), script: Script::new(steps).with_say(Arc::new({
        let output = output.clone();
        move |text: &str| output.say(text)
    })), chat_opened, readable, tray: !args.no_tray };
    let app = App::new(ports);

    if headless {
        let scale = args.scale.unwrap_or(1.0);
        let (width, height) = args.size.unwrap_or((1280, 800));
        let size = ((width as f32 * scale) as i32, (height as f32 * scale) as i32);
        let mut headless = Headless::new(Arc::clone(&app), options, size, theme(dark).with_scale(scale), Rc::new(FontSet::system()));
        let mut code = ExitCode::SUCCESS;
        if let (true, Some(demo)) = (args.bench, &demo) {
            bench(output, &mut headless, demo, started);
        } else if let Some(path) = &args.render {
            headless.run_script(Duration::from_secs(10));
            if let Err(error) = headless.save_png(path) {
                output.say(&format!("simplex-lite: {}: {error}", path.display()));
                code = ExitCode::FAILURE;
            }
        }
        drop(headless);
        app.shutdown();
        return code;
    }

    if let Some(demo) = &demo {
        demo.play();
    }
    let window = WindowOptions {
        title: "SimpleX Lite".into(),
        size: args.size.unwrap_or((1100, 720)),
        min_size: Some((360, 420)),
        icon: Some(art::window_icon()),
        theme: theme(dark),
        exit_after: args.exit_after,
        app_id: Some("simplex-lite".to_owned()),
    };
    let for_window = Arc::clone(&app);
    let scripted = !args.steps.is_empty();
    let with_tray = !args.no_tray;
    let before_run = started.elapsed();
    let say = output.clone();
    let result = sx_ui::run(window, move |waker: Waker<Msg>| {
        *window_waker.lock().unwrap_or_else(|p| p.into_inner()) = Some(waker.clone());
        let waking = Arc::new(AtomicBool::new(false));
        let scripting = Arc::new(AtomicBool::new(scripted));
        let pending = Arc::clone(&waking);
        if scripted {
            // Scripted steps wait for time to pass or for the network; this
            // keeps the loop looking at them. Never started otherwise: an
            // idle window stays asleep.
            let ticker = waker.clone();
            let running = Arc::clone(&scripting);
            let spawned = std::thread::Builder::new().name("script-tick".to_owned()).spawn(move || {
                while running.load(Ordering::SeqCst) && ticker.send(Msg::Wake) {
                    std::thread::sleep(Duration::from_millis(200));
                }
            });
            drop(spawned);
        }
        if let Some(listener) = listener {
            let shower = waker.clone();
            if let Err(error) = listener.serve(move || shower.send(Msg::Window(WindowAction::Show))) {
                say.say(&format!("simplex-lite: cannot listen for other starts: {error}"));
            }
        }
        let tray_waker = with_tray.then(|| waker.clone());
        let shell = Shell::new(for_window, options, move || {
            if !pending.swap(true, Ordering::SeqCst) {
                waker.send(Msg::Wake);
            }
        });
        (Gui { shell, waking, scripting, tray: None, close_to_tray: false, waker: tray_waker }, view::root())
    });
    // The window is gone; closing the database may take a moment. Later
    // starts no longer find this copy.
    drop(socket);
    app.shutdown();
    match result {
        Ok(stats) => {
            if args.stats {
                let average = |total: Duration, frames: u32| if frames == 0 { 0.0 } else { milliseconds(total) / f64::from(frames) };
                print(output, &format!(
                    "first frame {:.0} ms after start; {} full frames, average {:.2} ms, worst {:.2} ms; {} partial frames, average {:.2} ms, worst {:.2} ms",
                    milliseconds(before_run + stats.first_frame.unwrap_or_default()),
                    stats.full_frames,
                    average(stats.full_total, stats.full_frames),
                    milliseconds(stats.full_max),
                    stats.partial_frames,
                    average(stats.partial_total, stats.partial_frames),
                    milliseconds(stats.partial_max),
                ));
            }
            ExitCode::SUCCESS
        }
        Err(error) => {
            output.say(&format!("simplex-lite: {error}"));
            ExitCode::FAILURE
        }
    }
}

fn main() -> ExitCode {
    let started = Instant::now();
    let args = match args::parse(std::env::args().skip(1)) {
        Ok(args) => args,
        Err(problem) => {
            eprintln!("simplex-lite: {problem}\n\n{}", usage());
            return ExitCode::from(2);
        }
    };
    if args.help {
        println!("{}", usage());
        return ExitCode::SUCCESS;
    }
    if args.version {
        println!("simplex-lite {}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }
    #[cfg(not(feature = "demo"))]
    if args.demo || args.render.is_some() || args.bench {
        eprintln!("simplex-lite: {NO_DEMO}");
        return ExitCode::from(2);
    }
    // The chat core prints on its own now and then; from here on that goes
    // to a log file, and this program writes to the terminal through
    // `output` only (`println!` and `eprintln!` would end up in the log).
    // The demo loads no core.
    let output = if args.demo { CoreOutput::direct() } else { sx_wiring::capture_core_output() };
    run(args, started, &output)
}
