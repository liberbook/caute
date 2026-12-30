//! The user's own words, for the spell checker.

use std::io::ErrorKind;
use std::path::PathBuf;
use std::sync::Mutex;

use caute_application::ports::PersonalWords;
use caute_application::{AppError, Result};

use crate::preferences::{io_error, replace_private};

/// A text file with one word a line, in this program's own configuration
/// folder, that only the user can read. It appears with the first word, is
/// replaced in one step, and may be edited by hand.
#[derive(Debug)]
pub struct WordFile {
    file: PathBuf,
    /// Held while a word is added, so two at once are both kept.
    writing: Mutex<()>,
}

impl WordFile {
    /// Touches nothing yet.
    pub fn new(file: impl Into<PathBuf>) -> Self {
        Self { file: file.into(), writing: Mutex::new(()) }
    }
}

impl PersonalWords for WordFile {
    fn load(&self) -> Result<Vec<String>> {
        let text = match std::fs::read(&self.file) {
            // Not read loosely: adding a word would then write back a list
            // with other words in it.
            Ok(bytes) => String::from_utf8(bytes).map_err(|_| AppError::Io(format!("{} is not a UTF-8 text", self.file.display())))?,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(io_error("read", &self.file, &error)),
        };
        Ok(text.lines().map(str::trim).filter(|line| !line.is_empty()).map(str::to_owned).collect())
    }

    fn add(&self, word: &str) -> Result<()> {
        let _writing = self.writing.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut words = self.load()?;
        if words.iter().any(|known| known == word) {
            return Ok(());
        }
        words.push(word.to_owned());
        replace_private(&self.file, (words.join("\n") + "\n").as_bytes())
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    #[test]
    fn words_are_kept_one_a_line_for_the_user_only() {
        let dir = std::env::temp_dir().join(format!("caute-words-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let file = dir.join("own").join("words.txt");
        let words = WordFile::new(&file);
        assert!(words.load().unwrap().is_empty() && !dir.exists(), "looking creates nothing");
        words.add("simplexer").unwrap();
        words.add("ёжик").unwrap();
        words.add("simplexer").unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "simplexer\nёжик\n");
        assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(std::fs::read_dir(file.parent().unwrap()).unwrap().count(), 1, "no temporary file stays");

        std::fs::write(&file, "by hand \r\n\r\n  other").unwrap();
        assert_eq!(WordFile::new(&file).load().unwrap(), ["by hand", "other"]);
        std::fs::write(&file, b"\xFF\xFE").unwrap();
        assert!(words.add("more").is_err());
        assert_eq!(std::fs::read(&file).unwrap(), b"\xFF\xFE", "a file that is not understood is left alone");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
