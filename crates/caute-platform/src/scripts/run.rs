//! Running a script: the text in, the new text out, within limits.
//!
//! The file is started directly, never through a shell, without arguments
//! (other users can see those), in the scripts folder, with this program's
//! environment as it is. It leads a process group of its own, and stopping
//! it (a cancel, the time limit, too much output) ends the whole group.
//!
//! One thread per run looks after it, sleeping on a channel that the
//! helpers report to: one writes the text, two read, one waits for the end.
//! They cannot block one another, so no size of text and no order of
//! reading and writing in the script can bring the run to a stop. When the
//! script ended but something it left behind still holds its output, the
//! run ends a moment later with what was printed; what a finished script
//! left running (a clipboard tool, say) is its own affair and lives on.

use std::ffi::OsStr;
use std::fs::File;
use std::io::{self, ErrorKind, Read, Write};
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::thread;
use std::time::{Duration, Instant};

use caute_application::ports::{RunningScript, ScriptDone, ScriptEnd, ScriptLimits, ScriptRunner};

use super::{runnable, ProcessCalls};

/// How long the output of a script that has ended is waited for when
/// something else still holds it open.
const LEFT_OPEN: Duration = Duration::from_millis(300);
/// How long a killed script may take to go before the run is reported all
/// the same (a process stuck in the kernel cannot be helped).
const DYING: Duration = Duration::from_secs(1);
/// `O_NONBLOCK`, for a second handle on a pipe; the first is not affected.
const NON_BLOCKING: i32 = 0o4000;
/// The helper threads do next to nothing.
const STACK: usize = 128 * 1024;

/// Runs the scripts of one folder as processes.
#[derive(Debug, Clone)]
pub struct ScriptProcesses {
    folder: PathBuf,
    calls: ProcessCalls,
}

impl ScriptProcesses {
    pub fn new(folder: PathBuf, calls: ProcessCalls) -> Self {
        Self { folder, calls }
    }
}

impl ScriptRunner for ScriptProcesses {
    fn start(&self, file: &OsStr, text: String, limits: ScriptLimits, done: ScriptDone) -> Box<dyn RunningScript> {
        let run = Run { state: Arc::default(), kill_group: self.calls.kill_group };
        let (mine, this, file) = (run.clone(), self.clone(), file.to_owned());
        // Without a thread (the system has none left) the run stays without
        // an end until the user cancels it; there is nobody to report it.
        let _ = spawn("script", move || mine.look_after(&this, &file, text, limits, done));
        Box::new(run)
    }
}

fn spawn(name: &str, body: impl FnOnce() + Send + 'static) -> io::Result<()> {
    thread::Builder::new().name(name.to_owned()).stack_size(STACK).spawn(body).map(drop)
}

/// What a cancel and the thread of the run share.
#[derive(Debug, Default)]
struct State {
    /// The script, from its start until it is waited for: exactly as long
    /// as its process id cannot mean another process.
    pid: Option<u32>,
    cancelled: bool,
}

#[derive(Debug, Clone)]
struct Run {
    state: Arc<Mutex<State>>,
    kill_group: fn(u32) -> io::Result<()>,
}

impl RunningScript for Run {
    fn cancel(&self) {
        self.state().cancelled = true;
        self.kill();
    }
}

/// What the helper threads report.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum News {
    /// The script itself has ended.
    Ended,
    /// Its output, or its errors, were closed by everyone.
    OutputClosed,
    ErrorsClosed,
    TooMuch,
}

impl Run {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Ends the script and its whole group, if it is there.
    fn kill(&self) {
        let state = self.state();
        if let Some(pid) = state.pid {
            // It can only fail for a group that is gone.
            let _ = (self.kill_group)(pid);
        }
    }

