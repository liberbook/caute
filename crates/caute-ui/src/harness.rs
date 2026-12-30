//! Driving a widget tree without a window: lay it out at a size, paint
//! it into memory, save a PNG, and feed it synthetic input. Used by this
//! crate's tests and meant for the tests of whatever is built on it.

use std::path::Path;
use std::rc::Rc;
use std::time::{Duration, Instant};

use caute_draw::{write_png, Canvas, FixedFonts, FontBackend, Point, Rect, Size, Theme};

use crate::clipboard::MemoryClipboard;
use crate::core::{Event, Key, KeyEvent, Mods, PointerButton, Widget};
use crate::ui::Ui;

pub struct Harness<M> {
    pub ui: Ui<M>,
    pixels: Vec<u32>,
    size: Size,
    now: Instant,
}

impl<M> std::fmt::Debug for Harness<M> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Harness").field("size", &self.size).finish_non_exhaustive()
    }
}

impl<M: 'static> Harness<M> {
    /// A window of `width` x `height` pixels with the light theme, an
    /// in-memory clipboard and [`FixedFonts`]: every character is 7 px
    /// wide at the default text size (wide ones 14) and lines are 20 px
    /// tall, so tests can compute where things are.
    pub fn new(root: impl Widget<M> + 'static, width: i32, height: i32) -> Self {
        Self::with(Box::new(root), width, height, Theme::light(), Rc::new(FixedFonts))
    }

    /// The same with a chosen theme and fonts (the system's, for
    /// screenshots).
    pub fn with(
        root: Box<dyn Widget<M>>,
        width: i32,
        height: i32,
        theme: Theme,
        fonts: Rc<dyn FontBackend>,
    ) -> Self {
        let mut ui = Ui::new(root, theme, fonts, Box::new(MemoryClipboard::default()));
        let size = Size::new(width.max(1), height.max(1));
        ui.resize(size);
        let now = Instant::now();
        ui.set_now(now);
        Self { ui, pixels: vec![0; size.w as usize * size.h as usize], size, now }
    }

    pub fn resize(&mut self, width: i32, height: i32) {
        self.size = Size::new(width.max(1), height.max(1));
        self.pixels = vec![0; self.size.w as usize * self.size.h as usize];
        self.ui.resize(self.size);
        self.ui.invalidate();
    }

    /// Paint everything and return the pixels (`0x00RRGGBB`, row by row).
    pub fn render(&mut self) -> &[u32] {
        self.ui.invalidate();
        self.paint_damage();
        &self.pixels
    }

    /// Paint only what changed since the last paint, as a window does.
    /// Returns the area that was painted.
    pub fn paint_damage(&mut self) -> Rect {
        let (width, height) = (self.size.w as u32, self.size.h as u32);
        match Canvas::new(&mut self.pixels, width, height) {
            Some(mut canvas) => self.ui.paint(&mut canvas),
            None => Rect::ZERO,
        }
    }

    pub fn pixels(&self) -> &[u32] {
        &self.pixels
    }

    /// The colour at a point, as of the last paint.
    pub fn pixel(&self, x: i32, y: i32) -> u32 {
        self.pixels[(y * self.size.w + x) as usize]
    }

    /// Render and write a PNG file.
    pub fn save_png(&mut self, path: &Path) -> std::io::Result<()> {
        self.render();
        write_png(path, &self.pixels, self.size.w as u32, self.size.h as u32)
    }

    /// Messages emitted since the last call.
    pub fn messages(&mut self) -> Vec<M> {
        self.ui.take_messages()
    }

    pub fn pointer_move(&mut self, x: i32, y: i32) {
        self.ui.handle(&Event::PointerMove { pos: Point::new(x, y), mods: Mods::NONE });
    }

    pub fn press(&mut self, x: i32, y: i32) {
        self.press_with(x, y, PointerButton::Left, Mods::NONE, 1);
    }

    pub fn press_with(&mut self, x: i32, y: i32, button: PointerButton, mods: Mods, clicks: u8) {
        let pos = Point::new(x, y);
        self.ui.handle(&Event::PointerMove { pos, mods });
        self.ui.handle(&Event::PointerDown { pos, button, mods, clicks });
    }

    pub fn release(&mut self, x: i32, y: i32) {
        self.release_with(x, y, PointerButton::Left);
    }

    pub fn release_with(&mut self, x: i32, y: i32, button: PointerButton) {
        self.ui.handle(&Event::PointerUp { pos: Point::new(x, y), button, mods: Mods::NONE });
    }

    pub fn click(&mut self, x: i32, y: i32) {
        self.press(x, y);
        self.release(x, y);
    }

    pub fn double_click(&mut self, x: i32, y: i32) {
        self.click(x, y);
        self.press_with(x, y, PointerButton::Left, Mods::NONE, 2);
        self.release(x, y);
    }

    pub fn right_click(&mut self, x: i32, y: i32) {
        self.press_with(x, y, PointerButton::Right, Mods::NONE, 1);
        self.release_with(x, y, PointerButton::Right);
    }

    /// Turn the wheel over a point; positive `dy` scrolls towards the end.
    pub fn wheel(&mut self, x: i32, y: i32, dy: f32) -> bool {
        self.ui.handle(&Event::Wheel { pos: Point::new(x, y), dx: 0.0, dy, mods: Mods::NONE })
    }

    /// Press a key. Returns whether a widget used it.
    pub fn key(&mut self, key: Key, mods: Mods) -> bool {
        self.ui.handle(&Event::Key(KeyEvent::new(key, mods)))
    }

    /// Type text, one key press per character.
    pub fn type_text(&mut self, text: &str) {
        for ch in text.chars() {
            let key = Key::Char(ch.to_lowercase().next().unwrap_or(ch));
            let event = KeyEvent { key, mods: Mods::NONE, text: Some(ch.to_string()), repeat: false };
            self.ui.handle(&Event::Key(event));
        }
    }

    /// Let time pass: timers that become due run.
    pub fn advance(&mut self, by: Duration) {
        let target = self.now + by;
        // Step from deadline to deadline, as an event loop would.
        while let Some(deadline) = self.ui.next_deadline().filter(|at| *at <= target) {
            self.now = deadline.max(self.now);
            self.ui.set_now(self.now);
            self.ui.tick();
        }
        self.now = target;
        self.ui.set_now(target);
        self.ui.tick();
    }
}
