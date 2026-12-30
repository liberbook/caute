//! The window: owns the winit event loop and the softbuffer surface,
//! translates window-system events into [`Event`]s for a [`Ui`], and
//! presents the pixels. This is the only file that knows about winit and
//! softbuffer.
//!
//! The loop sleeps until there is input, a timer is due, or another
//! thread wakes it through a [`Waker`]; an idle window draws nothing.

use std::num::NonZeroU32;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use softbuffer::{Context, Surface};
use caute_draw::{Canvas, FontSet, Point, Rect, Size, Theme};
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalPosition, PhysicalSize};
use winit::event::{ElementState, MouseButton, MouseScrollDelta, StartCause, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::keyboard::{Key as WinitKey, KeyCode, ModifiersState, NamedKey, PhysicalKey};
use winit::window::{CursorIcon, Icon as WindowIcon, UserAttentionType, Window as WinitWindow, WindowId};

use crate::clipboard::system_clipboard;
use crate::core::{Cursor, Event, Ime, Key, KeyEvent, Mods, PointerButton, Widget};
use crate::ui::{ClickCounter, Ui};

/// One notch of an ordinary mouse wheel scrolls this far (logical pixels).
const WHEEL_NOTCH: f32 = 60.0;

#[derive(Debug, Clone)]
pub struct WindowOptions {
    pub title: String,
    /// Initial size in logical pixels.
    pub size: (u32, u32),
    /// Smallest size the user can make the window, in logical pixels.
    pub min_size: Option<(u32, u32)>,
    /// The window's icon: RGBA bytes, width, height.
    pub icon: Option<(Vec<u8>, u32, u32)>,
    /// Colours to start with; the scale is taken from the display.
    pub theme: Theme,
    /// Close the window by itself after this long: for smoke tests.
    pub exit_after: Option<Duration>,
    /// The program's name for the desktop: the Wayland app id and the X11
    /// class (both parts), which `.desktop` files and docks match the
    /// window by. `None`: what the toolkit makes up.
    pub app_id: Option<String>,
}

impl Default for WindowOptions {
    fn default() -> Self {
        Self {
            title: String::new(),
            size: (1000, 700),
            min_size: Some((360, 300)),
            icon: None,
            theme: Theme::light(),
            exit_after: None,
            app_id: None,
        }
    }
}

/// How long painting took, for measurements.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct FrameStats {
    /// Frames painted in full (after a resize or a layout change).
    pub full_frames: u32,
    pub full_total: Duration,
    pub full_max: Duration,
    /// Frames where only a part of the window was painted.
    pub partial_frames: u32,
    pub partial_total: Duration,
    pub partial_max: Duration,
    /// Time spent handing frames to the window system, all frames.
    pub present_total: Duration,
    /// From the call of [`run`] to the first frame handed to the window system.
    pub first_frame: Option<Duration>,
}

impl FrameStats {
    fn record(&mut self, full: bool, took: Duration) {
        let (frames, total, max) = if full {
            (&mut self.full_frames, &mut self.full_total, &mut self.full_max)
        } else {
            (&mut self.partial_frames, &mut self.partial_total, &mut self.partial_max)
        };
        *frames += 1;
        *total += took;
        *max = (*max).max(took);
    }
}

/// What an [`App`] can do to its window.
#[derive(Debug, Default)]
pub struct Window {
    exit: bool,
    title: Option<String>,
    stats: FrameStats,
    attention: bool,
    /// A change of visibility asked for and not yet made.
    show: Option<bool>,
    /// The window was taken off the screen with [`Window::hide`].
    hidden: bool,
}

impl Window {
    /// Ask the window manager to draw the user's eye to the window (a
    /// flashing task bar entry, usually): a message arrived while it was
    /// in the background. Does nothing while the window has the focus.
    pub fn request_attention(&mut self) {
        self.attention = true;
    }

    /// Close the window and end [`run`].
    pub fn exit(&mut self) {
        self.exit = true;
    }

    /// Put the window back on the screen (after [`Window::hide`], or from
    /// behind other windows or minimised) and ask for the keyboard focus.
    pub fn show(&mut self) {
        self.show = Some(true);
        self.hidden = false;
    }

    /// Take the window off the screen (to a tray icon, say); the program
    /// keeps running and [`App`] keeps getting messages.
    pub fn hide(&mut self) {
        self.show = Some(false);
        self.hidden = true;
    }

    /// Whether the window is on the screen, as far as this program asked.
    pub fn is_visible(&self) -> bool {
        !self.hidden
    }

    pub fn set_title(&mut self, title: impl Into<String>) {
        self.title = Some(title.into());
    }

