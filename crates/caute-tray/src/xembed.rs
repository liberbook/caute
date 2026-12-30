//! The legacy X11 system tray (freedesktop "System Tray Protocol", XEmbed).
//!
//! The tray owns the selection `_NET_SYSTEM_TRAY_S<screen>`. An icon is a
//! small window of ours that asks the tray, by a client message, to embed
//! it; the tray reparents it into its panel and sizes it. Clicks on the
//! icon come to that window. There is no menu protocol: the menu is an
//! override-redirect popup window drawn by [`crate::popup`].
//!
//! The connection is x11rb's pure-Rust one (no libxcb, no `unsafe`). One
//! thread blocks in `wait_for_event`; [`XEmbed::changed`] reaches it by
//! sending a client message to a hidden window of the same connection.
//! When a StatusNotifierWatcher shows the icon, it is not docked here.

use std::sync::{Arc, Condvar, Mutex};

use caute_draw::{FontSet, Theme};
use x11rb::connection::Connection;
use x11rb::errors::ReplyOrIdError;
use x11rb::protocol::xproto::{
    AtomEnum, ButtonPressEvent, ClientMessageEvent, ColormapAlloc, ConnectionExt as _, CreateGCAux, CreateWindowAux,
    EventMask, GrabMode, ImageFormat, ImageOrder, PropMode, Screen, Window, WindowClass,
};
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;
use x11rb::{COPY_DEPTH_FROM_PARENT, CURRENT_TIME, NONE};

use crate::model::menu;
use crate::popup::Popup;
use crate::{backoff, Backend, Change, Host, IconLook, Shared, TrayEvent};

const SYSTEM_TRAY_REQUEST_DOCK: u32 = 0;
const XEMBED_MAPPED: u32 = 1;
/// Codes of the wake-up message.
const WAKE_CHANGE: u32 = 1;
const WAKE_STOP: u32 = 2;

/// Biggest `PutImage` sent at once, below the core protocol's request limit.
const MAX_IMAGE_BYTES: usize = 60_000;

struct Atoms {
    selection: u32,
    opcode: u32,
    visual: u32,
    manager: u32,
    xembed_info: u32,
    net_wm_name: u32,
    utf8: u32,
    wake: u32,
    resources: u32,
}

impl Atoms {
    fn intern(conn: &RustConnection, screen: usize) -> Result<Self, ReplyOrIdError> {
        let atom = |name: &str| -> Result<u32, ReplyOrIdError> { Ok(conn.intern_atom(false, name.as_bytes())?.reply()?.atom) };
        Ok(Self {
            selection: atom(&format!("_NET_SYSTEM_TRAY_S{screen}"))?,
            opcode: atom("_NET_SYSTEM_TRAY_OPCODE")?,
            visual: atom("_NET_SYSTEM_TRAY_VISUAL")?,
            manager: atom("MANAGER")?,
            xembed_info: atom("_XEMBED_INFO")?,
            net_wm_name: atom("_NET_WM_NAME")?,
            utf8: atom("UTF8_STRING")?,
            wake: atom("_SX_TRAY_WAKE")?,
            resources: atom("RESOURCE_MANAGER")?,
        })
    }
}

/// How the thread is reached from other threads.
struct Link {
    conn: Arc<RustConnection>,
    control: Window,
    wake: u32,
}

pub(crate) struct XEmbed {
    link: Mutex<Option<Link>>,
    stopped: Mutex<bool>,
    stop_signal: Condvar,
}

impl XEmbed {
    fn wake(&self, code: u32) {
        let link = self.link.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(link) = link.as_ref() {
            let event = ClientMessageEvent::new(32, link.control, link.wake, [code, 0, 0, 0, 0]);
            let _ = link.conn.send_event(false, link.control, EventMask::NO_EVENT, event);
            let _ = link.conn.flush();
        }
    }

    fn is_stopped(&self) -> bool {
        *self.stopped.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Sleeps for the pause, or less when stopped.
    fn pause(&self, attempt: u32) {
        let stopped = self.stopped.lock().unwrap_or_else(|p| p.into_inner());
        let _ = self.stop_signal.wait_timeout_while(stopped, backoff(attempt), |stopped| !*stopped);
    }
}

impl Backend for XEmbed {
    fn changed(&self, _change: Change) {
        self.wake(WAKE_CHANGE);
    }

