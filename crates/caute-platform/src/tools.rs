//! Finding external programs and reading the process environment.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

/// The real environment as a lookup, for the functions that take one.
/// Values that are not valid UTF-8 count as not set.
pub fn process_env(name: &str) -> Option<String> {
    std::env::var(name).ok()
}

/// The full path of a program found in the given `PATH` value.
pub fn find_tool(name: &str, path_var: &str) -> Option<PathBuf> {
    path_var
        .split(':')
        .filter(|dir| !dir.is_empty())
        .map(|dir| Path::new(dir).join(name))
        .find(|candidate| is_executable(candidate))
}

/// The full path of a program found in this process's `PATH`.
pub(crate) fn find_tool_in_env(name: &str) -> Option<PathBuf> {
    find_tool(name, &process_env("PATH")?)
}

fn is_executable(path: &Path) -> bool {
    std::fs::metadata(path)
        .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
}

#[cfg(test)]
pub(crate) mod testing {
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::{Mutex, MutexGuard};

    /// Tests that write a script and run it take this first. Otherwise a
    /// process started by another test at the same moment may still share
    /// the script's open file, and running it fails with "text file busy".
    pub(crate) fn scripts() -> MutexGuard<'static, ()> {
        static LOCK: Mutex<()> = Mutex::new(());
        LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Writes an executable shell script. Hold [`scripts`] while using it.
    pub(crate) fn script(dir: &Path, name: &str, body: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let path = dir.join(name);
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).expect("script");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))
            .expect("script mode");
        path
    }

    /// Waits (up to a minute) until `file` has at least `lines` lines and
    /// returns its text; what is there by then otherwise.
    pub(crate) fn wait_for_lines(file: &Path, lines: usize) -> String {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        loop {
            let text = std::fs::read_to_string(file).unwrap_or_default();
            if text.lines().count() >= lines || std::time::Instant::now() > deadline {
                return text;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }

    /// A fresh, empty folder for one test, under the system's temporary folder.
    pub(crate) fn scratch_dir(test: &str) -> PathBuf {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let base = std::env::var_os("CAUTE_PLATFORM_TEST_DIR")
            .map_or_else(|| std::env::temp_dir().join("caute-platform"), PathBuf::from);
        let dir = base.join("tests").join(format!(
            "{test}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("scratch folder");
        dir
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn finds_only_executable_files() {
        let dir = testing::scratch_dir("find-tool");
        let bin = dir.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(bin.join("tool"), "#!/bin/sh\n").unwrap();
        std::fs::write(bin.join("data"), "x").unwrap();
        std::fs::set_permissions(bin.join("tool"), std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::set_permissions(bin.join("data"), std::fs::Permissions::from_mode(0o644)).unwrap();
        let path_var = format!("/nonexistent::{}", bin.display());

        assert_eq!(find_tool("tool", &path_var), Some(bin.join("tool")));
        assert_eq!(find_tool("data", &path_var), None);
        assert_eq!(find_tool("missing", &path_var), None);
    }
}