    pub fn frame_stats(&self) -> FrameStats {
        self.stats
    }
}

/// The application behind a window: receives the messages its widgets
/// emit (and those sent from other threads) and changes the [`Ui`].
pub trait App<M> {
    /// The window exists; the first frame has not been drawn yet.
    fn start(&mut self, _ui: &mut Ui<M>, _window: &mut Window) {}

    fn update(&mut self, message: M, ui: &mut Ui<M>, window: &mut Window);

    /// A key press, before any widget sees it: for an application whose
    /// own key map decides first what a key means (it knows what has the
    /// focus in its own terms). Return true to keep the key from the widgets.
    fn preview_key(&mut self, _key: &KeyEvent, _ui: &mut Ui<M>, _window: &mut Window) -> bool {
        false
    }

    /// The window got (`true`) or lost the keyboard focus.
    fn window_focused(&mut self, _focused: bool, _ui: &mut Ui<M>, _window: &mut Window) {}

    /// A key press no widget used: the place for global shortcuts.
    /// Return whether it was used.
    fn key(&mut self, _key: &KeyEvent, _ui: &mut Ui<M>, _window: &mut Window) -> bool {
        false
    }

    /// A file was dropped on the window and no widget took it.
    fn file_dropped(&mut self, _path: PathBuf, _pos: Point, _ui: &mut Ui<M>, _window: &mut Window) {}

    /// The user asked to close the window. Return false to keep it open
    /// (and, say, [`Window::hide`] it instead).
    fn close_requested(&mut self, _ui: &mut Ui<M>, _window: &mut Window) -> bool {
        true
    }
}

enum UserEvent<M> {
    Message(M),
    Wake,
}

/// Lets any thread reach the window's event loop.
pub struct Waker<M: 'static>(EventLoopProxy<UserEvent<M>>);

impl<M> Clone for Waker<M> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<M> std::fmt::Debug for Waker<M> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Waker")
    }
}

impl<M> Waker<M> {
    /// Deliver a message to [`App::update`] on the window's thread.
    /// Returns false if the window is gone.
    pub fn send(&self, message: M) -> bool {
        self.0.send_event(UserEvent::Message(message)).is_ok()
    }

    /// Make the loop run once (it repaints if anything changed).
    pub fn wake(&self) -> bool {
        self.0.send_event(UserEvent::Wake).is_ok()
    }
}

#[derive(Debug)]
pub enum RunError {
    EventLoop(String),
    Window(String),
    Surface(String),
}

impl std::fmt::Display for RunError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RunError::EventLoop(e) => write!(f, "event loop: {e}"),
            RunError::Window(e) => write!(f, "cannot open a window: {e}"),
            RunError::Surface(e) => write!(f, "cannot draw to the window: {e}"),
        }
    }
}

impl std::error::Error for RunError {}

struct Graphics {
    window: Rc<WinitWindow>,
    surface: Surface<Rc<WinitWindow>, Rc<WinitWindow>>,
}

struct Host<M: 'static, A> {
    app: A,
    options: WindowOptions,
    /// The tree, until the window exists and a `Ui` takes it.
    root: Option<Box<dyn Widget<M>>>,
    ui: Option<Ui<M>>,
    graphics: Option<Graphics>,
    control: Window,
    mods: Mods,
    pointer: Point,
    clicks: ClickCounter,
    cursor: Cursor,
    ime: Option<Rect>,
    /// A redraw we asked for is on its way (as opposed to one the
    /// window system wants, where the whole window must be painted).
    redraw_pending: bool,
    /// The window became visible again since the last frame.
    exposed: bool,
    /// Hiding the window closes it, and showing it opens a new one: Wayland
    /// has no other way to take a window off the screen (winit's
    /// `set_visible` does nothing there).
    hide_closes: bool,
    /// A window opened again starts maximized, as the closed one was.
    maximized: bool,
    started: Instant,
    trace: bool,
    error: Option<RunError>,
}

/// Open a window and run until it is closed. `build` gets the [`Waker`]
/// (to hand to background threads) and returns the application and its
/// widget tree. Fonts are the system's; the clipboard is the system's.
pub fn run<M: 'static, A: App<M>>(
    options: WindowOptions,
    build: impl FnOnce(Waker<M>) -> (A, Box<dyn Widget<M>>),
) -> Result<FrameStats, RunError> {
    let event_loop =
        EventLoop::<UserEvent<M>>::with_user_event().build().map_err(|e| RunError::EventLoop(e.to_string()))?;
    let (app, root) = build(Waker(event_loop.create_proxy()));
    let mut host = Host::new(app, options, root);
    event_loop.run_app(&mut host).map_err(|e| RunError::EventLoop(e.to_string()))?;
    match host.error {
        Some(error) => Err(error),
        None => Ok(host.control.stats),
    }
}