    /// The body of the run's thread.
    fn look_after(&self, scripts: &ScriptProcesses, file: &OsStr, text: String, limits: ScriptLimits, done: ScriptDone) {
        let started = runnable(&scripts.folder, file, (scripts.calls.own_uid)()).and_then(|path| self.spawn(&path, &scripts.folder));
        let mut child = match started {
            Ok(Some(child)) => child,
            Ok(None) => return done(ScriptEnd::Cancelled),
            Err(why) => return done(ScriptEnd::NotStarted(why)),
        };
        let (news, told) = mpsc::channel();
        let pipes = match Pipes::connect(&mut child, text, limits, &news, scripts.calls.wait_exited) {
            Ok(pipes) => pipes,
            Err(error) => {
                self.kill();
                self.reap(&mut child);
                return done(ScriptEnd::NotStarted(error.to_string()));
            }
        };
        let mut open = Open { output: true, errors: true };
        let stopped = self.wait(&told, limits.time, &mut open);
        if stopped.is_some() && !Self::gone(&told) {
            // Reported now; the thread stays until the process can go.
            done(stopped.unwrap_or(ScriptEnd::Cancelled));
            pipes.close(open);
            while told.recv().is_ok_and(|news| news != News::Ended) {}
            self.reap(&mut child);
            return;
        }
        let status = self.reap(&mut child);
        let late = if stopped.is_none() { open.drain(&told, status) } else { None };
        let (output, errors) = pipes.close(open);
        let end = match stopped.or(late) {
            _ if self.state().cancelled => ScriptEnd::Cancelled,
            Some(end) => end,
            None => ScriptEnd::Exited { code: status.and_then(|status| status.code()), output, errors },
        };
        done(end);
    }

    /// Starts the script; `None` when it was cancelled before it could.
    fn spawn(&self, path: &Path, folder: &Path) -> Result<Option<Child>, String> {
        let mut command = Command::new(path);
        command.current_dir(folder).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).process_group(0);
        let mut tries = 20;
        loop {
            // Held over the start, so a cancel finds the script or prevents it.
            let mut state = self.state();
            if state.cancelled {
                return Ok(None);
            }
            match command.spawn() {
                Ok(child) => {
                    state.pid = Some(child.id());
                    return Ok(Some(child));
                }
                // An editor, or another process just being started, still
                // has the file open for writing.
                Err(error) if error.kind() == ErrorKind::ExecutableFileBusy && tries > 0 => {
                    tries -= 1;
                    drop(state);
                    thread::sleep(Duration::from_millis(25));
                }
                Err(error) => return Err(why_not_started(path, &error)),
            }
        }
    }

    /// Waits for the script's end, or stops it: says why, when it was stopped.
    fn wait(&self, told: &Receiver<News>, time: Duration, open: &mut Open) -> Option<ScriptEnd> {
        let deadline = Instant::now() + time;
        loop {
            let stopped = match told.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                Ok(News::Ended) => return None,
                Ok(News::TooMuch) => ScriptEnd::TooMuchOutput,
                Ok(news) => {
                    open.note(news);
                    continue;
                }
                Err(RecvTimeoutError::Timeout) => ScriptEnd::TimedOut,
                // Cannot happen before the end was told.
                Err(RecvTimeoutError::Disconnected) => return None,
            };
            self.kill();
            return Some(stopped);
        }
    }

    /// Whether a script that was killed is gone.
    fn gone(told: &Receiver<News>) -> bool {
        let deadline = Instant::now() + DYING;
        loop {
            match told.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                Ok(News::Ended) => return true,
                Ok(_) => {}
                Err(_) => return false,
            }
        }
    }

    /// Takes the ended script off the system's list; from here on its
    /// process id is nobody's.
    fn reap(&self, child: &mut Child) -> Option<ExitStatus> {
        let mut state = self.state();
        state.pid = None;
        child.wait().ok()
    }
}

