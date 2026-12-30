//! The shell over a window that is not there: the same routing of keys,
//! pointer and messages as in a real window, painted into memory. Used by
//! `--render`, `--bench` and the tests.

use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use caute_application::App;
use caute_ui::draw::{FontBackend, Theme};
use caute_ui::{Event, Harness, Key, KeyEvent, Mods};

use crate::msg::Msg;
use crate::shell::{Options, Shell};
use crate::view;

#[derive(Debug)]
pub struct Headless {
    pub harness: Harness<Msg>,
    pub shell: Shell,
}

impl Headless {
    /// `size` is in pixels, as painted.
    pub fn new(app: Arc<App>, options: Options, size: (i32, i32), theme: Theme, fonts: Rc<dyn FontBackend>) -> Self {
        let harness = Harness::with(view::root(), size.0, size.1, theme, fonts);
        let mut headless = Self { harness, shell: Shell::new(app, options, || {}) };
        headless.shell.start(&mut headless.harness.ui);
        headless
    }

    /// Hands what the widgets reported to the shell.
    pub fn pump(&mut self) {
        for _ in 0..64 {
            let messages = self.harness.messages();
            if messages.is_empty() {
                break;
            }
            for message in messages {
                self.shell.message(message, &mut self.harness.ui);
            }
        }
    }

    /// Waits for the application to finish what it was asked, then draws.
    pub fn idle(&mut self) {
        self.pump();
        self.shell.wait_idle(&mut self.harness.ui);
        self.pump();
    }

    /// Runs until the scripted steps are done and nothing more arrives,
    /// for at most `limit`.
    pub fn run_script(&mut self, limit: Duration) {
        let deadline = Instant::now() + limit;
        let mut quiet = 0;
        while Instant::now() < deadline && quiet < 20 {
            std::thread::sleep(Duration::from_millis(25));
            self.idle();
            quiet = if self.shell.script_done() { quiet + 1 } else { 0 };
        }
    }

    /// A key press, routed as the window routes it.
    pub fn key_event(&mut self, key: KeyEvent) {
        let ui = &mut self.harness.ui;
        ui.dismiss_tip();
        if !self.shell.preview_key(&key, ui) && !ui.handle(&Event::Key(key.clone())) {
            self.shell.unused_key(&key, ui);
        }
        self.pump();
    }

    #[cfg(test)]
    pub fn key(&mut self, key: Key, mods: Mods) {
        self.key_event(KeyEvent::new(key, mods));
    }

    /// Types text, one key press per character.
    pub fn type_text(&mut self, text: &str) {
        for ch in text.chars() {
            let key = Key::Char(ch.to_lowercase().next().unwrap_or(ch));
            self.key_event(KeyEvent { key, mods: Mods::NONE, text: Some(ch.to_string()), repeat: false });
        }
    }

    #[cfg(test)]
    pub fn click(&mut self, x: i32, y: i32) {
        self.harness.click(x, y);
        self.pump();
    }

    #[cfg(test)]
    pub fn right_click(&mut self, x: i32, y: i32) {
        self.harness.right_click(x, y);
        self.pump();
    }

    /// Turns the wheel over a point; positive scrolls towards the end.
    pub fn wheel(&mut self, x: i32, y: i32, dy: f32) {
        self.harness.wheel(x, y, dy);
        self.pump();
    }

    pub fn save_png(&mut self, path: &Path) -> std::io::Result<()> {
        self.harness.save_png(path)
    }
}
