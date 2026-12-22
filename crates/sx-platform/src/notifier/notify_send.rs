//! The fallback: notifications through the `notify-send` program.
//!
//! Used only when the session bus cannot be reached at all. A process's
//! command line is readable by every local user (`/proc/<pid>/cmdline`), so
//! whatever is passed to `notify-send` is effectively public on this
//! machine. The caller ([`super::DesktopNotifier`]) therefore hands this
//! type content-free text only ("New message"), whatever the notification
//! preview setting says.

use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use sx_application::ports::Notifier;

use crate::tools::find_tool_in_env;

const APP_NAME: &str = super::APP_NAME;
/// Longer texts are cut; a notification is a hint, not the message.
pub(super) const MAX_TITLE_CHARS: usize = 100;
pub(super) const MAX_TEXT_CHARS: usize = 300;
/// `notify-send` normally ends at once, but hangs for a while when no
/// notification service answers. More than this many at a time are dropped
/// instead of piling up processes.
const MAX_RUNNING: usize = 4;

/// Shows notifications by starting `notify-send`. `notify` returns as soon
/// as the process is started; when the tool is not installed it does nothing.
#[derive(Debug, Clone)]
pub(crate) struct NotifySend {
    tool: Option<PathBuf>,
    running: Arc<AtomicUsize>,
}

impl NotifySend {
    /// Looks for `notify-send` in `PATH` once.
    pub(crate) fn detect() -> Self {
        Self::with_tool(find_tool_in_env("notify-send"))
    }

    /// Uses the given program (`None`: stay silent).
    pub(crate) fn with_tool(tool: Option<PathBuf>) -> Self {
        Self {
            tool,
            running: Arc::new(AtomicUsize::new(0)),
        }
    }

    #[cfg(test)]
    /// Whether notifications can be shown at all.
    pub(crate) fn is_available(&self) -> bool {
        self.tool.is_some()
    }
}

impl Notifier for NotifySend {
    fn notify(&self, title: &str, text: &str) {
        let Some(tool) = &self.tool else { return };
        if self.running.fetch_add(1, Ordering::SeqCst) >= MAX_RUNNING {
            self.running.fetch_sub(1, Ordering::SeqCst);
            return;
        }
        let started = Command::new(tool)
            .args(arguments(title, text))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        let running = self.running.clone();
        match started {
            // Waiting happens elsewhere: the caller is not held up and the
            // finished process does not stay behind as a zombie.
            Ok(mut child) => {
                let waiter = std::thread::Builder::new()
                    .name("notify-wait".to_owned())
                    .spawn(move || {
                        let _ = child.wait();
                        running.fetch_sub(1, Ordering::SeqCst);
                    });
                if waiter.is_err() {
                    self.running.fetch_sub(1, Ordering::SeqCst);
                }
            }
            Err(_) => {
                self.running.fetch_sub(1, Ordering::SeqCst);
            }
        }
    }
}

/// The arguments for `notify-send`. Title and text come after `--`, so a
/// message that starts with `-` is not read as an option.
fn arguments(title: &str, text: &str) -> Vec<String> {
    vec![
        format!("--app-name={APP_NAME}"),
        "--".to_owned(),
        shorten(&single_line(title), MAX_TITLE_CHARS),
        // Many notification services read the body as markup; a message
        // must not be able to format itself or break the display.
        escape_markup(&shorten(text.trim(), MAX_TEXT_CHARS)),
    ]
}

pub(super) fn single_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub(super) fn shorten(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_owned();
    }
    let mut cut: String = text.chars().take(max_chars - 1).collect();
    cut.push('…');
    cut
}

pub(super) fn escape_markup(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::testing::{scratch_dir, script, scripts, wait_for_lines};
    use std::time::{Duration, Instant};

    #[test]
    fn arguments_name_the_app_and_protect_title_and_text() {
        assert_eq!(
            arguments("Alice", "hello"),
            ["--app-name=SimpleX Lite", "--", "Alice", "hello"]
        );
        let args = arguments("--urgency=critical\nBob", " <b>1 & 2</b> ");
        assert_eq!(args[1], "--");
        assert_eq!(args[2], "--urgency=critical Bob");
        assert_eq!(args[3], "&lt;b&gt;1 &amp; 2&lt;/b&gt;");
    }

    #[test]
    fn long_texts_are_cut_on_character_boundaries() {
        let args = arguments(&"я".repeat(500), &"😀".repeat(1000));
        assert_eq!(args[2].chars().count(), MAX_TITLE_CHARS);
        assert_eq!(args[3].chars().count(), MAX_TEXT_CHARS);
        assert!(args[3].ends_with('…'));
    }

    #[test]
    fn without_the_tool_nothing_happens() {
        let notifier = NotifySend::with_tool(None);
        assert!(!notifier.is_available());
        notifier.notify("title", "text");
        // A tool that has gone away since is not an error either.
        NotifySend::with_tool(Some("/nonexistent/notify-send".into())).notify("title", "text");
    }

    /// A stand-in for `notify-send` that records its arguments and then
    /// stays around, like the real one without a service: until the test
    /// creates `release` (or a minute has passed), then it writes `done`.
    /// No timing is measured, so a loaded machine cannot fail the tests.
    fn fake_tool(dir: &std::path::Path) -> PathBuf {
        let calls = dir.join("calls");
        script(
            dir,
            "notify-send",
            &format!(
                "printf '%s\n' \"$@\" >> '{}'
n=0; while [ ! -e '{}' ] && [ $n -lt 1200 ]; do sleep 0.05; n=$((n+1)); done
: > '{}'",
                calls.display(),
                dir.join("release").display(),
                dir.join("done").display()
            ),
        )
    }

    #[test]
    fn starts_the_tool_without_waiting_for_it() {
        let _scripts = scripts();
        let dir = scratch_dir("notifier");
        let notifier = NotifySend::with_tool(Some(fake_tool(&dir)));
        notifier.notify("Alice", "hello");
        assert!(!dir.join("done").exists(), "notify waited for the tool");

        let calls = wait_for_lines(&dir.join("calls"), 4);
        std::fs::write(dir.join("release"), "").unwrap();
        assert_eq!(calls, "--app-name=SimpleX Lite\n--\nAlice\nhello\n");
    }

    #[test]
    fn a_hanging_tool_does_not_pile_up_processes() {
        let _scripts = scripts();
        let dir = scratch_dir("notifier-flood");
        let notifier = NotifySend::with_tool(Some(fake_tool(&dir)));
        for n in 0..20 {
            notifier.notify("flood", &n.to_string());
        }
        assert!(notifier.running.load(Ordering::SeqCst) <= MAX_RUNNING);
        // Later, when the first ones are done, notifications work again.
        std::fs::write(dir.join("release"), "").unwrap();
        let deadline = Instant::now() + Duration::from_secs(60);
        while notifier.running.load(Ordering::SeqCst) > 0 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(notifier.running.load(Ordering::SeqCst), 0);
        let calls = std::fs::read_to_string(dir.join("calls")).unwrap_or_default();
        assert_eq!(
            calls.lines().filter(|line| *line == "flood").count(),
            MAX_RUNNING
        );
    }
}