impl<M: 'static, A: App<M>> Host<M, A> {
    fn new(app: A, options: WindowOptions, root: Box<dyn Widget<M>>) -> Self {
        Self {
            app,
            options,
            root: Some(root),
            ui: None,
            graphics: None,
            control: Window::default(),
            mods: Mods::NONE,
            pointer: Point::default(),
            clicks: ClickCounter::default(),
            cursor: Cursor::Default,
            ime: None,
            redraw_pending: false,
            exposed: false,
            hide_closes: false,
            maximized: false,
            started: Instant::now(),
            trace: std::env::var_os("CAUTE_UI_TRACE").is_some(),
            error: None,
        }
    }

    fn open_window(&mut self, event_loop: &ActiveEventLoop) -> Result<Rc<WinitWindow>, RunError> {
        let options = &self.options;
        let mut attributes = WinitWindow::default_attributes()
            .with_title(options.title.clone())
            .with_maximized(self.maximized)
            .with_inner_size(LogicalSize::new(options.size.0, options.size.1));
        if let Some((width, height)) = options.min_size {
            attributes = attributes.with_min_inner_size(LogicalSize::new(width, height));
        }
        if let Some((rgba, width, height)) = &options.icon {
            attributes = attributes.with_window_icon(WindowIcon::from_rgba(rgba.clone(), *width, *height).ok());
        }
        if let Some(id) = &options.app_id {
            attributes = with_app_id(attributes, id);
        }
        let window =
            Rc::new(event_loop.create_window(attributes).map_err(|e| RunError::Window(e.to_string()))?);
        let context = Context::new(Rc::clone(&window)).map_err(|e| RunError::Surface(e.to_string()))?;
        let surface =
            Surface::new(&context, Rc::clone(&window)).map_err(|e| RunError::Surface(e.to_string()))?;
        self.graphics = Some(Graphics { window: Rc::clone(&window), surface });
        Ok(window)
    }

    fn create_window(&mut self, event_loop: &ActiveEventLoop) -> Result<(), RunError> {
        self.hide_closes |= is_wayland(event_loop);
        let window = self.open_window(event_loop)?;
        let theme = self.options.theme.clone().with_scale(window.scale_factor() as f32);
        let root = self.root.take().ok_or_else(|| RunError::Window("window created twice".into()))?;
        let mut ui = Ui::new(root, theme, Rc::new(FontSet::system()), system_clipboard());
        let size = window.inner_size();
        ui.resize(Size::new(size.width as i32, size.height as i32));
        ui.set_now(Instant::now());
        self.begin(ui, window.has_focus());
        Ok(())
    }

    /// Hides the window by closing it; the widgets stay.
    fn close_window(&mut self) {
        let Some(graphics) = self.graphics.take() else { return };
        let size = graphics.window.inner_size().to_logical(graphics.window.scale_factor());
        self.options.size = (size.width, size.height);
        self.maximized = graphics.window.is_maximized();
        // What the closed window can no longer report.
        self.mods = Mods::NONE;
        self.handle(&Event::PointerLeave);
        self.focus_changed(false);
    }

    fn reopen_window(&mut self, event_loop: &ActiveEventLoop) -> Result<(), RunError> {
        let window = self.open_window(event_loop)?;
        if let Some(ui) = &mut self.ui {
            ui.set_theme(ui.theme().clone().with_scale(window.scale_factor() as f32));
            let size = window.inner_size();
            ui.resize(Size::new(size.width as i32, size.height as i32));
        }
        // Nothing was asked of the new window yet.
        self.cursor = Cursor::Default;
        self.ime = None;
        self.redraw_pending = false;
        self.focus_changed(window.has_focus());
        Ok(())
    }

    fn set_shown(&mut self, show: bool, event_loop: &ActiveEventLoop) -> Result<(), RunError> {
        match &self.graphics {
            None if show => return self.reopen_window(event_loop),
            Some(_) if !show && self.hide_closes => self.close_window(),
            Some(graphics) => {
                graphics.window.set_visible(show);
                if show {
                    graphics.window.set_minimized(false);
                    graphics.window.focus_window();
                }
            }
            None => {}
        }
        Ok(())
    }

    /// The window is there: start the application. X11 reports the focus of
    /// a new window either way, Wayland only once the window gets it, so
    /// what it is now is passed on here.
    fn begin(&mut self, mut ui: Ui<M>, focused: bool) {
        self.app.start(&mut ui, &mut self.control);
        self.ui = Some(ui);
        self.focus_changed(focused);
    }

    fn focus_changed(&mut self, focused: bool) {
        self.handle(&Event::Focus(focused));
        if let Some(ui) = &mut self.ui {
            self.app.window_focused(focused, ui, &mut self.control);
        }
    }

    fn redraw(&mut self) -> Result<(), RunError> {
        let (Some(graphics), Some(ui)) = (&mut self.graphics, &mut self.ui) else {
            return Ok(());
        };
        let size = graphics.window.inner_size();
        let (Some(width), Some(height)) = (NonZeroU32::new(size.width), NonZeroU32::new(size.height)) else {
            return Ok(()); // Minimised.
        };
        // The size may have changed since the last `Resized` event was
        // handled; what is laid out must be what the buffer holds.
        ui.resize(Size::new(size.width as i32, size.height as i32));
        let surface_error = |e: softbuffer::SoftBufferError| RunError::Surface(e.to_string());
        graphics.surface.resize(width, height).map_err(surface_error)?;
        let mut buffer = graphics.surface.buffer_mut().map_err(surface_error)?;
        let ours = std::mem::take(&mut self.redraw_pending);
        let exposed = std::mem::take(&mut self.exposed);
        if repaint_all(buffer.age(), ours, exposed) {
            ui.invalidate();
        }
        let started = Instant::now();
        let damage = match Canvas::new(&mut buffer, size.width, size.height) {
            Some(mut canvas) => ui.paint(&mut canvas),
            None => Rect::ZERO,
        };
        let took = started.elapsed();
        // Even a frame with nothing new is handed over: it may be the
        // system's redraw merged into ours (see `presented_area`).
        if damage.w > 0 && damage.h > 0 {
            let full = damage.w as u32 == size.width && damage.h as u32 == size.height;
            self.control.stats.record(full, took);
            if self.trace {
                eprintln!(
                    "frame {}x{} damage {}x{}+{}+{}: {:.2} ms",
                    size.width,
                    size.height,
                    damage.w,
                    damage.h,
                    damage.x,
                    damage.y,
                    took.as_secs_f64() * 1e3
                );
            }
        }
        let shown = presented_area(width, height);
        let rect = softbuffer::Rect { x: shown.x as u32, y: shown.y as u32, width, height };
        let started = Instant::now();
        let presented = buffer.present_with_damage(&[rect]).map_err(surface_error);
        self.control.stats.present_total += started.elapsed();
        if self.control.stats.first_frame.is_none() {
            self.control.stats.first_frame = Some(self.started.elapsed());
        }
        presented
    }

    /// Feed an event to the widgets.
    fn handle(&mut self, event: &Event) -> bool {
        match &mut self.ui {
            Some(ui) => {
                ui.set_now(Instant::now());
                ui.handle(event)
            }
            None => false,
        }
    }

    /// After anything happened: pass messages on, then bring the window
    /// in line with what the widgets want (cursor, input method, redraw).
    fn settle(&mut self, event_loop: &ActiveEventLoop) {
        let Some(ui) = &mut self.ui else {
            return;
        };
        // Handling a message may emit more.
        for _ in 0..64 {
            let messages = ui.take_messages();
            if messages.is_empty() {
                break;
            }
            for message in messages {
                self.app.update(message, ui, &mut self.control);
            }
        }
        if let Some(title) = self.control.title.take() {
            if let Some(graphics) = &self.graphics {
                graphics.window.set_title(&title);
            }
            self.options.title = title;
        }
        if std::mem::take(&mut self.control.attention) && !ui.state().window_focused {
            if let Some(graphics) = &self.graphics {
                graphics.window.request_user_attention(Some(UserAttentionType::Informational));
            }
        }
        if self.control.exit {
            event_loop.exit();
            return;
        }
        if let Some(show) = self.control.show.take() {
            if let Err(error) = self.set_shown(show, event_loop) {
                self.fail(error, event_loop);
                return;
            }
        }
        let (Some(ui), Some(graphics)) = (&mut self.ui, &self.graphics) else {
            return; // Hidden: nothing to bring in line.
        };
        if ui.cursor() != self.cursor {
            self.cursor = ui.cursor();
            graphics.window.set_cursor(match self.cursor {
                Cursor::Default => CursorIcon::Default,
                Cursor::Pointer => CursorIcon::Pointer,
                Cursor::Text => CursorIcon::Text,
                Cursor::ResizeHorizontal => CursorIcon::ColResize,
                Cursor::ResizeVertical => CursorIcon::RowResize,
            });
        }
        if ui.ime_area() != self.ime {
            if ui.ime_area().is_some() != self.ime.is_some() {
                graphics.window.set_ime_allowed(ui.ime_area().is_some());
            }
            self.ime = ui.ime_area();
            if let Some(area) = self.ime {
                graphics.window.set_ime_cursor_area(
                    PhysicalPosition::new(area.x, area.y),
                    PhysicalSize::new(area.w.max(1) as u32, area.h.max(1) as u32),
                );
            }
        }
        if ui.needs_paint() && !self.redraw_pending {
            self.redraw_pending = true;
            graphics.window.request_redraw();
        }
    }

    fn fail(&mut self, error: RunError, event_loop: &ActiveEventLoop) {
        self.error = Some(error);
        event_loop.exit();
    }
}

