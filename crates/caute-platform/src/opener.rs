//! Opening files and links with the system's default program.

use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use caute_application::ports::Opener;
use caute_application::{AppError, Result};
use caute_domain::{classify_link, LinkKind};

use crate::tools::find_tool_in_env;

/// Starts `xdg-open` and does not wait for it.
///
/// Only absolute file paths and web (`http`, `https`) or `mailto:` links are
/// handed over, whatever the caller checked before: `xdg-open` passes any
/// other scheme to whatever program claims it.
#[derive(Debug, Clone)]
pub struct SystemOpener {
    tool: Option<PathBuf>,
    /// When set, files are opened only from inside these folders.
    allowed_folders: Option<Vec<PathBuf>>,
}

impl SystemOpener {
    /// Looks for `xdg-open` in `PATH` once.
    pub fn detect() -> Self {
        Self::with_tool(find_tool_in_env("xdg-open"))
    }

    /// Uses the given program (`None`: every `open` fails with a clear text).
    pub fn with_tool(tool: Option<PathBuf>) -> Self {
        Self { tool, allowed_folders: None }
    }

    /// Opens files only when they are inside one of `folders` (after links in
    /// the path are resolved). Links are not affected.
    pub fn with_allowed_folders(mut self, folders: Vec<PathBuf>) -> Self {
        self.allowed_folders = Some(folders);
        self
    }

    pub fn is_available(&self) -> bool {
        self.tool.is_some()
    }

    /// A target that may be handed to `xdg-open`.
    fn check_target(&self, target: &str) -> Result<()> {
        if target.trim().is_empty() {
            return Err(AppError::NotAllowed("Nothing to open".to_owned()));
        }
        if target.contains('\0') {
            return Err(AppError::NotAllowed(
                "Cannot open a name with a zero byte in it".to_owned(),
            ));
        }
        // `xdg-open` has no working `--` (1.2.1 refuses it as an unknown
        // option), so a target must never start with `-`: an absolute path
        // starts with `/` and a link with its scheme.
        if target.starts_with('/') {
            return self.check_file(Path::new(target));
        }
        match classify_link(target) {
            Ok(LinkKind::Web | LinkKind::Mail) => Ok(()),
            Ok(LinkKind::Simplex) if target.get(..4).is_some_and(|s| s.eq_ignore_ascii_case("http")) => Ok(()),
            Ok(LinkKind::Simplex) => Err(AppError::NotAllowed(
                "SimpleX links are opened in this program, not by the system".to_owned(),
            )),
            Err(refusal) => Err(AppError::NotAllowed(refusal.0)),
        }
    }

    fn check_file(&self, path: &Path) -> Result<()> {
        let Some(folders) = &self.allowed_folders else {
            return Ok(());
        };
        let outside = || {
            AppError::NotAllowed(format!(
                "Cannot open \"{}\": it is not in this program's files",
                path.display()
            ))
        };
        let real = path.canonicalize().map_err(|_| outside())?;
        let inside = folders
            .iter()
            .filter_map(|folder| folder.canonicalize().ok())
            .any(|folder| real.starts_with(folder));
        if inside {
            Ok(())
        } else {
            Err(outside())
        }
    }
}

