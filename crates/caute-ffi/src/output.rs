//! Keeping the chat core's own printing off the user's terminal.
//!
//! The core is a Haskell program in a library: now and then it writes to the
//! process's standard output or standard error (when the chat stops, when a
//! store closes under a running thread, ...). In a terminal program that
//! scrolls the screen under the interface; in a window program it is noise
//! in whatever started it.
//!
//! [`OutputCapture::redirect`] points the two standard descriptors at a log
//! file (or at nothing) and hands back the ORIGINAL ones, so the program
//! itself can still write to the user's terminal. It must be called before
//! the core is loaded, and the program must then write through the handles
//! it got: `println!`, `eprintln!` and the default panic message all go
//! where the core's output goes.

use std::fs::{File, OpenOptions};
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, RawFd};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

/// The process's original standard output and standard error, kept after
/// the descriptors 1 and 2 were pointed elsewhere.
#[derive(Debug)]
pub struct OutputCapture {
    out: File,
    err: File,
}

static REDIRECTED: AtomicBool = AtomicBool::new(false);

impl OutputCapture {
    /// Points standard output and standard error of the whole process at
    /// `log` (opened for appending, created private to the user) or, without
    /// one, at `/dev/null`. Returns the descriptors they had before.
    ///
    /// Works once per process: a second call fails with `AlreadyExists`,
    /// because what it would save as "the terminal" is the log.
    pub fn redirect(log: Option<&Path>) -> io::Result<Self> {
        if REDIRECTED.swap(true, Ordering::SeqCst) {
            return Err(io::Error::new(io::ErrorKind::AlreadyExists, "the standard output is redirected already"));
        }
        let result = sink(log).and_then(|sink| {
            let mut saved = redirect_descriptors(&[libc::STDOUT_FILENO, libc::STDERR_FILENO], &sink)?;
            let err = saved.pop().expect("two descriptors were redirected");
            let out = saved.pop().expect("two descriptors were redirected");
            Ok(Self { out, err })
        });
        if result.is_err() {
            REDIRECTED.store(false, Ordering::SeqCst);
        }
        result
    }

    /// A handle on the original standard output (the terminal, usually).
    pub fn terminal_out(&self) -> io::Result<File> {
        self.out.try_clone()
    }

    /// A handle on the original standard error.
    pub fn terminal_err(&self) -> io::Result<File> {
        self.err.try_clone()
    }
}

fn sink(log: Option<&Path>) -> io::Result<File> {
    match log {
        Some(path) => OpenOptions::new().append(true).create(true).mode(0o600).open(path),
        None => OpenOptions::new().write(true).open("/dev/null"),
    }
}

/// Makes each of `descriptors` refer to `sink` and returns what each referred
/// to before, in the same order. When one of them cannot be redirected, those
/// done before it are put back.
fn redirect_descriptors(descriptors: &[RawFd], sink: &File) -> io::Result<Vec<File>> {
    let mut saved: Vec<File> = Vec::with_capacity(descriptors.len());
    for &descriptor in descriptors {
        // SAFETY: `fcntl(F_DUPFD_CLOEXEC)` only reads its integer arguments;
        // a bad descriptor is reported as -1.
        let copy = unsafe { libc::fcntl(descriptor, libc::F_DUPFD_CLOEXEC, 3) };
        if copy < 0 {
            let error = io::Error::last_os_error();
            put_back(descriptors, &saved);
            return Err(error);
        }
        // SAFETY: `copy` is a descriptor this call just created and nothing
        // else knows; the `File` becomes its only owner.
        saved.push(unsafe { File::from_raw_fd(copy) });
        // SAFETY: `dup2` takes two descriptors; `sink` is open for the whole
        // call and `descriptor` is a number, valid or not (-1 is reported).
        if unsafe { libc::dup2(sink.as_raw_fd(), descriptor) } < 0 {
            let error = io::Error::last_os_error();
            saved.pop();
            put_back(descriptors, &saved);
            return Err(error);
        }
    }
    Ok(saved)
}

fn put_back(descriptors: &[RawFd], saved: &[File]) {
    for (descriptor, original) in descriptors.iter().zip(saved) {
        // SAFETY: as above: two descriptor numbers, the first owned by `original`.
        unsafe { libc::dup2(original.as_raw_fd(), *descriptor) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::os::fd::IntoRawFd;

    fn scratch(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("caute-ffi-output-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn content(path: &Path) -> String {
        std::fs::read_to_string(path).unwrap()
    }

    /// Writes through a bare descriptor number, as foreign code does.
    fn write_raw(descriptor: RawFd, text: &str) {
        // SAFETY: the buffer is valid for its length for the whole call.
        let written = unsafe { libc::write(descriptor, text.as_ptr().cast(), text.len()) };
        assert_eq!(written, text.len() as isize);
    }

    // The test redirects two descriptors of its own instead of 1 and 2,
    // which belong to the test harness.
    #[test]
    fn foreign_writes_go_to_the_log_and_the_saved_handles_to_the_original() {
        let dir = scratch("redirect");
        let (first, second, log) = (dir.join("first"), dir.join("second"), dir.join("core.log"));
        let one = File::create(&first).unwrap().into_raw_fd();
        let two = File::create(&second).unwrap().into_raw_fd();
        std::fs::write(&log, "earlier\n").unwrap();

        let sink = sink(Some(&log)).unwrap();
        let mut saved = redirect_descriptors(&[one, two], &sink).unwrap();
        drop(sink);
        write_raw(one, "from the core\n");
        write_raw(two, "and its errors\n");
        saved[0].write_all(b"the program's own words\n").unwrap();
        saved[1].write_all(b"the program's own errors\n").unwrap();

        // The log is appended to and holds only what came through the descriptors.
        assert_eq!(content(&log), "earlier\nfrom the core\nand its errors\n");
        assert_eq!(content(&first), "the program's own words\n");
        assert_eq!(content(&second), "the program's own errors\n");

        // Putting back makes the numbers mean the original files again.
        put_back(&[one, two], &saved);
        write_raw(one, "back\n");
        let mut text = String::new();
        File::open(&first).unwrap().read_to_string(&mut text).unwrap();
        assert!(text.ends_with("back\n"));
        // SAFETY: closing two descriptors this test opened and still owns.
        unsafe {
            libc::close(one);
            libc::close(two);
        }
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn a_descriptor_that_is_not_open_is_an_error_and_changes_nothing() {
        let dir = scratch("bad");
        let first = dir.join("first");
        let one = File::create(&first).unwrap().into_raw_fd();
        let sink = sink(None).unwrap();
        assert!(redirect_descriptors(&[one, 987_654], &sink).is_err());
        // The first descriptor was put back.
        write_raw(one, "still here\n");
        assert_eq!(content(&first), "still here\n");
        // SAFETY: closing a descriptor this test opened and still owns.
        unsafe { libc::close(one) };
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn the_log_is_private_to_the_user() {
        use std::os::unix::fs::PermissionsExt;
        let dir = scratch("mode");
        let log = dir.join("core.log");
        drop(sink(Some(&log)).unwrap());
        assert_eq!(std::fs::metadata(&log).unwrap().permissions().mode() & 0o077, 0);
        std::fs::remove_dir_all(dir).ok();
    }
}
