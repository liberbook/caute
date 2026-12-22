//! Finding out whether the classic SimpleX desktop app is running, without
//! touching it: only `/proc` is read.
//!
//! The classic app marks a running instance with a Java `FileLock` on byte 0
//! of `<data>/simplex.started` (`SingleInstance.kt`). On Linux that is an
//! `fcntl` (POSIX) record lock. `std::fs::File::try_lock` takes a `flock`
//! lock, which is a different kind: on a local file system the two never see
//! each other, so trying it would always succeed and prove nothing (and on
//! NFS, where `flock` is turned into `fcntl` locks, it could get in the
//! app's way). The lock is therefore not tried; it is looked up in the
//! kernel's lock table, `/proc/locks`.

use std::fmt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use crate::paths::DataPaths;

/// One way of noticing a running classic app.
pub trait ClassicAppProbe: fmt::Debug + Send + Sync {
    /// Says what was found ("process 1234"), or `None` when nothing was.
    fn running(&self) -> Option<String>;
}

/// Several probes; the first that finds something answers.
#[derive(Debug, Default)]
pub struct ClassicProbes {
    probes: Vec<Box<dyn ClassicAppProbe>>,
}

impl ClassicProbes {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with(mut self, probe: impl ClassicAppProbe + 'static) -> Self {
        self.probes.push(Box::new(probe));
        self
    }

    /// The checks that fit the data folder: the classic app's lock on
    /// `simplex.started` always, and for the classic data folder also a
    /// search for the app's process (it covers a lock that could not be seen).
    pub fn for_paths(paths: &DataPaths) -> Self {
        let probes = Self::new()
            .with(LockTableProbe::system(paths.classic_lock_file()).not_counting_holder_of(paths.lock_file()));
        if paths.uses_classic_data() {
            probes.with(ProcessScan::system())
        } else {
            probes
        }
    }
}

impl ClassicAppProbe for ClassicProbes {
    fn running(&self) -> Option<String> {
        self.probes.iter().find_map(|probe| probe.running())
    }
}

/// Looks through `/proc` for a classic app process of the same user.
#[derive(Debug, Clone)]
pub struct ProcessScan {
    proc_root: PathBuf,
    own_pid: u32,
    uid: u32,
}

impl ProcessScan {
    /// The real `/proc`, this process and its user.
    pub fn system() -> Self {
        // `/proc/self` belongs to the user the process runs as.
        let uid = std::fs::metadata("/proc/self")
            .map(|meta| meta.uid())
            .unwrap_or(u32::MAX);
        Self::new("/proc", std::process::id(), uid)
    }

    /// Any folder laid out like `/proc`; used by tests.
    pub fn new(proc_root: impl Into<PathBuf>, own_pid: u32, uid: u32) -> Self {
        Self {
            proc_root: proc_root.into(),
            own_pid,
            uid,
        }
    }
}

impl ClassicAppProbe for ProcessScan {
    fn running(&self) -> Option<String> {
        let entries = std::fs::read_dir(&self.proc_root).ok()?;
        for entry in entries.flatten() {
            let Some(pid) = entry
                .file_name()
                .to_str()
                .and_then(|name| name.parse::<u32>().ok())
            else {
                continue;
            };
            let dir = entry.path();
            let same_user = std::fs::metadata(&dir).is_ok_and(|meta| meta.uid() == self.uid);
            if pid == self.own_pid || !same_user {
                continue;
            }
            let exe = std::fs::read_link(dir.join("exe")).ok();
            let cmdline = std::fs::read(dir.join("cmdline")).unwrap_or_default();
            let args: Vec<String> = cmdline
                .split(|byte| *byte == 0)
                .map(|arg| String::from_utf8_lossy(arg).into_owned())
                .collect();
            if is_classic_app(exe.as_deref(), &args) {
                return Some(format!("process {pid}"));
            }
        }
        None
    }
}