fn mods_from(state: ModifiersState) -> Mods {
    Mods { shift: state.shift_key(), ctrl: state.control_key(), alt: state.alt_key(), logo: state.super_key() }
}

/// The Latin letter or digit printed on a key in the usual layout. With
/// a Cyrillic or Greek layout active, Ctrl+C still has to be Ctrl+C.
fn latin_for(code: KeyCode) -> Option<char> {
    const LETTERS: [KeyCode; 26] = [
        KeyCode::KeyA,
        KeyCode::KeyB,
        KeyCode::KeyC,
        KeyCode::KeyD,
        KeyCode::KeyE,
        KeyCode::KeyF,
        KeyCode::KeyG,
        KeyCode::KeyH,
        KeyCode::KeyI,
        KeyCode::KeyJ,
        KeyCode::KeyK,
        KeyCode::KeyL,
        KeyCode::KeyM,
        KeyCode::KeyN,
        KeyCode::KeyO,
        KeyCode::KeyP,
        KeyCode::KeyQ,
        KeyCode::KeyR,
        KeyCode::KeyS,
        KeyCode::KeyT,
        KeyCode::KeyU,
        KeyCode::KeyV,
        KeyCode::KeyW,
        KeyCode::KeyX,
        KeyCode::KeyY,
        KeyCode::KeyZ,
    ];
    const DIGITS: [KeyCode; 10] = [
        KeyCode::Digit0,
        KeyCode::Digit1,
        KeyCode::Digit2,
        KeyCode::Digit3,
        KeyCode::Digit4,
        KeyCode::Digit5,
        KeyCode::Digit6,
        KeyCode::Digit7,
        KeyCode::Digit8,
        KeyCode::Digit9,
    ];
    if let Some(index) = LETTERS.iter().position(|k| *k == code) {
        return Some((b'a' + index as u8) as char);
    }
    DIGITS.iter().position(|k| *k == code).map(|index| (b'0' + index as u8) as char)
}

