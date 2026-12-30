//! The clipboard for the terminal front end: through the usual command line
//! tools, or through the terminal itself (OSC 52). The GUI brings its own.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use caute_application::ports::Clipboard;
use caute_application::{AppError, Result};

use crate::base64;
use crate::tools::{find_tool, process_env};

/// A clipboard helper gets this long; a healthy one needs milliseconds.
const TOOL_TIMEOUT: Duration = Duration::from_secs(3);

/// Which program reaches the clipboard.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClipboardTool {
    /// `wl-copy` and `wl-paste` (Wayland).
    WlClipboard { copy: PathBuf, paste: PathBuf },
    /// `xclip` (X11).
    Xclip(PathBuf),
    /// `xsel` (X11).
    Xsel(PathBuf),
}

impl ClipboardTool {
    /// Picks the tool for the session: on Wayland (`WAYLAND_DISPLAY` set)
    /// `wl-copy`/`wl-paste`; with an X server (`DISPLAY` set, which includes
    /// XWayland) `xclip`, then `xsel`. `find` says where a program is.
    pub fn choose(
        env: &dyn Fn(&str) -> Option<String>,
        find: &dyn Fn(&str) -> Option<PathBuf>,
    ) -> Option<Self> {
        let is_set = |name: &str| env(name).is_some_and(|value| !value.is_empty());
        if is_set("WAYLAND_DISPLAY") {
            if let (Some(copy), Some(paste)) = (find("wl-copy"), find("wl-paste")) {
                return Some(Self::WlClipboard { copy, paste });
            }
        }
        if is_set("DISPLAY") {
            return find("xclip")
                .map(Self::Xclip)
                .or_else(|| find("xsel").map(Self::Xsel));
        }
        None
    }

    fn copy_command(&self) -> Command {
        match self {
            Self::WlClipboard { copy, .. } => Command::new(copy),
            Self::Xclip(tool) => with_args(tool, &["-selection", "clipboard", "-in"]),
            Self::Xsel(tool) => with_args(tool, &["--clipboard", "--input"]),
        }
    }

    fn paste_command(&self) -> Command {
        match self {
            Self::WlClipboard { paste, .. } => with_args(paste, &["--no-newline"]),
            Self::Xclip(tool) => with_args(tool, &["-selection", "clipboard", "-out"]),
            Self::Xsel(tool) => with_args(tool, &["--clipboard", "--output"]),
        }
    }
}

fn with_args(tool: &Path, args: &[&str]) -> Command {
    let mut command = Command::new(tool);
    command.args(args);
    command
}

/// Copies and pastes by running a clipboard program.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandClipboard {
    tool: ClipboardTool,
}

impl CommandClipboard {
    /// Looks at this session and at `PATH`; `None` when no tool fits (use
    /// [`Osc52Clipboard`] then).
    pub fn detect() -> Option<Self> {
        let path_var = process_env("PATH").unwrap_or_default();
        ClipboardTool::choose(&process_env, &|name| find_tool(name, &path_var)).map(Self::new)
    }

    pub fn new(tool: ClipboardTool) -> Self {
        Self { tool }
    }

    pub fn tool(&self) -> &ClipboardTool {
        &self.tool
    }
}

impl Clipboard for CommandClipboard {
    fn copy(&self, text: &str) -> Result<()> {
        let failed = |why: String| AppError::Io(format!("Cannot copy to the clipboard: {why}"));
        // The X11 tools stay in the background to serve the clipboard and
        // keep their output open; with a pipe there we would wait for ever.
        let mut child = self
            .tool
            .copy_command()
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|error| failed(error.to_string()))?;
        let written = match child.stdin.take() {
            // Dropping the pipe at the end of this arm tells the tool the text is complete.
            Some(mut stdin) => stdin.write_all(text.as_bytes()),
            None => Ok(()),
        };
        let finished = wait_with_timeout(&mut child, TOOL_TIMEOUT);
        written.map_err(|error| failed(error.to_string()))?;
        match finished {
            Some(true) => Ok(()),
            Some(false) => Err(failed("the clipboard program reported an error".to_owned())),
            None => Err(failed("the clipboard program did not answer".to_owned())),
        }
    }

    fn paste(&self) -> Option<String> {
        let mut child = self
            .tool
            .paste_command()
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let mut stdout = child.stdout.take()?;
        // Read on the side, so that a tool that hangs can be given up on.
        let reader = std::thread::Builder::new()
            .name("clipboard-read".to_owned())
            .spawn(move || {
                let mut bytes = Vec::new();
                stdout.read_to_end(&mut bytes).map(|_| bytes)
            });
        let finished = wait_with_timeout(&mut child, TOOL_TIMEOUT);
        let bytes = reader.ok()?.join().ok()?.ok()?;
        // An empty clipboard makes the tools fail; that is "nothing to paste".
        (finished == Some(true)).then(|| String::from_utf8_lossy(&bytes).into_owned())
    }
}