    fn stop(&self) {
        *self.stopped.lock().unwrap_or_else(|p| p.into_inner()) = true;
        self.stop_signal.notify_all();
        self.wake(WAKE_STOP);
    }
}

/// Starts the thread when there is an X display at all.
pub(crate) fn start(shared: Arc<Shared>) -> Option<Arc<dyn Backend>> {
    std::env::var_os("DISPLAY").filter(|display| !display.is_empty())?;
    let backend = Arc::new(XEmbed {
        link: Mutex::new(None),
        stopped: Mutex::new(false),
        stop_signal: Condvar::new(),
    });
    let thread_backend = Arc::clone(&backend);
    std::thread::Builder::new()
        .name("caute-tray-x11".to_owned())
        .spawn(move || run(&thread_backend, &shared))
        .ok()?;
    Some(backend)
}

fn run(backend: &XEmbed, shared: &Shared) {
    let mut attempt = 0;
    while !backend.is_stopped() {
        let Ok((conn, screen)) = x11rb::connect(None) else {
            backend.pause(attempt);
            attempt += 1;
            continue;
        };
        let conn = Arc::new(conn);
        let outcome = Session::open(Arc::clone(&conn), screen, shared).and_then(|mut session| {
            *backend.link.lock().unwrap_or_else(|p| p.into_inner()) =
                Some(Link { conn: Arc::clone(&conn), control: session.control, wake: session.atoms.wake });
            attempt = 0;
            // A stop that came before the link existed was not heard.
            if backend.is_stopped() {
                session.leave();
                return Ok(());
            }
            session.serve(shared)
        });
        backend.link.lock().unwrap_or_else(|p| p.into_inner()).take();
        shared.set_host(Host::XEmbed, false);
        if outcome.is_ok() || backend.is_stopped() {
            return;
        }
        backend.pause(attempt);
        attempt += 1;
    }
}

/// Everything of one connection to the display.
struct Session {
    conn: Arc<RustConnection>,
    atoms: Atoms,
    screen: Screen,
    control: Window,
    /// The tray's window, while there is one.
    manager: Option<Window>,
    icon: Option<Icon>,
    menu: Option<OpenMenu>,
    fonts: Option<FontSet>,
    scale: f32,
    /// The menu is drawn in dark colours (the program's are).
    dark: bool,
}

/// Our window in the tray.
struct Icon {
    window: Window,
    gc: u32,
    depth: u8,
    /// Has its own alpha (a 32-bit visual): drawn premultiplied, no background needed.
    argb: bool,
    size: (u16, u16),
    embedded: bool,
    mapped: bool,
    /// What is on screen: size and unread mark.
    drawn: Option<(u16, u16, bool)>,
}

struct OpenMenu {
    window: Window,
    gc: u32,
    popup: Popup,
    hover: Option<usize>,
    /// A button went down inside since the menu opened: the release chooses.
    armed: bool,
}

impl Session {
    fn open(conn: Arc<RustConnection>, screen_index: usize, shared: &Shared) -> Result<Self, ReplyOrIdError> {
        let atoms = Atoms::intern(&conn, screen_index)?;
        let screen = conn.setup().roots.get(screen_index).cloned().ok_or(ReplyOrIdError::ConnectionError(
            x11rb::errors::ConnectionError::UnknownError,
        ))?;
        // A new tray announces itself on the root window with MANAGER.
        conn.change_window_attributes(
            screen.root,
            &x11rb::protocol::xproto::ChangeWindowAttributesAux::new().event_mask(EventMask::STRUCTURE_NOTIFY),
        )?;
        let control = conn.generate_id()?;
        conn.create_window(
            COPY_DEPTH_FROM_PARENT,
            control,
            screen.root,
            -1,
            -1,
            1,
            1,
            0,
            WindowClass::INPUT_ONLY,
            0,
            &CreateWindowAux::new(),
        )?;
        let scale = dpi_scale(&conn, &screen, &atoms);
        let mut session =
            Self { conn, atoms, screen, control, manager: None, icon: None, menu: None, fonts: None, scale, dark: false };
        session.look_for_tray(shared)?;
        session.conn.flush()?;
        Ok(session)
    }

    fn serve(&mut self, shared: &Shared) -> Result<(), ReplyOrIdError> {
        loop {
            let event = self.conn.wait_for_event()?;
            match self.handle(event, shared) {
                Ok(true) => {}
                Ok(false) => {
                    self.leave();
                    return Ok(());
                }
                // A request the server refused (a window the tray just
                // destroyed, an image of a window not on screen yet): the
                // connection is fine, the next event sets things right.
                Err(ReplyOrIdError::X11Error(error)) => trace(&format!("x11 error {:?}", error.error_kind)),
                Err(other) => return Err(other),
            }
            self.conn.flush()?;
        }
    }