impl Opener for SystemOpener {
    fn open(&self, target: &str) -> Result<()> {
        self.check_target(target)?;
        let Some(tool) = &self.tool else {
            return Err(AppError::Unsupported(
                "Opening files (xdg-open is not installed)".to_owned(),
            ));
        };
        let mut child = Command::new(tool)
            .arg(target)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            // Its own process group: Ctrl+C in the terminal of the TUI must
            // not close the viewer, and its output never reaches our screen.
            .process_group(0)
            .spawn()
            .map_err(|error| AppError::Io(format!("Cannot start {}: {error}", tool.display())))?;
        // `xdg-open` may live as long as the program it started. It is waited
        // for on the side so that it does not stay behind as a zombie; if no
        // thread can be made, the child is simply left to the system.
        let _ = std::thread::Builder::new()
            .name("open-wait".to_owned())
            .spawn(move || {
                let _ = child.wait();
            });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::testing::{scratch_dir, script, scripts, wait_for_lines};

    #[test]
    fn refuses_targets_that_look_like_options() {
        let opener = SystemOpener::with_tool(Some("/bin/true".into()));
        for target in ["-x", "--help", "", "   ", "a\0b", "/a\0b"] {
            assert!(
                matches!(opener.open(target), Err(AppError::NotAllowed(_))),
                "{target:?}"
            );
        }
    }

    #[test]
    fn opens_only_absolute_paths_and_web_or_mail_links() {
        let opener = SystemOpener::with_tool(Some("/bin/true".into()));
        for target in ["/tmp/a file.txt", "https://example.com/x", "HTTP://example.com", "mailto:a@b.c", "https://simplex.chat/contact#/x"] {
            assert_eq!(opener.open(target), Ok(()), "{target}");
        }
        for target in ["file:///etc/passwd", "smb://host/share", "javascript:alert(1)", "steam://run/1", "simplex:/contact#x", "relative/file", "./-x", "example.com", "https://"] {
            assert!(
                matches!(opener.open(target), Err(AppError::NotAllowed(_))),
                "{target:?}"
            );
        }
    }

    #[test]
    fn files_outside_the_allowed_folders_are_refused() {
        let dir = scratch_dir("opener-folders");
        let inside = dir.join("files");
        std::fs::create_dir_all(&inside).unwrap();
        std::fs::write(inside.join("a.txt"), "a").unwrap();
        std::fs::write(dir.join("b.txt"), "b").unwrap();
        std::os::unix::fs::symlink(dir.join("b.txt"), inside.join("link.txt")).unwrap();
        let opener = SystemOpener::with_tool(Some("/bin/true".into())).with_allowed_folders(vec![inside.clone()]);
        assert_eq!(opener.open(&inside.join("a.txt").to_string_lossy()), Ok(()));
        for target in [dir.join("b.txt"), inside.join("link.txt"), inside.join("../b.txt"), inside.join("absent")] {
            assert!(
                matches!(opener.open(&target.to_string_lossy()), Err(AppError::NotAllowed(_))),
                "{target:?}"
            );
        }
        assert_eq!(opener.open("https://example.com"), Ok(()));
    }

    #[test]
    fn says_so_when_the_tool_is_missing() {
        let opener = SystemOpener::with_tool(None);
        assert!(!opener.is_available());
        let error = opener.open("/tmp/file.txt").unwrap_err();
        assert_eq!(
            error.to_string(),
            "Opening files (xdg-open is not installed) is not supported"
        );
        // A tool that cannot be started is an error too, not a silent success.
        let gone = SystemOpener::with_tool(Some("/nonexistent/xdg-open".into()));
        assert!(matches!(gone.open("/tmp/file.txt"), Err(AppError::Io(_))));
    }

    #[test]
    fn passes_the_target_as_one_argument_and_does_not_wait() {
        let _scripts = scripts();
        let dir = scratch_dir("opener");
        let call = dir.join("call");
        let release = dir.join("release");
        let done = dir.join("done");
        // The stand-in blocks until the test creates `release` (or a minute
        // has passed) and only then writes `done`: no `done` after `open`
        // returned proves it did not wait, however slow the machine.
        let tool = script(
            &dir,
            "xdg-open",
            &format!(
                "printf '%s\n' \"$#\" \"$1\" > '{}'
n=0; while [ ! -e '{}' ] && [ $n -lt 1200 ]; do sleep 0.05; n=$((n+1)); done
: > '{}'",
                call.display(),
                release.display(),
                done.display()
            ),
        );

        SystemOpener::with_tool(Some(tool))
            .open("/some dir/a file; rm -rf $HOME.txt")
            .unwrap();
        assert!(!done.exists(), "open waited for the tool");
        let call = wait_for_lines(&call, 2);
        std::fs::write(&release, "").unwrap();
        assert_eq!(call, "1\n/some dir/a file; rm -rf $HOME.txt\n");
    }
}
