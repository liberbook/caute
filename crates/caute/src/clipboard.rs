//! The application's clipboard port on the toolkit's clipboard.
//!
//! The toolkit's clipboard belongs to one thread; the application copies
//! from its worker thread. So a thread of its own keeps the clipboard and
//! serves both directions.

use std::sync::mpsc::{channel, Sender};
use std::sync::Mutex;

use caute_application::ports::Clipboard;
use caute_application::{AppError, Result};

enum Request {
    Copy(String, Sender<bool>),
    Paste(Sender<Option<String>>),
}

/// The clipboard of the session, as the application's port.
pub struct SessionClipboard {
    requests: Mutex<Sender<Request>>,
}

impl std::fmt::Debug for SessionClipboard {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SessionClipboard")
    }
}

impl SessionClipboard {
    /// `open` makes the clipboard on the thread that will keep it.
    pub fn start(open: impl FnOnce() -> Box<dyn caute_ui::Clipboard> + Send + 'static) -> Self {
        let (requests, inbox) = channel::<Request>();
        let spawned = std::thread::Builder::new().name("clipboard".to_owned()).spawn(move || {
            let mut clipboard = open();
            for request in inbox {
                // An asker that stopped waiting is no reason to stop.
                match request {
                    Request::Copy(text, done) => drop(done.send(clipboard.set_text(&text))),
                    Request::Paste(done) => drop(done.send(clipboard.get_text())),
                }
            }
        });
        // Without the thread every request fails, which callers report.
        drop(spawned);
        Self { requests: Mutex::new(requests) }
    }

    fn ask<T>(&self, request: impl FnOnce(Sender<T>) -> Request) -> Option<T> {
        let (done, answer) = channel();
        self.requests.lock().unwrap_or_else(|p| p.into_inner()).send(request(done)).ok()?;
        answer.recv().ok()
    }
}

impl Clipboard for SessionClipboard {
    fn copy(&self, text: &str) -> Result<()> {
        match self.ask(|done| Request::Copy(text.to_owned(), done)) {
            Some(true) => Ok(()),
            _ => Err(AppError::Io("The clipboard could not be reached.".into())),
        }
    }

    fn paste(&self) -> Option<String> {
        self.ask(Request::Paste).flatten()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copies_and_pastes_through_its_thread() {
        let clipboard = SessionClipboard::start(|| Box::new(caute_ui::MemoryClipboard::default()));
        assert_eq!(clipboard.paste(), None);
        clipboard.copy("héllo").unwrap();
        assert_eq!(clipboard.paste().as_deref(), Some("héllo"));
    }
}