    /// Takes the windows away; errors do not matter any more.
    fn leave(&mut self) {
        self.close_menu();
        if let Some(icon) = self.icon.take() {
            let _ = self.conn.destroy_window(icon.window);
        }
        let _ = self.conn.destroy_window(self.control);
        let _ = self.conn.flush();
    }

    /// Returns false to end the session.
    fn handle(&mut self, event: Event, shared: &Shared) -> Result<bool, ReplyOrIdError> {
        trace(&format!("x11 {event:?}"));
        match event {
            Event::ClientMessage(message) if message.type_ == self.atoms.wake => {
                if message.data.as_data32()[0] == WAKE_STOP {
                    return Ok(false);
                }
                self.look_for_tray(shared)?;
                self.paint_icon(shared)?;
                if self.menu.is_some() {
                    self.reopen_menu(shared)?;
                }
            }
            Event::ClientMessage(message) if message.type_ == self.atoms.manager => {
                if message.data.as_data32()[1] == self.atoms.selection {
                    self.drop_icon(shared);
                    self.look_for_tray(shared)?;
                }
            }
            Event::DestroyNotify(gone) if Some(gone.window) == self.manager => {
                self.manager = None;
                self.drop_icon(shared);
            }
            Event::ReparentNotify(moved) => {
                if let Some(icon) = self.icon.as_mut().filter(|icon| icon.window == moved.window) {
                    // Back on the root: the tray let go of it (it is closing).
                    if moved.parent == self.screen.root {
                        self.drop_icon(shared);
                    } else {
                        icon.embedded = true;
                        shared.set_host(Host::XEmbed, true);
                    }
                }
            }
            Event::MapNotify(map) => {
                if let Some(icon) = self.icon.as_mut().filter(|icon| icon.window == map.window) {
                    icon.mapped = true;
                    icon.drawn = None;
                    self.paint_icon(shared)?;
                }
            }
            Event::UnmapNotify(unmap) => {
                if let Some(icon) = self.icon.as_mut().filter(|icon| icon.window == unmap.window) {
                    icon.mapped = false;
                }
            }
            Event::ConfigureNotify(configure) => {
                if let Some(icon) = self.icon.as_mut().filter(|icon| icon.window == configure.window) {
                    icon.size = (configure.width, configure.height);
                    self.paint_icon(shared)?;
                }
            }
            Event::Expose(expose) => {
                if self.icon.as_ref().is_some_and(|icon| icon.window == expose.window) {
                    if let Some(icon) = self.icon.as_mut() {
                        icon.drawn = None;
                    }
                    self.paint_icon(shared)?;
                } else if self.menu.as_ref().is_some_and(|menu| menu.window == expose.window) {
                    self.paint_menu()?;
                }
            }
            Event::ButtonPress(press) => self.button_press(&press, shared)?,
            Event::ButtonRelease(release) => {
                if let Some(menu) = &self.menu {
                    if release.event == menu.window {
                        let chosen = menu.popup.hit(i32::from(release.event_x), i32::from(release.event_y));
                        if let (Some(index), true) = (chosen, menu.armed || menu.hover.is_some()) {
                            let action = menu.popup.items[index].action;
                            self.close_menu();
                            if let Some(action) = action {
                                shared.emit(action);
                            }
                        }
                    }
                }
            }
            Event::MotionNotify(motion) => {
                let hover = self.menu.as_ref().and_then(|menu| {
                    (motion.event == menu.window)
                        .then(|| menu.popup.hit(i32::from(motion.event_x), i32::from(motion.event_y)))
                        .flatten()
                });
                if let Some(menu) = self.menu.as_mut() {
                    if menu.hover != hover {
                        menu.hover = hover;
                        self.paint_menu()?;
                    }
                }
            }
            Event::KeyPress(key) if self.menu.is_some() => self.menu_key(key.detail, shared)?,
            _ => {}
        }
        Ok(true)
    }

    fn button_press(&mut self, press: &ButtonPressEvent, shared: &Shared) -> Result<(), ReplyOrIdError> {
        if let Some(menu) = self.menu.as_mut() {
            let inside = press.event == menu.window
                && (0..menu.popup.width).contains(&i32::from(press.event_x))
                && (0..menu.popup.height).contains(&i32::from(press.event_y));
            if inside {
                menu.armed = true;
            } else {
                self.close_menu();
            }
            return Ok(());
        }
        if !self.icon.as_ref().is_some_and(|icon| icon.window == press.event) {
            return Ok(());
        }
        match press.detail {
            1 => shared.emit(TrayEvent::Activate),
            3 => self.open_menu(shared, press.root_x, press.root_y)?,
            _ => {}
        }
        Ok(())
    }