fn why_not_started(path: &Path, error: &io::Error) -> String {
    // `ENOEXEC`: neither a program nor a file with a `#!` line.
    const NO_PROGRAM: i32 = 8;
    match error.kind() {
        _ if error.raw_os_error() == Some(NO_PROGRAM) => "its first line must name the program that runs it, like #!/bin/sh".to_owned(),
        ErrorKind::NotFound if path.exists() => "the program named in its first line is not installed".to_owned(),
        _ => error.to_string(),
    }
}

/// Which of the script's two outputs somebody still holds open.
#[derive(Debug, Clone, Copy)]
struct Open {
    output: bool,
    errors: bool,
}

impl Open {
    fn note(&mut self, news: News) {
        match news {
            News::OutputClosed => self.output = false,
            News::ErrorsClosed => self.errors = false,
            News::Ended | News::TooMuch => {}
        }
    }

    /// Lets the readers finish after the script's end, for a moment when
    /// something else keeps the pipes open. The errors only matter when it
    /// failed.
    fn drain(&mut self, told: &Receiver<News>, status: Option<ExitStatus>) -> Option<ScriptEnd> {
        let failed = !status.is_some_and(|status| status.success());
        let deadline = Instant::now() + LEFT_OPEN;
        while self.output || (failed && self.errors) {
            match told.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                Ok(News::TooMuch) => return Some(ScriptEnd::TooMuchOutput),
                Ok(news) => self.note(news),
                Err(_) => break,
            }
        }
        None
    }
}

/// One output of the script and the thread that reads it.
#[derive(Debug)]
struct Reading {
    pipe: Weak<File>,
    text: Arc<Mutex<Vec<u8>>>,
}

/// This side of the script's three pipes, each served by a thread that
/// alone keeps it open.
#[derive(Debug)]
struct Pipes {
    input: Weak<File>,
    output: Reading,
    errors: Reading,
    /// The readers are to end at the next thing they get.
    enough: Arc<AtomicBool>,
}

fn pipe_file(end: Option<impl Into<OwnedFd>>) -> io::Result<Arc<File>> {
    end.map(|end| Arc::new(File::from(end.into()))).ok_or_else(|| io::Error::other("a pipe is missing"))
}

impl Pipes {
    fn connect(child: &mut Child, text: String, limits: ScriptLimits, news: &Sender<News>, wait_exited: fn(u32) -> io::Result<()>) -> io::Result<Self> {
        let (input, output, errors) = (pipe_file(child.stdin.take())?, pipe_file(child.stdout.take())?, pipe_file(child.stderr.take())?);
        let enough = Arc::new(AtomicBool::new(false));
        let read = |pipe: Arc<File>, limit: usize, closed: News, over: Option<News>| -> io::Result<Reading> {
            let reading = Reading { pipe: Arc::downgrade(&pipe), text: Arc::default() };
            let (text, enough, news) = (Arc::clone(&reading.text), Arc::clone(&enough), news.clone());
            spawn("script-read", move || {
                let end = read_all(&pipe, &text, limit, &enough, over);
                drop(pipe);
                let _ = news.send(end.unwrap_or(closed));
            })?;
            Ok(reading)
        };
        // More errors than are kept are read and dropped: a talkative script is not at fault.
        let errors = read(errors, limits.errors, News::ErrorsClosed, None)?;
        let output = read(output, limits.output, News::OutputClosed, Some(News::TooMuch))?;
        let pipes = Self { input: Arc::downgrade(&input), output, errors, enough };
        spawn("script-write", move || {
            // A script need not read its input: a broken pipe is no failure.
            let _ = (&*input).write_all(text.as_bytes());
        })?;
        let (pid, news) = (child.id(), news.clone());
        spawn("script-wait", move || {
            let _ = wait_exited(pid);
            let _ = news.send(News::Ended);
        })?;
        Ok(pipes)
    }

