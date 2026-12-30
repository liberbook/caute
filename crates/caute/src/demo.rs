//! `--demo`: the in-memory backend with a little life in it, so the program
//! can be tried and shown without a chat database or a network.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use caute_application::events::DomainEvent;
use caute_application::testing::{ids, FakeBackend};
use caute_application::Ports;
use caute_domain::{ChatRef, Content};
use caute_ui::draw::encode_png;

/// A picture made on the spot: a sky, a hill and a sun.
fn picture(width: u32, height: u32) -> Vec<u8> {
    let mut pixels = Vec::with_capacity((width * height) as usize);
    let (sun_x, sun_y, sun_r) = (width as f32 * 0.7, height as f32 * 0.35, height as f32 * 0.18);
    for y in 0..height {
        for x in 0..width {
            let t = y as f32 / height as f32;
            let hill = height as f32 * (0.72 + 0.08 * (x as f32 / width as f32 * 6.3).sin());
            let (r, g, b) = if (y as f32) > hill {
                (40.0 + 30.0 * t, 110.0 + 40.0 * (1.0 - t), 70.0)
            } else if (x as f32 - sun_x).hypot(y as f32 - sun_y) < sun_r {
                (255.0, 225.0, 120.0)
            } else {
                (90.0 + 120.0 * t, 150.0 + 60.0 * t, 235.0 - 60.0 * t)
            };
            pixels.push(((r.min(255.0) as u32) << 16) | ((g.min(255.0) as u32) << 8) | b.min(255.0) as u32);
        }
    }
    encode_png(&pixels, width, height).unwrap_or_default()
}

/// Bytes as a `data:` URI, the form in which thumbnails arrive.
fn data_uri(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::from("data:image/png;base64,");
    for chunk in bytes.chunks(3) {
        let n = chunk.iter().fold(0u32, |n, b| (n << 8) | u32::from(*b)) << (8 * (3 - chunk.len()));
        for i in 0..4 {
            out.push(if i <= chunk.len() { ALPHABET[((n >> (18 - 6 * i)) & 63) as usize] as char } else { '=' });
        }
    }
    out
}

/// The demo backend (its passphrase is `demo`).
#[derive(Debug, Clone)]
pub struct Demo {
    backend: FakeBackend,
    /// The long-words message was sent (once is enough).
    stretched: Arc<AtomicBool>,
}

impl Demo {
    pub fn new() -> Self {
        let backend = FakeBackend::demo();
        // A member reported the spam of the group the user moderates.
        let spam = backend.messages(ids::RUST).into_iter().find(|message| message.text.to_plain().contains("spam.example"));
        if let (Some(spam), ChatRef::Group(group)) = (spam, ids::RUST) {
            let _ = backend.receive_report(group, "carol", spam.id, "spam", "Selling coins again.");
        }
        // For checking the tray by hand or by script without going through
        // the settings: `CAUTE_DEMO_CLOSE_TO_TRAY=1 caute --demo`.
        if std::env::var_os("CAUTE_DEMO_CLOSE_TO_TRAY").is_some_and(|value| value == "1") {
            let _ = backend.ports().preferences.set(caute_presentation::PREF_CLOSE_TO_TRAY, "true");
        }
        // A style for screenshots: `CAUTE_DEMO_STYLE=minimal` (or use `--style`).
        if let Some(value) = std::env::var_os("CAUTE_DEMO_STYLE") {
            let _ = backend.ports().preferences.set(caute_presentation::appearance::PREF_UI_STYLE, &value.to_string_lossy());
        }
        Self { backend, stretched: Arc::new(AtomicBool::new(false)) }
    }

    pub fn ports(&self) -> Ports {
        self.backend.ports()
    }

    /// The sample pictures come without a thumbnail; a chat that is opened
    /// gets them here, as changes of its messages.
    pub fn chat_opened(&self, chat: ChatRef) {
        for mut message in self.backend.messages(chat) {
            if let Content::Image { preview } = &mut message.content {
                if !preview.contains("base64,") || preview.ends_with("base64,") {
                    *preview = data_uri(&picture(320, 200));
                    self.backend.push(DomainEvent::MessageChanged { chat, message });
                }
            }
        }
        // Something no line break fits into, to see that bubbles hold it.
        if chat == ids::BOB && !self.stretched.swap(true, Ordering::SeqCst) {
            let long = "The map is at https://example.org/maps/europe/switzerland/zurich/altstadt/lindenhof?zoom=17&layer=satellite&share=0123456789abcdefghijklmnopqrstuvwxyz and the word is Donaudampfschifffahrtsgesellschaftskapitänsmützenabzeichenherstellungsbetrieb.";
            let _ = self.backend.receive_text(chat, long);
        }
    }

    /// Someone writes to a chat.
    pub fn receive(&self, chat: ChatRef, text: &str) {
        let _ = self.backend.receive_text(chat, text);
    }

    /// Starts the thread that plays incoming messages, a file offer and a
    /// network hiccup once the chat is running.
    pub fn play(&self) {
        let backend = self.backend.clone();
        let spawned = thread::Builder::new().name("demo-script".to_owned()).spawn(move || {
            while !backend.is_started() {
                thread::sleep(Duration::from_millis(200));
            }
            let pause = |seconds: u64| thread::sleep(Duration::from_secs(seconds));
            pause(4);
            let _ = backend.receive_text(ids::BOB, "By the way, the photos from the trip are ready.");
            pause(3);
            let _ = backend.receive_file(ids::BOB, "trip-photos.zip", 3_566_000);
            pause(4);
            let _ = backend.receive_text(ids::RUST, "@alice the build is _green_ again 🎉");
            pause(5);
            let _ = backend.receive_text(ids::CAROL, "See you on Thursday!");
            pause(6);
            backend.push(DomainEvent::Network { connected: 2, total: 3 });
            pause(4);
            backend.push(DomainEvent::Network { connected: 3, total: 3 });
        });
        // Without the script the demo is only quieter.
        drop(spawned);
    }
}