/// The classic app is either its packaged launcher (`<root>/bin/simplex` next
/// to `<root>/lib/app/simplex.cfg`, e.g. `/opt/simplex` or an AppImage mount;
/// the JVM runs inside that process) or a JVM started with its main class.
fn is_classic_app(exe: Option<&Path>, args: &[String]) -> bool {
    const MAIN_CLASS: &str = "chat.simplex.desktop.MainKt";
    if args.iter().any(|arg| arg == MAIN_CLASS) {
        return true;
    }
    let Some(exe) = exe else { return false };
    // After an update the kernel marks the replaced program file.
    let exe = exe
        .to_str()
        .and_then(|text| text.strip_suffix(" (deleted)"))
        .map_or(exe, Path::new);
    exe.file_name().is_some_and(|name| name == "simplex")
        && exe
            .parent()
            .is_some_and(|bin| bin.file_name().is_some_and(|name| name == "bin"))
        && exe.parent().and_then(Path::parent).is_some_and(|root| {
            root == Path::new("/opt/simplex") || root.join("lib/app/simplex.cfg").is_file()
        })
}

/// Looks in the kernel's lock table for a POSIX lock on the classic app's
/// `simplex.started`.
#[derive(Debug, Clone)]
pub struct LockTableProbe {
    lock_file: PathBuf,
    table: PathBuf,
    proc_root: PathBuf,
    own_pid: u32,
    /// This program's own lock file, which names the process holding it.
    own_lock_file: Option<PathBuf>,
}

impl LockTableProbe {
    /// The real `/proc/locks`.
    pub fn system(lock_file: impl Into<PathBuf>) -> Self {
        Self::new(lock_file, "/proc", std::process::id())
    }

    /// Any folder laid out like `/proc` (with a `locks` file); used by tests.
    pub fn new(lock_file: impl Into<PathBuf>, proc_root: impl Into<PathBuf>, own_pid: u32) -> Self {
        let proc_root = proc_root.into();
        Self {
            lock_file: lock_file.into(),
            table: proc_root.join("locks"),
            proc_root,
            own_pid,
            own_lock_file: None,
        }
    }

    /// This program takes the classic app's lock too, so that a classic app
    /// started later sees the data in use. A lock held by the process named
    /// in this program's own lock file is therefore another copy of this
    /// program, not the classic app, and is left to the own lock to report
    /// (with the right name). `own_lock_file` is [`DataPaths::lock_file`].
    pub fn not_counting_holder_of(mut self, own_lock_file: impl Into<PathBuf>) -> Self {
        self.own_lock_file = Some(own_lock_file.into());
        self
    }

    fn other_copy_of_this_program(&self) -> Option<i64> {
        let text = std::fs::read_to_string(self.own_lock_file.as_ref()?).ok()?;
        text.trim().parse().ok()
    }

    /// The table names a file by device and inode number, and the device it
    /// prints is not always the one `stat` reports (btrfs subvolumes), so the
    /// match is made on the inode and then confirmed: the holder must have
    /// this very file open. A holder that cannot be inspected (another
    /// user's process) counts as holding it.
    fn holds_our_file(&self, pid: i64, lock_file: &std::fs::Metadata) -> bool {
        let Ok(descriptors) = std::fs::read_dir(self.proc_root.join(pid.to_string()).join("fd"))
        else {
            return true;
        };
        descriptors.flatten().any(|descriptor| {
            std::fs::metadata(descriptor.path())
                .is_ok_and(|open| open.dev() == lock_file.dev() && open.ino() == lock_file.ino())
        })
    }
}

impl ClassicAppProbe for LockTableProbe {
    fn running(&self) -> Option<String> {
        // No file, no lock: the classic app creates it before locking.
        let lock_file = std::fs::metadata(&self.lock_file).ok()?;
        let table = std::fs::read_to_string(&self.table).ok()?;
        let other_copy = self.other_copy_of_this_program();
        posix_lock_holders(&table, lock_file.ino())
            .into_iter()
            .filter(|pid| *pid != i64::from(self.own_pid) && Some(*pid) != other_copy)
            .find(|pid| self.holds_our_file(*pid, &lock_file))
            .map(|pid| {
                if pid > 0 {
                    format!("process {pid}")
                } else {
                    "another process".to_owned()
                }
            })
    }
}