    /// Takes what was read and lets go of the pipes: a thread still blocked
    /// on one, because something the script left behind holds the other end,
    /// is woken through a second handle on the same pipe.
    fn close(self, open: Open) -> (Vec<u8>, Vec<u8>) {
        self.enough.store(true, Ordering::Release);
        for (reading, open) in [(&self.output, open.output), (&self.errors, open.errors)] {
            if let Some(pipe) = reading.pipe.upgrade().filter(|_| open) {
                // The reader waits for a byte: it gets one and sees that it is
                // enough. Without blocking: in a full pipe there is no room,
                // and then the reader has something to read anyway.
                let _ = same_pipe(&pipe, File::options().write(true).custom_flags(NON_BLOCKING)).and_then(|mut other| other.write_all(&[0]));
            }
        }
        if let Some(pipe) = self.input.upgrade() {
            // The writer waits for room: the rest of the text is read here.
            let other = same_pipe(&pipe, File::options().read(true));
            drop(pipe);
            let _ = other.and_then(|mut other| io::copy(&mut other, &mut io::sink()));
        }
        let take = |reading: &Reading| std::mem::take(&mut *reading.text.lock().unwrap_or_else(|p| p.into_inner()));
        (take(&self.output), take(&self.errors))
    }
}

/// The other end of a pipe, by way of its place in this process.
fn same_pipe(pipe: &File, how: &std::fs::OpenOptions) -> io::Result<File> {
    how.open(format!("/proc/self/fd/{}", pipe.as_raw_fd()))
}