fn translate_key(event: &winit::event::KeyEvent, mods: Mods) -> KeyEvent {
    let key = match &event.logical_key {
        WinitKey::Named(named) => match named {
            NamedKey::Enter => Key::Enter,
            NamedKey::Escape => Key::Escape,
            NamedKey::Tab => Key::Tab,
            NamedKey::Backspace => Key::Backspace,
            NamedKey::Delete => Key::Delete,
            NamedKey::ArrowLeft => Key::Left,
            NamedKey::ArrowRight => Key::Right,
            NamedKey::ArrowUp => Key::Up,
            NamedKey::ArrowDown => Key::Down,
            NamedKey::Home => Key::Home,
            NamedKey::End => Key::End,
            NamedKey::PageUp => Key::PageUp,
            NamedKey::PageDown => Key::PageDown,
            NamedKey::Insert => Key::Insert,
            NamedKey::Space => Key::Char(' '),
            NamedKey::F1 => Key::F(1),
            NamedKey::F2 => Key::F(2),
            NamedKey::F3 => Key::F(3),
            NamedKey::F4 => Key::F(4),
            NamedKey::F5 => Key::F(5),
            NamedKey::F6 => Key::F(6),
            NamedKey::F7 => Key::F(7),
            NamedKey::F8 => Key::F(8),
            NamedKey::F9 => Key::F(9),
            NamedKey::F10 => Key::F(10),
            NamedKey::F11 => Key::F(11),
            NamedKey::F12 => Key::F(12),
            _ => Key::Other,
        },
        WinitKey::Character(text) => {
            let typed = text.chars().next().and_then(|ch| ch.to_lowercase().next());
            let latin = match event.physical_key {
                PhysicalKey::Code(code) => latin_for(code),
                PhysicalKey::Unidentified(_) => None,
            };
            match (typed, latin) {
                // A letter of another alphabet: name the key by its
                // Latin legend, so shortcuts work in every layout.
                (Some(ch), Some(latin)) if !ch.is_ascii() => Key::Char(latin),
                (Some(ch), _) => Key::Char(ch),
                (None, Some(latin)) => Key::Char(latin),
                (None, None) => Key::Other,
            }
        }
        _ => Key::Other,
    };
    // Keys like Enter and Backspace come with control characters as
    // their "text"; that is not typing.
    let text = event
        .text
        .as_ref()
        .map(|text| text.to_string())
        .filter(|text| !mods.is_command() && !text.is_empty() && !text.chars().any(char::is_control));
    KeyEvent { key, mods, text, repeat: event.repeat }
}