/// The processes holding an `fcntl`-style lock on the file with this inode
/// number. A line of `/proc/locks` reads
/// `51: POSIX  ADVISORY  WRITE 2661577 00:1e:51024829 0 0`; a waiting
/// request has `->` after the number and holds nothing.
fn posix_lock_holders(table: &str, inode: u64) -> Vec<i64> {
    table
        .lines()
        .filter_map(|line| {
            let fields: Vec<&str> = line.split_whitespace().collect();
            match fields.as_slice() {
                // OFDLCK is the same lock family taken per open file; it has no owner process (-1).
                [_, "POSIX" | "OFDLCK", _, _, pid, file, ..] => {
                    let file_inode: u64 = file.rsplit(':').next()?.parse().ok()?;
                    (file_inode == inode).then(|| pid.parse().ok()).flatten()
                }
                _ => None,
            }
        })
        .collect()
}

#[cfg(test)]
pub(crate) mod testing {
    use super::ClassicAppProbe;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::Arc;

    /// A probe that answers what the test tells it to.
    #[derive(Debug, Clone, Default)]
    pub(crate) struct FakeProbe {
        pub(crate) running: Arc<AtomicBool>,
        pub(crate) asked: Arc<AtomicUsize>,
        /// Start answering "running" from this call on (0 = use `running`).
        pub(crate) running_from_call: usize,
    }