/// Reads until the pipe is closed or it is `enough`. Past `limit` it stops
/// with `over`, or without one goes on and drops the rest.
fn read_all(mut pipe: &File, text: &Mutex<Vec<u8>>, limit: usize, enough: &AtomicBool, over: Option<News>) -> Option<News> {
    let mut buffer = [0; 8192];
    loop {
        let length = match pipe.read(&mut buffer) {
            Ok(0) => return None,
            Ok(length) => length,
            Err(error) if error.kind() == ErrorKind::Interrupted => continue,
            Err(_) => return None,
        };
        if enough.load(Ordering::Acquire) {
            return None;
        }
        let mut text = text.lock().unwrap_or_else(|p| p.into_inner());
        let room = limit - text.len();
        text.extend_from_slice(&buffer[..length.min(room)]);
        if length > room && over.is_some() {
            return over;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::super::tests::{folder, CALLS};
    use super::*;
    use crate::tools::testing::{scripts, wait_for_lines};

    const LIMITS: ScriptLimits = ScriptLimits { time: Duration::from_secs(60), output: 256 * 1024, errors: 4096 };

    fn write(dir: &Path, name: &str, text: &str) {
        std::fs::write(dir.join(name), text).unwrap();
        std::fs::set_permissions(dir.join(name), std::fs::Permissions::from_mode(0o700)).unwrap();
    }

    fn start(dir: &Path, name: &str, text: &str, limits: ScriptLimits) -> (Box<dyn RunningScript>, Receiver<ScriptEnd>) {
        let (sender, ends) = mpsc::channel();
        let script = ScriptProcesses::new(dir.to_owned(), CALLS).start(
            OsStr::new(name),
            text.to_owned(),
            limits,
            Box::new(move |end| sender.send(end).unwrap()),
        );
        (script, ends)
    }

    fn wait(ends: &Receiver<ScriptEnd>) -> ScriptEnd {
        ends.recv_timeout(Duration::from_secs(120)).expect("the run ends")
    }

    /// Runs `body` as a shell script on `text`.
    fn sh(test: &str, body: &str, text: &str, limits: ScriptLimits) -> ScriptEnd {
        let _scripts = scripts();
        let dir = folder(test);
        write(&dir, "it", &format!("#!/bin/sh\n{body}\n"));
        wait(&start(&dir, "it", text, limits).1)
    }

    fn printed(output: impl AsRef<[u8]>) -> ScriptEnd {
        ScriptEnd::Exited { code: Some(0), output: output.as_ref().to_vec(), errors: Vec::new() }
    }

    /// Whether a process runs (one that ended and was not waited for does not count).
    fn runs(pid: &str) -> bool {
        let stat = std::fs::read_to_string(format!("/proc/{}/stat", pid.trim())).unwrap_or_default();
        stat.rsplit(") ").next().and_then(|rest| rest.chars().next()).is_some_and(|state| !matches!(state, 'Z' | 'X'))
    }

    fn exists(pid: &str) -> bool {
        Path::new("/proc").join(pid.trim()).exists()
    }

    fn assert_goes(pid: &str) {
        let deadline = Instant::now() + Duration::from_secs(60);
        while runs(pid) {
            assert!(Instant::now() < deadline, "process {pid} was left running");
            thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn the_text_goes_in_and_the_output_comes_back() {
        assert_eq!(sh("run-upper", "tr a-z A-Z", "hello\nyou", LIMITS), printed("HELLO\nYOU"));
        assert_eq!(sh("run-utf8", "cat", "Привет, 🦀", LIMITS), printed("Привет, 🦀"));
    }

    #[test]
    fn a_script_is_told_nothing_but_the_text_and_runs_in_its_folder() {
        let _scripts = scripts();
        let dir = folder("run-told");
        write(&dir, "it", "#!/bin/sh\necho \"$#\"; pwd -P; env -0\n");
        let ScriptEnd::Exited { code: Some(0), output, .. } = wait(&start(&dir, "it", "secret text", LIMITS).1) else { panic!("failed") };
        let output = String::from_utf8(output).unwrap();
        assert!(!output.contains("secret"));
        let mut lines = output.splitn(3, '\n');
        assert_eq!(lines.next(), Some("0"), "no arguments");
        assert_eq!(lines.next(), Some(dir.canonicalize().unwrap().to_str().unwrap()));
        // Only what this process has, and what the shell sets itself.
        for variable in lines.next().unwrap().split_terminator('\0') {
            let name = variable.split('=').next().unwrap();
            assert!(std::env::var_os(name).is_some() || ["PWD", "OLDPWD", "SHLVL", "_"].contains(&name), "{name} was added");
        }
    }

    /// The examples of the manual, with the tools of this system.
    #[test]
    fn the_examples_do_what_they_say() {
        let _scripts = scripts();
        let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/examples/scripts");
        // Copied as the manual says: a checkout may be open to a group.
        let dir = folder("examples");
        for (name, text, expected) in [
            ("fix-typos", "teh  wrold , caffè", "the world, caffè\n"),
            ("upper", "one\ntwo", "ONE\nTWO\n"),
            ("reflow", "a\nb\n\nc", "a b\n\nc\n"),
        ] {
            write(&dir, name, &std::fs::read_to_string(examples.join(name)).unwrap());
            let (_running, ends) = start(&dir, name, text, ScriptLimits::default());
            let output = match wait(&ends) {
                ScriptEnd::Exited { code: Some(0), output, .. } => output,
                other => panic!("{name}: {other:?}"),
            };
            // sed adds no newline where there was none.
            assert_eq!(String::from_utf8(output).unwrap().trim_end(), expected.trim_end(), "{name}");
        }
    }

    #[test]
    fn a_failure_brings_its_code_and_its_errors() {
        let end = sh("run-fails", "echo half; echo 'no word list' >&2; exit 3", "x", LIMITS);
        assert_eq!(end, ScriptEnd::Exited { code: Some(3), output: b"half\n".to_vec(), errors: b"no word list\n".to_vec() });
        let end = sh("run-signal", "kill -9 $$", "x", LIMITS);
        assert_eq!(end, ScriptEnd::Exited { code: None, output: Vec::new(), errors: Vec::new() });
    }

    #[test]
    fn a_large_text_goes_through_a_script_that_writes_while_it_reads() {
        // Far more than a pipe holds, both ways, and as much noise beside it.
        let text = "0123456789abcde\n".repeat(200_000 / 16);
        let end = sh("run-large", "head -c 300000 /dev/zero >&2; cat; cat >/dev/null", &text, LIMITS);
        let ScriptEnd::Exited { code: Some(0), output, errors } = end else { panic!("{end:?}") };
        assert!(output == text.as_bytes());
        assert_eq!(errors.len(), LIMITS.errors, "the rest of the noise is dropped");
    }

    #[test]
    fn a_script_need_not_read_the_text() {
        let text = "x".repeat(1_000_000);
        assert_eq!(sh("run-deaf", "echo done", &text, LIMITS), printed("done\n"));
        assert_eq!(sh("run-closes", "exec 0<&-; echo done", &text, LIMITS), printed("done\n"));
    }

    #[test]
    fn output_that_is_no_text_is_handed_on_as_it_is() {
        assert_eq!(sh("run-binary", "printf '\\377\\000a'", "x", LIMITS), printed(b"\xff\0a"));
    }

    #[test]
    fn too_much_output_ends_the_script() {
        let _scripts = scripts();
        let dir = folder("run-huge");
        let pid = dir.join("pid");
        write(&dir, "it", "#!/bin/sh\necho $$ > pid\nexec yes\n");
        assert_eq!(wait(&start(&dir, "it", "x", LIMITS).1), ScriptEnd::TooMuchOutput);
        assert!(!exists(&std::fs::read_to_string(pid).unwrap()), "ended and waited for");
    }

    #[test]
    fn the_limit_itself_is_not_too_much() {
        // One byte more is, though the script ended before it was read.
        let limits = ScriptLimits { output: 1000, ..LIMITS };
        assert_eq!(sh("run-full", "head -c 1000 /dev/zero", "x", limits), printed([0; 1000]));
        assert_eq!(sh("run-over", "head -c 1001 /dev/zero", "x", limits), ScriptEnd::TooMuchOutput);
    }

    #[test]
    fn the_time_limit_ends_the_script_and_what_it_started() {
        let _scripts = scripts();
        let dir = folder("run-slow");
        write(&dir, "it", "#!/bin/sh\nsh -c 'echo $$ > inner; sleep 600; true' &\nsleep 600 &\necho $$ $! > outer\nwait\n");
        // Long enough for the script to get going on a busy computer; it is
        // started again when it did not.
        let mut time = Duration::from_millis(500);
        let (inner, outer) = loop {
            let end = wait(&start(&dir, "it", "x", ScriptLimits { time, ..LIMITS }).1);
            assert_eq!(end, ScriptEnd::TimedOut);
            let read = |name: &str| std::fs::read_to_string(dir.join(name)).unwrap_or_default();
            if read("inner").ends_with('\n') && read("outer").ends_with('\n') {
                break (read("inner"), read("outer"));
            }
            time *= 2;
        };
        let (leader, child) = outer.trim().split_once(' ').unwrap();
        assert!(!exists(leader), "ended and waited for");
        assert_goes(&inner);
        assert_goes(child);
    }

    #[test]
    fn a_cancel_ends_the_script_and_what_it_started() {
        let _scripts = scripts();
        let dir = folder("run-cancel");
        write(&dir, "it", "#!/bin/sh\ntrap '' TERM INT HUP\nsleep 600 &\necho \"$$ $!\" > pids\nwait\n");
        let (script, ends) = start(&dir, "it", "x", LIMITS);
        let pids = wait_for_lines(&dir.join("pids"), 1);
        script.cancel();
        assert_eq!(wait(&ends), ScriptEnd::Cancelled);
        let (leader, child) = pids.trim().split_once(' ').unwrap();
        assert!(!exists(leader), "ended and waited for");
        assert_goes(child);
        script.cancel();
    }

    #[test]
    fn a_cancel_at_any_moment_is_a_cancel_or_comes_too_late() {
        let _scripts = scripts();
        let dir = folder("run-cancel-early");
        write(&dir, "it", "#!/bin/sh\necho hi\n");
        for wait_for in 0..40 {
            let (script, ends) = start(&dir, "it", "x", LIMITS);
            thread::sleep(Duration::from_micros(wait_for * 100));
            script.cancel();
            let end = wait(&ends);
            assert!(end == ScriptEnd::Cancelled || end == printed("hi\n"), "{end:?}");
        }
    }

    #[test]
    fn what_a_script_leaves_behind_does_not_hold_up_its_result() {
        let _scripts = scripts();
        let dir = folder("run-left");
        // The child keeps all three pipes, and the text does not fit into one.
        write(&dir, "it", "#!/bin/sh\nsleep 600 <&0 &\necho $! > left\necho done\n");
        let started = Instant::now();
        let end = wait(&start(&dir, "it", &"x".repeat(500_000), ScriptLimits { time: Duration::from_secs(50), ..LIMITS }).1);
        assert_eq!(end, printed("done\n"));
        assert!(started.elapsed() < Duration::from_secs(40), "it waited for the child");
        let left = std::fs::read_to_string(dir.join("left")).unwrap();
        // It ended well, so what it left running is its own affair.
        assert!(runs(&left));
        // Its group is gone from this test's hands: end the child by its id.
        assert!(Command::new("kill").arg(left.trim()).status().unwrap().success());
        assert_goes(&left);
    }

    #[test]
    fn a_file_that_cannot_be_started_says_why() {
        let _scripts = scripts();
        let dir = folder("run-not");
        let not_started = |name: &str| match wait(&start(&dir, name, "x", LIMITS).1) {
            ScriptEnd::NotStarted(why) => why,
            end => panic!("{name}: {end:?}"),
        };
        write(&dir, "no-program", "echo hi\n");
        write(&dir, "no-shell", "#!/nonexistent/shell\n");
        write(&dir, "closed", "#!/bin/sh\n");
        std::fs::set_permissions(dir.join("closed"), std::fs::Permissions::from_mode(0o600)).unwrap();
        write(&dir, "open", "#!/bin/sh\n");
        std::fs::set_permissions(dir.join("open"), std::fs::Permissions::from_mode(0o722)).unwrap();
        assert_eq!(not_started("no-program"), "its first line must name the program that runs it, like #!/bin/sh");
        assert_eq!(not_started("no-shell"), "the program named in its first line is not installed");
        assert_eq!(not_started("closed"), "it is not executable");
        assert_eq!(not_started("open"), "other users could change it");
        assert!(not_started("vanished").contains("No such file"));
        assert_eq!(not_started("../run-not/open"), "it is no file any more");
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o777)).unwrap();
        assert_eq!(not_started("no-program"), "the scripts folder cannot be used: other users could change it");
    }

    #[test]
    fn many_runs_at_once_leave_no_pipe_and_no_thread_behind() {
        let _scripts = scripts();
        let dir = folder("run-many");
        write(&dir, "it", "#!/bin/sh\nsleep 600 <&0 &\necho $! >> left\ncat | head -c 5\n");
        let text = "hello".repeat(40_000);
        let runs_now: Vec<_> = (0..12).map(|_| start(&dir, "it", &text, LIMITS).1).collect();
        for ends in &runs_now {
            assert_eq!(wait(ends), printed("hello"));
        }
        // The children still hold the other ends; this side let go. (Other
        // tests of this process have pipes too, so it is asked by thread.)
        let ours = || {
            let threads = std::fs::read_dir("/proc/self/task").unwrap().flatten();
            threads.filter(|thread| std::fs::read_to_string(thread.path().join("wchan")).is_ok_and(|at| at.contains("pipe"))).count()
        };
        let left = std::fs::read_to_string(dir.join("left")).unwrap();
        let deadline = Instant::now() + Duration::from_secs(30);
        while ours() > 0 && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(20));
        }
        let blocked = ours();
        for pid in left.lines() {
            let _ = Command::new("kill").arg(pid).status();
        }
        assert_eq!(blocked, 0, "threads still blocked on a pipe");
    }
}