impl<M: 'static, A: App<M>> ApplicationHandler<UserEvent<M>> for Host<M, A> {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.graphics.is_none() {
            if let Err(error) = self.create_window(event_loop) {
                self.fail(error, event_loop);
                return;
            }
            self.settle(event_loop);
        }
    }

    fn new_events(&mut self, event_loop: &ActiveEventLoop, cause: StartCause) {
        let now = Instant::now();
        if self.options.exit_after.is_some_and(|after| now.duration_since(self.started) >= after) {
            event_loop.exit();
            return;
        }
        if let (StartCause::ResumeTimeReached { .. }, Some(ui)) = (cause, &mut self.ui) {
            ui.set_now(now);
            ui.tick();
            self.settle(event_loop);
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let timers = self.ui.as_ref().and_then(Ui::next_deadline);
        let exit = self.options.exit_after.map(|after| self.started + after);
        let deadline = match (timers, exit) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        event_loop.set_control_flow(match deadline {
            Some(at) => ControlFlow::WaitUntil(at),
            None => ControlFlow::Wait,
        });
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: UserEvent<M>) {
        if let (UserEvent::Message(message), Some(ui)) = (event, &mut self.ui) {
            ui.set_now(Instant::now());
            self.app.update(message, ui, &mut self.control);
        }
        self.settle(event_loop);
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        // What is still said about a window that was hidden by closing it
        // (that it is destroyed, for one) is not about the program.
        if self.graphics.as_ref().is_none_or(|graphics| graphics.window.id() != id) {
            return;
        }
        let scale = self.ui.as_ref().map_or(1.0, |ui| ui.theme().scale);
        match event {
            WindowEvent::CloseRequested => {
                if let Some(ui) = &mut self.ui {
                    if self.app.close_requested(ui, &mut self.control) {
                        event_loop.exit();
                        return;
                    }
                }
            }
            // The window was destroyed without being asked (a window
            // manager's "kill", `xdotool windowclose`): there is nothing
            // left to run for.
            WindowEvent::Destroyed => {
                event_loop.exit();
                return;
            }
            WindowEvent::RedrawRequested => {
                if let Err(error) = self.redraw() {
                    self.fail(error, event_loop);
                    return;
                }
            }
            // Uncovered (another tag of the window manager, a window that
            // was over it went away): the window system may have lost
            // what was shown, so all of it is painted again.
            WindowEvent::Occluded(false) => {
                self.exposed = true;
                if let Some(graphics) = &self.graphics {
                    graphics.window.request_redraw();
                }
            }
            WindowEvent::Resized(size) => {
                if let Some(ui) = &mut self.ui {
                    ui.resize(Size::new(size.width as i32, size.height as i32));
                }
            }
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                if let Some(ui) = &mut self.ui {
                    let theme = ui.theme().clone().with_scale(scale_factor as f32);
                    ui.set_theme(theme);
                }
            }
            WindowEvent::Focused(focused) => {
                self.focus_changed(focused);
            }
            WindowEvent::ModifiersChanged(modifiers) => self.mods = mods_from(modifiers.state()),
            // Keys already held when the window gets the focus are
            // reported as synthetic presses (the Tab of Alt+Tab, for
            // one); they were meant for the window manager.
            WindowEvent::KeyboardInput { is_synthetic: true, .. } => {}
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                let key = translate_key(&event, self.mods);
                let previewed = match &mut self.ui {
                    Some(ui) => {
                        ui.set_now(Instant::now());
                        // Also at a key the application keeps from the widgets.
                        ui.dismiss_tip();
                        self.app.preview_key(&key, ui, &mut self.control)
                    }
                    None => false,
                };
                let used = previewed || self.handle(&Event::Key(key.clone()));
                if let (false, Some(ui)) = (used, &mut self.ui) {
                    self.app.key(&key, ui, &mut self.control);
                }
            }
            WindowEvent::Ime(ime) => {
                let event = match ime {
                    winit::event::Ime::Preedit(text, range) => Some(Ime::Preedit(text, range)),
                    winit::event::Ime::Commit(text) => Some(Ime::Commit(text)),
                    winit::event::Ime::Enabled | winit::event::Ime::Disabled => None,
                };
                if let Some(event) = event {
                    self.handle(&Event::Ime(event));
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.pointer = Point::new(position.x as i32, position.y as i32);
                self.handle(&Event::PointerMove { pos: self.pointer, mods: self.mods });
            }
            WindowEvent::CursorLeft { .. } => {
                self.handle(&Event::PointerLeave);
            }
            WindowEvent::MouseInput { state, button, .. } => {
                let button = match button {
                    MouseButton::Left => Some(PointerButton::Left),
                    MouseButton::Right => Some(PointerButton::Right),
                    MouseButton::Middle => Some(PointerButton::Middle),
                    _ => None,
                };
                if let Some(button) = button {
                    let (pos, mods) = (self.pointer, self.mods);
                    match state {
                        ElementState::Pressed => {
                            let clicks = match button {
                                PointerButton::Left => self.clicks.press(Instant::now(), pos),
                                _ => 1,
                            };
                            self.handle(&Event::PointerDown { pos, button, mods, clicks });
                        }
                        ElementState::Released => {
                            self.handle(&Event::PointerUp { pos, button, mods });
                        }
                    }
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                // winit: positive is away from the user (content moves
                // down); ours: positive moves towards the end.
                let (dx, dy) = match delta {
                    MouseScrollDelta::LineDelta(x, y) => (-x * WHEEL_NOTCH * scale, -y * WHEEL_NOTCH * scale),
                    MouseScrollDelta::PixelDelta(position) => (-position.x as f32, -position.y as f32),
                };
                self.handle(&Event::Wheel { pos: self.pointer, dx, dy, mods: self.mods });
            }
            WindowEvent::DroppedFile(path) => {
                let pos = self.pointer;
                let used = self.handle(&Event::FileDrop { pos, path: path.clone() });
                if let (false, Some(ui)) = (used, &mut self.ui) {
                    self.app.file_dropped(path, pos, ui, &mut self.control);
                }
            }
            _ => {}
        }
        self.settle(event_loop);
    }
}