    // ---- docking

    /// Docks the icon when a tray is there and the icon is not shown
    /// through StatusNotifierItem; takes it out when it is.
    fn look_for_tray(&mut self, shared: &Shared) -> Result<(), ReplyOrIdError> {
        if shared.sni_shown() {
            self.drop_icon(shared);
            return Ok(());
        }
        if self.icon.is_some() {
            return Ok(());
        }
        let owner = self.conn.get_selection_owner(self.atoms.selection)?.reply()?.owner;
        if owner == NONE {
            self.manager = None;
            return Ok(());
        }
        self.manager = Some(owner);
        // To hear when the tray goes away.
        self.conn.change_window_attributes(
            owner,
            &x11rb::protocol::xproto::ChangeWindowAttributesAux::new().event_mask(EventMask::STRUCTURE_NOTIFY),
        )?;
        let icon = self.create_icon(owner, &shared.config.title)?;
        let dock = ClientMessageEvent::new(32, owner, self.atoms.opcode, [CURRENT_TIME, SYSTEM_TRAY_REQUEST_DOCK, icon.window, 0, 0]);
        self.conn.send_event(false, owner, EventMask::NO_EVENT, dock)?;
        self.icon = Some(icon);
        Ok(())
    }

    fn drop_icon(&mut self, shared: &Shared) {
        self.close_menu();
        if let Some(icon) = self.icon.take() {
            let _ = self.conn.unmap_window(icon.window);
            let _ = self.conn.destroy_window(icon.window);
        }
        shared.set_host(Host::XEmbed, false);
    }

    /// The tray may ask for a visual with alpha; otherwise the icon is
    /// drawn over what the tray shows behind it.
    fn tray_visual(&self, manager: Window) -> Option<(u32, u8)> {
        let reply = self.conn.get_property(false, manager, self.atoms.visual, AtomEnum::VISUALID, 0, 1).ok()?.reply().ok()?;
        let visual = reply.value32()?.next()?;
        self.screen
            .allowed_depths
            .iter()
            .find(|depth| depth.visuals.iter().any(|candidate| candidate.visual_id == visual))
            .map(|depth| (visual, depth.depth))
    }

    fn create_icon(&self, manager: Window, title: &str) -> Result<Icon, ReplyOrIdError> {
        let conn = &self.conn;
        let window = conn.generate_id()?;
        let events = EventMask::EXPOSURE | EventMask::STRUCTURE_NOTIFY | EventMask::BUTTON_PRESS | EventMask::BUTTON_RELEASE;
        let (depth, argb) = match self.tray_visual(manager).filter(|(_, depth)| *depth == 32) {
            Some((visual, depth)) => {
                let colormap = conn.generate_id()?;
                conn.create_colormap(ColormapAlloc::NONE, colormap, self.screen.root, visual)?;
                let aux = CreateWindowAux::new().background_pixel(0).border_pixel(0).colormap(colormap).event_mask(events);
                conn.create_window(depth, window, self.screen.root, 0, 0, 22, 22, 0, WindowClass::INPUT_OUTPUT, visual, &aux)?;
                (depth, true)
            }
            None => {
                // The tray's background shows through until the icon is drawn over it.
                let aux = CreateWindowAux::new().background_pixmap(x11rb::protocol::xproto::BackPixmap::PARENT_RELATIVE).event_mask(events);
                conn.create_window(
                    self.screen.root_depth,
                    window,
                    self.screen.root,
                    0,
                    0,
                    22,
                    22,
                    0,
                    WindowClass::INPUT_OUTPUT,
                    self.screen.root_visual,
                    &aux,
                )?;
                (self.screen.root_depth, false)
            }
        };
        conn.change_property32(PropMode::REPLACE, window, self.atoms.xembed_info, self.atoms.xembed_info, &[0, XEMBED_MAPPED])?;
        conn.change_property8(PropMode::REPLACE, window, self.atoms.net_wm_name, self.atoms.utf8, title.as_bytes())?;
        conn.change_property8(PropMode::REPLACE, window, AtomEnum::WM_NAME, AtomEnum::STRING, title.as_bytes())?;
        let gc = conn.generate_id()?;
        conn.create_gc(gc, window, &CreateGCAux::new())?;
        Ok(Icon { window, gc, depth, argb, size: (22, 22), embedded: false, mapped: false, drawn: None })
    }

