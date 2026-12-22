//! The file that takes what the chat core prints on its own, and its size.
//!
//! The core's printing is rare and short, but nothing bounds it, so the file
//! is cut back to its newest part whenever it grows over a limit. Nothing is
//! ever added to it by this program: it holds what the core printed and
//! nothing else.

use std::fs::{File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

/// The file is cut back when it is larger than this.
pub const CORE_LOG_LIMIT: u64 = 512 * 1024;

/// Where the core's output is kept: `$XDG_STATE_HOME/simplex-lite/core.log`,
/// that is `~/.local/state/simplex-lite/core.log`. `None` when neither
/// `XDG_STATE_HOME` nor `HOME` says where that is.
pub fn core_log_file(env: &dyn Fn(&str) -> Option<String>) -> Option<PathBuf> {
    // An empty or relative value counts as not set (XDG base directory rules).
    let state_home = env("XDG_STATE_HOME").map(PathBuf::from).filter(|path| path.is_absolute()).or_else(|| {
        env("HOME").filter(|home| !home.is_empty()).map(|home| PathBuf::from(home).join(".local/state"))
    })?;
    Some(state_home.join("simplex-lite").join("core.log"))
}

/// Cuts the file back to its newest lines when it is larger than `limit`:
/// about half the limit is kept, starting at a line. Returns whether it was
/// cut. A missing file is fine.
///
/// The core may be writing while this runs (it appends); a line written in
/// that moment can end up before the kept part, which only changes its place.
pub fn trim_core_log(path: &Path, limit: u64) -> io::Result<bool> {
    let mut file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error),
    };
    let size = file.metadata()?.len();
    if size <= limit {
        return Ok(false);
    }
    let keep = limit / 2;
    file.seek(SeekFrom::Start(size - keep))?;
    let mut tail = Vec::with_capacity(usize::try_from(keep).unwrap_or(0));
    file.read_to_end(&mut tail)?;
    // Start at a whole line.
    let start = tail.iter().position(|byte| *byte == b'\n').map_or(tail.len(), |newline| newline + 1);
    let mut writer = OpenOptions::new().append(true).open(path)?;
    writer.set_len(0)?;
    writer.write_all(&tail[start..])?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
        move |name| pairs.iter().find(|(key, _)| *key == name).map(|(_, value)| (*value).to_owned())
    }

    #[test]
    fn the_log_lives_in_the_state_folder() {
        assert_eq!(
            core_log_file(&env(&[("HOME", "/home/u")])),
            Some("/home/u/.local/state/simplex-lite/core.log".into())
        );
        assert_eq!(
            core_log_file(&env(&[("HOME", "/home/u"), ("XDG_STATE_HOME", "/var/state")])),
            Some("/var/state/simplex-lite/core.log".into())
        );
        // A relative value is ignored, as the XDG rules say.
        assert_eq!(
            core_log_file(&env(&[("HOME", "/home/u"), ("XDG_STATE_HOME", "state")])),
            Some("/home/u/.local/state/simplex-lite/core.log".into())
        );
        assert_eq!(core_log_file(&env(&[])), None);
    }

    #[test]
    fn a_large_log_keeps_its_newest_whole_lines() {
        let dir = std::env::temp_dir().join(format!("sx-core-log-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("core.log");
        assert!(!trim_core_log(&path, 100).unwrap(), "a missing file is left alone");

        let lines: String = (0..40).map(|n| format!("line {n:02}\n")).collect();
        std::fs::write(&path, &lines).unwrap();
        assert!(!trim_core_log(&path, 1000).unwrap(), "a small file is left alone");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), lines);

        assert!(trim_core_log(&path, 100).unwrap());
        let kept = std::fs::read_to_string(&path).unwrap();
        assert!(kept.len() <= 50 && kept.starts_with("line ") && kept.ends_with("line 39\n"), "{kept:?}");
        assert!(lines.ends_with(&kept), "only what was there is kept");
        std::fs::remove_dir_all(dir).ok();
    }
}