/// Sets the app id (Wayland) and the class (X11) to `id`.
#[cfg(all(unix, not(target_os = "macos")))]
fn with_app_id(attributes: winit::window::WindowAttributes, id: &str) -> winit::window::WindowAttributes {
    use winit::platform::wayland::WindowAttributesExtWayland;
    use winit::platform::x11::WindowAttributesExtX11;
    let attributes = WindowAttributesExtX11::with_name(attributes, id, id);
    WindowAttributesExtWayland::with_name(attributes, id, id)
}

#[cfg(all(unix, not(target_os = "macos")))]
fn is_wayland(event_loop: &ActiveEventLoop) -> bool {
    winit::platform::wayland::ActiveEventLoopExtWayland::is_wayland(event_loop)
}

#[cfg(not(all(unix, not(target_os = "macos"))))]
fn is_wayland(_event_loop: &ActiveEventLoop) -> bool {
    false
}

#[cfg(not(all(unix, not(target_os = "macos"))))]
fn with_app_id(attributes: winit::window::WindowAttributes, _id: &str) -> winit::window::WindowAttributes {
    attributes
}

/// Whether a frame paints the whole window rather than only what changed.
///
/// Painting only the changes needs the previous frame in the buffer
/// (`buffer_age == 1`); a redraw the window system asked for (`ours` false)
/// or a window that was uncovered (`exposed`) gets everything.
fn repaint_all(buffer_age: u8, ours: bool, exposed: bool) -> bool {
    buffer_age != 1 || !ours || exposed
}