    // ---- painting

    fn paint_icon(&mut self, shared: &Shared) -> Result<(), ReplyOrIdError> {
        let Some(icon) = self.icon.as_mut() else { return Ok(()) };
        let unread = shared.state().unread > 0;
        let (w, h) = icon.size;
        if w == 0 || h == 0 || icon.drawn == Some((w, h, unread)) || !icon.embedded || !icon.mapped {
            return Ok(());
        }
        icon.drawn = Some((w, h, unread));
        let side = w.min(h);
        let (x0, y0) = ((w - side) / 2, (h - side) / 2);
        let (window, argb) = (icon.window, icon.argb);
        // What the tray shows behind the icon: to blend the edges with, and
        // to pick the icon's colours for a dark or a light panel.
        let behind = if argb {
            // Our own window is transparent: look at the screen under it.
            self.screen_under(window, w, h)
        } else {
            self.conn.clear_area(false, window, 0, 0, w, h)?;
            let image = self.conn.get_image(ImageFormat::Z_PIXMAP, window, 0, 0, w, h, !0)?.reply()?;
            let mut pixels = from_bytes(&image.data, self.conn.setup().image_byte_order);
            pixels.resize(usize::from(w) * usize::from(h), 0);
            Some(pixels)
        };
        // Only the top and bottom rows: the icon leaves them clear, so a
        // copy of it already on screen does not sway the answer.
        let dark_backdrop = behind.as_deref().map_or(shared.state().dark, |pixels| {
            let row = usize::from(w);
            let edges: Vec<u32> = pixels.iter().take(row).chain(pixels.iter().skip(pixels.len().saturating_sub(row))).copied().collect();
            is_dark(&edges)
        });
        let art = (shared.config.icon)(u32::from(side), IconLook { unread, dark_backdrop });
        if art.len() != usize::from(side) * usize::from(side) {
            return Ok(());
        }
        let pixels: Vec<u32> = match behind {
            Some(mut pixels) if !argb => {
                place(&mut pixels, w, &art, side, x0, y0, blend);
                pixels
            }
            _ => {
                let mut pixels = vec![0u32; usize::from(w) * usize::from(h)];
                place(&mut pixels, w, &art, side, x0, y0, |_, pixel| premultiply(pixel));
                pixels
            }
        };
        let Some(icon) = self.icon.as_ref() else { return Ok(()) };
        let (window, gc, depth) = (icon.window, icon.gc, icon.depth);
        self.put_pixels(window, gc, depth, w, &pixels)
    }

    /// Sends pixels in strips small enough for one request each.
    /// The screen's pixels where `window` is (for a window with its own
    /// alpha, whose own contents say nothing about the panel).
    fn screen_under(&self, window: Window, w: u16, h: u16) -> Option<Vec<u32>> {
        let root = self.screen.root;
        let at = self.conn.translate_coordinates(window, root, 0, 0).ok()?.reply().ok()?;
        let image = self.conn.get_image(ImageFormat::Z_PIXMAP, root, at.dst_x, at.dst_y, w, h, !0).ok()?.reply().ok()?;
        let pixels = from_bytes(&image.data, self.conn.setup().image_byte_order);
        (pixels.len() >= usize::from(w) * usize::from(h)).then_some(pixels)
    }

    fn put_pixels(&self, window: Window, gc: u32, depth: u8, width: u16, pixels: &[u32]) -> Result<(), ReplyOrIdError> {
        let row_bytes = usize::from(width) * 4;
        if row_bytes == 0 {
            return Ok(());
        }
        let rows_per_strip = (MAX_IMAGE_BYTES / row_bytes).max(1);
        let order = self.conn.setup().image_byte_order;
        for (strip, chunk) in pixels.chunks(rows_per_strip * usize::from(width)).enumerate() {
            let rows = (chunk.len() / usize::from(width)) as u16;
            let bytes = to_bytes(chunk, order);
            let y = (strip * rows_per_strip) as i16;
            self.conn.put_image(ImageFormat::Z_PIXMAP, window, gc, width, rows, 0, y, 0, depth, &bytes)?;
        }
        Ok(())
    }

    // ---- the menu

