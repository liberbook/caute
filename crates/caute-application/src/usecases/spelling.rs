//! The user's own words.

use crate::ports::PersonalWords;
use crate::{AppError, Result};

/// Adds a word to the user's list, so no dictionary marks it again.
#[allow(missing_debug_implementations)]
#[derive(Clone, Copy)]
pub struct AddWord<'a> {
    pub words: &'a dyn PersonalWords,
}

impl AddWord<'_> {
    pub fn execute(&self, word: &str) -> Result<()> {
        // One word a line is the form of the list.
        if word.is_empty() || word.contains(char::is_whitespace) || word.contains(char::is_control) {
            return Err(AppError::NotAllowed("Only a single word can be added.".to_owned()));
        }
        self.words.add(word)
    }
}