/// What of the buffer is handed to the window system: all of it, always.
///
/// On X11 a redraw the system wants after an `Expose` (the window came back
/// from another tag, or was moved off and on the screen) arrives as the same
/// `RedrawRequested` as one we asked for, and the two are merged into one
/// when they coincide - a blinking caret asks twice a second. That frame
/// then looks like ours and paints only the caret; handing over only that
/// part would leave the rest of the window stale until something else
/// changed. The buffer always holds the whole current frame (it is
/// repainted in full whenever it does not hold the previous one), so
/// presenting all of it is always right; it costs one copy of the window,
/// while the painting itself stays limited to what changed.
fn presented_area(width: NonZeroU32, height: NonZeroU32) -> Rect {
    Rect::new(0, 0, width.get() as i32, height.get() as i32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_frame_paints_only_the_changes_when_the_buffer_holds_the_last_frame() {
        assert!(!repaint_all(1, true, false));
        // First frame, a resized or rotated buffer, the system's own redraw,
        // a window that was uncovered: everything.
        assert!(repaint_all(0, true, false));
        assert!(repaint_all(2, true, false));
        assert!(repaint_all(1, false, false));
        assert!(repaint_all(1, true, true));
    }

    #[test]
    fn the_whole_buffer_is_presented_even_when_little_was_painted() {
        // Our caret frame and the system's expose merged into one redraw:
        // the stale rest of the window must be handed over too.
        let (w, h) = (NonZeroU32::new(1100).unwrap(), NonZeroU32::new(720).unwrap());
        assert!(!repaint_all(1, true, false), "the merged frame paints only the caret");
        assert_eq!(presented_area(w, h), Rect::new(0, 0, 1100, 720));
    }

    #[test]
    fn hiding_and_showing_are_remembered_until_the_host_acts() {
        let mut window = Window::default();
        assert!(window.is_visible());
        window.hide();
        assert!(!window.is_visible());
        assert_eq!(window.show.take(), Some(false));
        window.show();
        assert!(window.is_visible());
        assert_eq!(window.show, Some(true));
    }

    /// Remembers what it was told about the focus.
    #[derive(Default)]
    struct Told(Vec<bool>);

    impl App<()> for Told {
        fn update(&mut self, _message: (), _ui: &mut Ui<()>, _window: &mut Window) {}
        fn window_focused(&mut self, focused: bool, _ui: &mut Ui<()>, _window: &mut Window) {
            self.0.push(focused);
        }
    }

    /// review: Wayland reports no focus until a window gets it, so one that
    /// started behind another was taken to be looked at, and notified nothing.
    #[test]
    fn a_window_that_opens_without_the_focus_is_not_taken_to_have_it() {
        for focused in [false, true] {
            let mut host = Host::new(Told::default(), WindowOptions::default(), Box::new(crate::gap::<()>(1.0, 1.0)));
            let root = host.root.take().unwrap();
            let fonts = Rc::new(caute_draw::FixedFonts);
            host.begin(Ui::new(root, Theme::light(), fonts, Box::<crate::clipboard::MemoryClipboard>::default()), focused);
            assert_eq!(host.app.0, [focused]);
            assert_eq!(host.ui.unwrap().state().window_focused, focused);
        }
    }

    /// review: on Wayland, closing to the tray left the window open. Hidden by
    /// closing, the program keeps running and the window comes back. Opens a
    /// real window: `xvfb-run cargo test -p caute-ui a_window_hidden -- --ignored`.
    #[test]
    #[ignore = "needs an X display (a private one: a window appears)"]
    fn a_window_hidden_by_closing_it_comes_back() {
        use winit::platform::x11::EventLoopBuilderExtX11;

        #[derive(Default)]
        struct Steps {
            seen: Vec<(u8, u32)>,
            focus: Vec<bool>,
        }
        impl App<u8> for Steps {
            fn update(&mut self, step: u8, _ui: &mut Ui<u8>, window: &mut Window) {
                self.seen.push((step, window.frame_stats().full_frames));
                match step {
                    1 => window.hide(),
                    3 => window.show(),
                    4 => window.exit(),
                    _ => window.set_title("Changed while hidden"),
                }
            }
            fn window_focused(&mut self, focused: bool, _ui: &mut Ui<u8>, _window: &mut Window) {
                self.focus.push(focused);
            }
        }
        let event_loop = EventLoop::<UserEvent<u8>>::with_user_event().with_x11().with_any_thread(true).build().unwrap();
        let waker = Waker(event_loop.create_proxy());
        let steps = std::thread::spawn(move || {
            for step in 1..=4 {
                std::thread::sleep(Duration::from_millis(400));
                waker.send(step);
            }
        });
        let options = WindowOptions { size: (420, 320), ..WindowOptions::default() };
        let mut host = Host::new(Steps::default(), options, Box::new(crate::gap::<u8>(1.0, 1.0)));
        host.hide_closes = true;
        event_loop.run_app(&mut host).unwrap();
        steps.join().unwrap();
        assert!(host.error.is_none(), "{:?}", host.error);
        let [(1, first), (2, _), (3, hidden), (4, last)] = host.app.seen[..] else { panic!("{:?}", host.app.seen) };
        assert!(first > 0, "drawn at first");
        assert_eq!(hidden, first, "nothing is drawn while hidden");
        assert!(last > hidden, "drawn again in the new window");
        assert!(host.app.focus.contains(&false), "hidden is not looked at");
        assert_eq!((host.options.title.as_str(), host.options.size), ("Changed while hidden", (420, 320)));
    }
}