    impl ClassicAppProbe for FakeProbe {
        fn running(&self) -> Option<String> {
            let call = self.asked.fetch_add(1, Ordering::SeqCst) + 1;
            let late = self.running_from_call != 0 && call >= self.running_from_call;
            (late || self.running.load(Ordering::SeqCst)).then(|| "process 4242".to_owned())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::testing::scratch_dir;
    use std::os::unix::fs::symlink;

    const TABLE: &str = "\
1: POSIX  ADVISORY  WRITE 4105727 00:1e:65762242 1073741826 1073742335
2: FLOCK  ADVISORY  WRITE 777 00:1e:51024829 0 EOF
3: POSIX  ADVISORY  READ 4105727 00:1e:65756244 128 128
4: -> POSIX  ADVISORY  WRITE 888 00:1e:51024829 0 0
51: POSIX  ADVISORY  WRITE 2661577 00:1e:51024829 0 0
52: OFDLCK ADVISORY  WRITE -1 00:1e:51024829 0 0
garbage line
";

    #[test]
    fn lock_table_lines_are_matched_by_inode_and_kind() {
        // Not the flock entry (777) and not the waiting request (888).
        assert_eq!(posix_lock_holders(TABLE, 51024829), [2661577, -1]);
        assert_eq!(posix_lock_holders(TABLE, 65756244), [4105727]);
        assert_eq!(posix_lock_holders(TABLE, 1), Vec::<i64>::new());
        assert_eq!(posix_lock_holders("", 1), Vec::<i64>::new());
    }

    /// A pretend `/proc` with one lock table entry on `lock_file` held by `pid`.
    fn fake_proc_with_lock(dir: &Path, lock_file: &Path, pid: u32) -> PathBuf {
        let proc_root = dir.join("proc");
        std::fs::create_dir_all(&proc_root).unwrap();
        let inode = std::fs::metadata(lock_file).unwrap().ino();
        std::fs::write(
            proc_root.join("locks"),
            format!("1: POSIX  ADVISORY  WRITE {pid} 00:1e:{inode} 0 0\n"),
        )
        .unwrap();
        proc_root
    }

    #[test]
    fn a_posix_lock_on_the_started_file_is_found() {
        let dir = scratch_dir("probe-lock");
        let lock_file = dir.join("simplex.started");
        std::fs::write(&lock_file, "").unwrap();
        let proc_root = fake_proc_with_lock(&dir, &lock_file, 500);
        // The holder has the file open.
        std::fs::create_dir_all(proc_root.join("500/fd")).unwrap();
        symlink(&lock_file, proc_root.join("500/fd/7")).unwrap();

        assert_eq!(
            LockTableProbe::new(&lock_file, &proc_root, 1)
                .running()
                .as_deref(),
            Some("process 500")
        );
        // Our own lock is not somebody else.
        assert_eq!(
            LockTableProbe::new(&lock_file, &proc_root, 500).running(),
            None
        );
        // Nor is the lock of another copy of this program, which names
        // itself in this program's own lock file.
        let own_lock = dir.join("simplex-lite.lock");
        std::fs::write(&own_lock, "500\n").unwrap();
        let probe = LockTableProbe::new(&lock_file, &proc_root, 1).not_counting_holder_of(&own_lock);
        assert_eq!(probe.running(), None);
        // A different process named there changes nothing.
        std::fs::write(&own_lock, "499\n").unwrap();
        assert_eq!(probe.running().as_deref(), Some("process 500"));
    }

    #[test]
    fn the_same_inode_number_on_another_file_is_not_a_match() {
        let dir = scratch_dir("probe-lock-other");
        let lock_file = dir.join("simplex.started");
        let other = dir.join("other");
        std::fs::write(&lock_file, "").unwrap();
        std::fs::write(&other, "").unwrap();
        let proc_root = fake_proc_with_lock(&dir, &lock_file, 500);
        // The holder has only some other file open.
        std::fs::create_dir_all(proc_root.join("500/fd")).unwrap();
        symlink(&other, proc_root.join("500/fd/7")).unwrap();

        assert_eq!(
            LockTableProbe::new(&lock_file, &proc_root, 1).running(),
            None
        );
    }

    #[test]
    fn a_holder_that_cannot_be_inspected_counts() {
        let dir = scratch_dir("probe-lock-opaque");
        let lock_file = dir.join("simplex.started");
        std::fs::write(&lock_file, "").unwrap();
        let proc_root = fake_proc_with_lock(&dir, &lock_file, 500);
        assert_eq!(
            LockTableProbe::new(&lock_file, &proc_root, 1)
                .running()
                .as_deref(),
            Some("process 500")
        );
    }

    #[test]
    fn no_started_file_or_no_table_means_nothing_found() {
        let dir = scratch_dir("probe-lock-none");
        assert_eq!(
            LockTableProbe::new(dir.join("simplex.started"), dir.join("proc"), 1).running(),
            None
        );
        std::fs::write(dir.join("simplex.started"), "").unwrap();
        assert_eq!(
            LockTableProbe::new(dir.join("simplex.started"), dir.join("proc"), 1).running(),
            None
        );
    }

    #[test]
    fn recognises_the_classic_app_by_program_and_main_class() {
        let dir = scratch_dir("probe-classify");
        let app = dir.join("mount/usr");
        std::fs::create_dir_all(app.join("bin")).unwrap();
        std::fs::create_dir_all(app.join("lib/app")).unwrap();
        std::fs::write(app.join("lib/app/simplex.cfg"), "[Application]\n").unwrap();
        let args = |list: &[&str]| list.iter().map(|arg| (*arg).to_owned()).collect::<Vec<_>>();

        assert!(is_classic_app(
            Some(Path::new("/opt/simplex/bin/simplex")),
            &args(&["/opt/simplex/bin/simplex"])
        ));
        assert!(is_classic_app(
            Some(Path::new("/opt/simplex/bin/simplex (deleted)")),
            &[]
        ));
        assert!(is_classic_app(Some(&app.join("bin/simplex")), &[]));
        assert!(is_classic_app(
            Some(Path::new("/usr/lib/jvm/java-17-openjdk/bin/java")),
            &args(&["java", "-cp", "app.jar", "chat.simplex.desktop.MainKt"])
        ));

        // Another program that happens to be called simplex, this client, a shell.
        assert!(!is_classic_app(
            Some(&dir.join("elsewhere/bin/simplex")),
            &[]
        ));
        assert!(!is_classic_app(
            Some(Path::new("/usr/bin/simplex-lite")),
            &args(&["simplex-lite"])
        ));
        assert!(!is_classic_app(
            Some(Path::new("/usr/bin/simplex-tui")),
            &args(&["simplex-tui", "--data-dir", "/x"])
        ));
        assert!(!is_classic_app(
            Some(Path::new("/usr/bin/bash")),
            &args(&["bash", "-c", "pgrep simplex"])
        ));
        assert!(!is_classic_app(
            Some(Path::new("/usr/bin/java")),
            &args(&["java", "-jar", "other.jar"])
        ));
        assert!(!is_classic_app(None, &[]));
    }

    fn fake_process(proc_root: &Path, pid: u32, exe: &str, cmdline: &[u8]) {
        let dir = proc_root.join(pid.to_string());
        std::fs::create_dir_all(&dir).unwrap();
        symlink(exe, dir.join("exe")).unwrap();
        std::fs::write(dir.join("cmdline"), cmdline).unwrap();
    }

    #[test]
    fn process_scan_finds_the_classic_app_among_others() {
        let dir = scratch_dir("probe-scan");
        let proc_root = dir.join("proc");
        std::fs::create_dir_all(proc_root.join("sys")).unwrap();
        std::fs::write(proc_root.join("uptime"), "1 1\n").unwrap();
        let uid = std::fs::metadata(&dir).unwrap().uid();
        fake_process(
            &proc_root,
            10,
            "/usr/bin/bash",
            b"bash\0-c\0echo /opt/simplex/bin/simplex\0",
        );
        fake_process(&proc_root, 20, "/usr/bin/simplex-tui", b"simplex-tui\0");

        let scan = ProcessScan::new(&proc_root, 20, uid);
        assert_eq!(scan.running(), None);

        fake_process(
            &proc_root,
            30,
            "/opt/simplex/bin/simplex",
            b"/opt/simplex/bin/simplex\0",
        );
        assert_eq!(scan.running().as_deref(), Some("process 30"));
        // Never this process itself, never another user's process.
        assert_eq!(ProcessScan::new(&proc_root, 30, uid).running(), None);
        assert_eq!(
            ProcessScan::new(&proc_root, 20, uid.wrapping_add(1)).running(),
            None
        );
    }

    #[test]
    fn process_scan_finds_a_jvm_with_the_main_class() {
        let dir = scratch_dir("probe-scan-jvm");
        let proc_root = dir.join("proc");
        let uid = std::fs::metadata(&dir).unwrap().uid();
        fake_process(
            &proc_root,
            40,
            "/usr/lib/jvm/default/bin/java",
            b"java\0-cp\0x.jar\0chat.simplex.desktop.MainKt\0",
        );
        assert_eq!(
            ProcessScan::new(&proc_root, 1, uid).running().as_deref(),
            Some("process 40")
        );
        assert_eq!(ProcessScan::new(dir.join("absent"), 1, uid).running(), None);
    }

    #[test]
    fn the_first_probe_that_finds_something_answers() {
        let quiet = testing::FakeProbe::default();
        let loud = testing::FakeProbe::default();
        loud.running
            .store(true, std::sync::atomic::Ordering::SeqCst);
        assert_eq!(ClassicProbes::new().running(), None);
        assert_eq!(ClassicProbes::new().with(quiet.clone()).running(), None);
        assert_eq!(
            ClassicProbes::new()
                .with(quiet)
                .with(loud)
                .running()
                .as_deref(),
            Some("process 4242")
        );
    }

    /// Reads the real `/proc` only; touches nothing. Run by hand:
    /// `cargo test -p sx-platform -- --ignored --nocapture real_system`.
    #[test]
    #[ignore = "looks at the real system"]
    fn real_system_report() {
        let paths = DataPaths::from_process_env(crate::PathOverrides::default()).unwrap();
        println!(
            "lock table: {:?}",
            LockTableProbe::system(paths.classic_lock_file()).running()
        );
        println!("process scan: {:?}", ProcessScan::system().running());
        println!("combined: {:?}", ClassicProbes::for_paths(&paths).running());
    }
}