    fn open_menu(&mut self, shared: &Shared, x: i16, y: i16) -> Result<(), ReplyOrIdError> {
        self.close_menu();
        let fonts = self.fonts.get_or_insert_with(FontSet::system);
        let popup = Popup::new(menu(&shared.state()), self.scale, fonts);
        self.dark = shared.state().dark;
        let (width, height) = (popup.width.clamp(1, 4000) as u16, popup.height.clamp(1, 4000) as u16);
        // Beside the pointer, inside the screen (a tray at the bottom opens it upwards).
        let screen_w = i32::from(self.screen.width_in_pixels);
        let screen_h = i32::from(self.screen.height_in_pixels);
        let left = (i32::from(x)).min(screen_w - i32::from(width)).max(0);
        let top = if i32::from(y) + i32::from(height) > screen_h { i32::from(y) - i32::from(height) } else { i32::from(y) + 1 };
        let window = self.conn.generate_id()?;
        let aux = CreateWindowAux::new()
            .override_redirect(1)
            .save_under(1)
            .background_pixel(self.screen.white_pixel)
            .event_mask(
                EventMask::EXPOSURE
                    | EventMask::BUTTON_PRESS
                    | EventMask::BUTTON_RELEASE
                    | EventMask::POINTER_MOTION
                    | EventMask::KEY_PRESS,
            );
        self.conn.create_window(
            self.screen.root_depth,
            window,
            self.screen.root,
            left as i16,
            top.max(0) as i16,
            width,
            height,
            0,
            WindowClass::INPUT_OUTPUT,
            self.screen.root_visual,
            &aux,
        )?;
        let name = format!("{} menu", shared.config.title);
        self.conn.change_property8(PropMode::REPLACE, window, AtomEnum::WM_NAME, AtomEnum::STRING, name.as_bytes())?;
        let gc = self.conn.generate_id()?;
        self.conn.create_gc(gc, window, &CreateGCAux::new())?;
        self.conn.map_window(window)?;
        // Clicks anywhere come here, so that one outside closes the menu.
        let mask = EventMask::BUTTON_PRESS | EventMask::BUTTON_RELEASE | EventMask::POINTER_MOTION;
        self.conn.grab_pointer(false, window, mask, GrabMode::ASYNC, GrabMode::ASYNC, NONE, NONE, CURRENT_TIME)?;
        self.conn.grab_keyboard(false, window, CURRENT_TIME, GrabMode::ASYNC, GrabMode::ASYNC)?;
        self.menu = Some(OpenMenu { window, gc, popup, hover: None, armed: false });
        self.paint_menu()
    }

    /// The state changed while the menu is open: draw it anew in place.
    fn reopen_menu(&mut self, shared: &Shared) -> Result<(), ReplyOrIdError> {
        let fonts = self.fonts.get_or_insert_with(FontSet::system);
        let items = menu(&shared.state());
        self.dark = shared.state().dark;
        if let Some(open) = self.menu.as_mut() {
            let popup = Popup::new(items, self.scale, fonts);
            if (popup.width, popup.height) == (open.popup.width, open.popup.height) {
                open.popup = popup;
            }
        }
        self.paint_menu()
    }

    /// A key while the menu is open (it has the keyboard grabbed). Key
    /// codes are those of the usual X keyboard map (evdev): looking up key
    /// symbols would need the keyboard extension for three keys.
    fn menu_key(&mut self, code: u8, shared: &Shared) -> Result<(), ReplyOrIdError> {
        const ESCAPE: u8 = 9;
        const RETURN: u8 = 36;
        const SPACE: u8 = 65;
        const KP_ENTER: u8 = 104;
        const UP: u8 = 111;
        const DOWN: u8 = 116;
        let Some(menu) = self.menu.as_mut() else { return Ok(()) };
        match code {
            UP | DOWN => {
                let hover = menu.popup.step(menu.hover, code == DOWN);
                if hover != menu.hover {
                    menu.hover = hover;
                    self.paint_menu()?;
                }
            }
            RETURN | KP_ENTER | SPACE => {
                let action = menu.hover.and_then(|index| menu.popup.items[index].action);
                self.close_menu();
                if let Some(action) = action {
                    shared.emit(action);
                }
            }
            ESCAPE => self.close_menu(),
            _ => {}
        }
        Ok(())
    }

    fn paint_menu(&mut self) -> Result<(), ReplyOrIdError> {
        let Some(menu) = &self.menu else { return Ok(()) };
        let dark = self.dark;
        let fonts = self.fonts.get_or_insert_with(FontSet::system);
        let theme = if dark { Theme::dark() } else { Theme::light() }.with_scale(self.scale);
        let pixels = menu.popup.paint(fonts, &theme, menu.hover);
        let (window, gc, width) = (menu.window, menu.gc, menu.popup.width as u16);
        self.put_pixels(window, gc, self.screen.root_depth, width, &pixels)
    }