/// Waits for the process: `Some(success)` when it ended in time, `None` when
/// it had to be stopped.
fn wait_with_timeout(child: &mut Child, timeout: Duration) -> Option<bool> {
    let deadline = Instant::now() + timeout;
    let mut pause = Duration::from_millis(1);
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Some(status.success()),
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(pause);
                pause = (pause * 2).min(Duration::from_millis(50));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

/// Copies by asking the terminal (escape sequence OSC 52). Works over SSH and
/// needs no program, but only where the terminal allows it, and it cannot
/// paste: terminals do not hand the clipboard back, for good reason.
#[derive(Debug)]
pub struct Osc52Clipboard<W: Write + Send> {
    out: Mutex<W>,
}

impl<W: Write + Send> Osc52Clipboard<W> {
    /// `out` is where the terminal reads from, usually standard output.
    pub fn new(out: W) -> Self {
        Self {
            out: Mutex::new(out),
        }
    }

    /// Gives the writer back.
    pub fn into_inner(self) -> W {
        self.out
            .into_inner()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

impl<W: Write + Send> Clipboard for Osc52Clipboard<W> {
    fn copy(&self, text: &str) -> Result<()> {
        // `c` is the clipboard selection; BEL ends the sequence. Written in
        // one call so that other output cannot land in the middle.
        let sequence = format!("\x1b]52;c;{}\x07", base64::encode(text.as_bytes()));
        let mut out = self
            .out
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        out.write_all(sequence.as_bytes())
            .and_then(|()| out.flush())
            .map_err(|error| AppError::Io(format!("Cannot copy to the clipboard: {error}")))
    }

    fn paste(&self) -> Option<String> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::testing::{scratch_dir, script, scripts};

    fn env<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
        move |name| {
            pairs
                .iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| (*value).to_owned())
        }
    }

    fn installed<'a>(names: &'a [&'a str]) -> impl Fn(&str) -> Option<PathBuf> + 'a {
        move |name| {
            names
                .contains(&name)
                .then(|| PathBuf::from(format!("/usr/bin/{name}")))
        }
    }

    #[test]
    fn wayland_tools_are_used_on_wayland() {
        let session = [("WAYLAND_DISPLAY", "wayland-0"), ("DISPLAY", ":0")];
        let all = ["wl-copy", "wl-paste", "xclip", "xsel"];
        assert_eq!(
            ClipboardTool::choose(&env(&session), &installed(&all)),
            Some(ClipboardTool::WlClipboard {
                copy: "/usr/bin/wl-copy".into(),
                paste: "/usr/bin/wl-paste".into()
            })
        );
        // Without them XWayland still gives a clipboard.
        assert_eq!(
            ClipboardTool::choose(&env(&session), &installed(&["wl-copy", "xsel"])),
            Some(ClipboardTool::Xsel("/usr/bin/xsel".into()))
        );
    }

    #[test]
    fn x11_prefers_xclip_then_xsel() {
        let session = [("DISPLAY", ":0"), ("WAYLAND_DISPLAY", "")];
        let all = ["wl-copy", "wl-paste", "xclip", "xsel"];
        assert_eq!(
            ClipboardTool::choose(&env(&session), &installed(&all)),
            Some(ClipboardTool::Xclip("/usr/bin/xclip".into()))
        );
        assert_eq!(
            ClipboardTool::choose(&env(&session), &installed(&["xsel"])),
            Some(ClipboardTool::Xsel("/usr/bin/xsel".into()))
        );
        assert_eq!(ClipboardTool::choose(&env(&session), &installed(&[])), None);
    }

    #[test]
    fn no_display_means_no_tool() {
        let all = ["wl-copy", "wl-paste", "xclip", "xsel"];
        assert_eq!(ClipboardTool::choose(&env(&[]), &installed(&all)), None);
    }

    #[test]
    fn commands_address_the_clipboard_selection() {
        let args = |command: Command| -> Vec<String> {
            command
                .get_args()
                .map(|arg| arg.to_string_lossy().into_owned())
                .collect()
        };
        let xclip = ClipboardTool::Xclip("xclip".into());
        assert_eq!(
            args(xclip.copy_command()),
            ["-selection", "clipboard", "-in"]
        );
        assert_eq!(
            args(xclip.paste_command()),
            ["-selection", "clipboard", "-out"]
        );
        let xsel = ClipboardTool::Xsel("xsel".into());
        assert_eq!(args(xsel.copy_command()), ["--clipboard", "--input"]);
        assert_eq!(args(xsel.paste_command()), ["--clipboard", "--output"]);
        let wayland = ClipboardTool::WlClipboard {
            copy: "wl-copy".into(),
            paste: "wl-paste".into(),
        };
        assert!(args(wayland.copy_command()).is_empty());
        assert_eq!(args(wayland.paste_command()), ["--no-newline"]);
    }

    /// A pretend clipboard kept in a file, so the real one is not touched.
    fn file_clipboard(dir: &Path) -> CommandClipboard {
        let store = dir.join("store");
        let copy = script(dir, "wl-copy", &format!("cat > '{}'", store.display()));
        let paste = script(dir, "wl-paste", &format!("cat '{}'", store.display()));
        CommandClipboard::new(ClipboardTool::WlClipboard { copy, paste })
    }

    #[test]
    fn text_goes_through_the_tools_unchanged() {
        let _scripts = scripts();
        let dir = scratch_dir("clipboard");
        let clipboard = file_clipboard(&dir);
        // Nothing copied yet: the paste tool fails.
        assert_eq!(clipboard.paste(), None);

        let text = "первая строка\n-n second line 😀\n";
        clipboard.copy(text).unwrap();
        assert_eq!(clipboard.paste().as_deref(), Some(text));

        let large = "x".repeat(300_000);
        clipboard.copy(&large).unwrap();
        assert_eq!(clipboard.paste(), Some(large));
    }

    #[test]
    fn failures_are_reported_not_hidden() {
        let _scripts = scripts();
        let dir = scratch_dir("clipboard-fail");
        let failing = script(&dir, "xclip", "cat > /dev/null; exit 1");
        let clipboard = CommandClipboard::new(ClipboardTool::Xclip(failing));
        assert!(matches!(clipboard.copy("text"), Err(AppError::Io(_))));
        assert_eq!(clipboard.paste(), None);

        let missing = CommandClipboard::new(ClipboardTool::Xsel(dir.join("absent")));
        assert!(matches!(missing.copy("text"), Err(AppError::Io(_))));
        assert_eq!(missing.paste(), None);
    }

    #[test]
    fn a_hanging_tool_is_given_up_on() {
        let _scripts = scripts();
        let dir = scratch_dir("clipboard-hang");
        let hanging = script(&dir, "tool", "exec sleep 30");
        let mut child = Command::new(hanging).stdout(Stdio::null()).spawn().unwrap();
        let before = Instant::now();
        assert_eq!(
            wait_with_timeout(&mut child, Duration::from_millis(100)),
            None
        );
        // Well below the 30 s the tool would take: it was given up on.
        assert!(before.elapsed() < Duration::from_secs(25));
    }

    #[test]
    fn osc52_writes_the_escape_sequence() {
        let clipboard = Osc52Clipboard::new(Vec::new());
        clipboard.copy("hello").unwrap();
        assert_eq!(clipboard.paste(), None);
        assert_eq!(clipboard.into_inner(), b"\x1b]52;c;aGVsbG8=\x07");

        let unicode = Osc52Clipboard::new(Vec::new());
        unicode.copy("Жук 😀").unwrap();
        let written = String::from_utf8(unicode.into_inner()).unwrap();
        let payload = written
            .strip_prefix("\x1b]52;c;")
            .and_then(|rest| rest.strip_suffix('\x07'))
            .unwrap();
        assert_eq!(base64::decode(payload).unwrap(), "Жук 😀".as_bytes());
    }

    #[test]
    fn osc52_reports_a_writer_that_fails() {
        struct Broken;
        impl Write for Broken {
            fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
                Err(std::io::Error::other("closed"))
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let clipboard = Osc52Clipboard::new(Broken);
        assert!(matches!(clipboard.copy("x"), Err(AppError::Io(_))));
    }
}