    fn close_menu(&mut self) {
        if let Some(menu) = self.menu.take() {
            let _ = self.conn.ungrab_pointer(CURRENT_TIME);
            let _ = self.conn.ungrab_keyboard(CURRENT_TIME);
            let _ = self.conn.destroy_window(menu.window);
        }
    }
}

/// The display scale from `Xft.dpi` (96 is 1.0); 1.0 when it is not set.
fn dpi_scale(conn: &RustConnection, screen: &Screen, atoms: &Atoms) -> f32 {
    let reply = conn
        .get_property(false, screen.root, atoms.resources, AtomEnum::STRING, 0, 100_000)
        .ok()
        .and_then(|cookie| cookie.reply().ok());
    let text = reply.map(|reply| String::from_utf8_lossy(&reply.value).into_owned()).unwrap_or_default();
    parse_dpi(&text).map_or(1.0, |dpi| (dpi / 96.0).clamp(1.0, 4.0))
}

fn parse_dpi(resources: &str) -> Option<f32> {
    resources.lines().find_map(|line| line.strip_prefix("Xft.dpi:")).and_then(|value| value.trim().parse().ok())
}

/// Copies `art` (`side` square) into `pixels` (`width` wide) at `(x0, y0)`,
/// combining each pixel with what is there.
/// Whether pixels (`0x..RRGGBB`) are dark on average.
fn is_dark(pixels: &[u32]) -> bool {
    if pixels.is_empty() {
        return false;
    }
    let luminance = |p: &u32| 0.2126 * ((p >> 16) & 0xFF) as f32 + 0.7152 * ((p >> 8) & 0xFF) as f32 + 0.0722 * (p & 0xFF) as f32;
    pixels.iter().map(luminance).sum::<f32>() / (pixels.len() as f32) < 128.0
}

fn place(pixels: &mut [u32], width: u16, art: &[u32], side: u16, x0: u16, y0: u16, combine: impl Fn(u32, u32) -> u32) {
    let width = usize::from(width);
    for row in 0..usize::from(side) {
        for column in 0..usize::from(side) {
            let at = (usize::from(y0) + row) * width + usize::from(x0) + column;
            if let Some(target) = pixels.get_mut(at) {
                *target = combine(*target, art[row * usize::from(side) + column]);
            }
        }
    }
}

fn premultiply(pixel: u32) -> u32 {
    let alpha = pixel >> 24;
    let channel = |shift: u32| (((pixel >> shift) & 0xFF) * alpha + 127) / 255;
    (alpha << 24) | (channel(16) << 16) | (channel(8) << 8) | channel(0)
}

/// `over` (straight alpha) on an opaque `under`.
fn blend(under: u32, over: u32) -> u32 {
    let alpha = over >> 24;
    let channel = |shift: u32| {
        let (a, b) = ((under >> shift) & 0xFF, (over >> shift) & 0xFF);
        (b * alpha + a * (255 - alpha) + 127) / 255
    };
    (channel(16) << 16) | (channel(8) << 8) | channel(0)
}

fn to_bytes(pixels: &[u32], order: ImageOrder) -> Vec<u8> {
    if order == ImageOrder::MSB_FIRST {
        pixels.iter().flat_map(|pixel| pixel.to_be_bytes()).collect()
    } else {
        pixels.iter().flat_map(|pixel| pixel.to_le_bytes()).collect()
    }
}

fn from_bytes(bytes: &[u8], order: ImageOrder) -> Vec<u32> {
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|&b| {
            if order == ImageOrder::MSB_FIRST {
                u32::from_be_bytes(b)
            } else {
                u32::from_le_bytes(b)
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pixels_are_combined_the_way_the_visual_wants() {
        assert_eq!(premultiply(0xFF12_3456), 0xFF12_3456);
        assert_eq!(premultiply(0x80FF_0000), 0x8080_0000);
        assert_eq!(premultiply(0x00FF_FFFF), 0);
        assert_eq!(blend(0x0000_00FF, 0xFFFF_0000), 0x00FF_0000);
        assert_eq!(blend(0x0000_00FF, 0x00FF_0000), 0x0000_00FF);
        assert_eq!(blend(0x0000_0000, 0x80FF_FFFF), 0x0080_8080);
    }

    #[test]
    fn art_is_placed_inside_bounds() {
        let mut pixels = vec![0u32; 4 * 3];
        place(&mut pixels, 4, &[1, 2, 3, 4], 2, 1, 1, |_, art| art);
        assert_eq!(pixels, [0, 0, 0, 0, 0, 1, 2, 0, 0, 3, 4, 0]);
        let bytes = to_bytes(&[0x0102_0304], ImageOrder::LSB_FIRST);
        assert_eq!(bytes, [4, 3, 2, 1]);
        assert_eq!(from_bytes(&bytes, ImageOrder::LSB_FIRST), [0x0102_0304]);
        assert_eq!(from_bytes(&to_bytes(&[7], ImageOrder::MSB_FIRST), ImageOrder::MSB_FIRST), [7]);
    }

    #[test]
    fn the_scale_comes_from_xft_dpi() {
        assert_eq!(parse_dpi("Xft.antialias:\ttrue\nXft.dpi:\t144\n"), Some(144.0));
        assert_eq!(parse_dpi("nothing"), None);
    }
}

/// Docks a test icon in the real tray of `$DISPLAY` for a few seconds:
/// `cargo test -p caute-tray real_tray -- --ignored --nocapture`.
#[cfg(test)]
mod real {
    use super::*;
    use crate::{Backends, Tray, TrayConfig, TrayState};

    #[test]
    #[ignore = "needs an X display with a system tray"]
    fn real_tray() {
        let icon: crate::IconPainter = Arc::new(|side, look: crate::IconLook| {
            let mut pixels = vec![0xFF0A_6CFF; (side * side) as usize];
            if look.unread {
                for pixel in pixels.iter_mut().take((side * side / 3) as usize) {
                    *pixel = 0xFFE0_3030;
                }
            }
            pixels
        });
        let config = TrayConfig { id: "caute-tray-test".into(), title: "caute-tray test".into(), icon_name: "x".into(), icon };
        let seen = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&seen);
        let tray = Tray::start_with(config, TrayState::default(), Backends { sni: false, xembed: true }, move |event| {
            eprintln!("event {event:?}");
            sink.lock().unwrap().push(event);
        });
        let wait: u64 = std::env::var("CAUTE_TRAY_WAIT").ok().and_then(|v| v.parse().ok()).unwrap_or(3);
        std::thread::sleep(std::time::Duration::from_secs(wait));
        eprintln!("available: {}", tray.available());
        tray.set_unread(3);
        std::thread::sleep(std::time::Duration::from_secs(wait));
        drop(tray);
        std::thread::sleep(std::time::Duration::from_millis(300));
        assert!(seen.lock().unwrap().contains(&TrayEvent::Available(true)));
    }

    /// Sends a synthetic press and release of a button to a window at a
    /// point of it, without moving the pointer: `CAUTE_CLICK=<window>,<x>,<y>,<button>`.
    #[test]
    #[ignore = "drives a window of a running program"]
    fn click() {
        use x11rb::protocol::xproto::{ButtonPressEvent, BUTTON_PRESS_EVENT, BUTTON_RELEASE_EVENT};
        let spec = std::env::var("CAUTE_CLICK").expect("CAUTE_CLICK=<window>,<x>,<y>,<button>");
        let parts: Vec<u32> = spec
            .split(',')
            .map(|part| u32::from_str_radix(part.trim_start_matches("0x"), if part.starts_with("0x") { 16 } else { 10 }).unwrap())
            .collect();
        let (conn, screen) = x11rb::connect(None).unwrap();
        let root = conn.setup().roots[screen].root;
        for (kind, mask) in [(BUTTON_PRESS_EVENT, EventMask::BUTTON_PRESS), (BUTTON_RELEASE_EVENT, EventMask::BUTTON_RELEASE)] {
            let event = ButtonPressEvent {
                response_type: kind,
                detail: parts[3] as u8,
                sequence: 0,
                time: CURRENT_TIME,
                root,
                event: parts[0],
                child: NONE,
                root_x: 0,
                root_y: 0,
                event_x: parts[1] as i16,
                event_y: parts[2] as i16,
                state: x11rb::protocol::xproto::KeyButMask::default(),
                same_screen: true,
            };
            conn.send_event(false, parts[0], mask, event).unwrap();
            conn.flush().unwrap();
            std::thread::sleep(std::time::Duration::from_millis(150));
        }
    }
}

/// Prints what happens on the connection when `CAUTE_TRAY_TRACE` is set.
fn trace(what: &str) {
    if std::env::var_os("CAUTE_TRAY_TRACE").is_some() {
        eprintln!("caute-tray: {what}");
    }
}
