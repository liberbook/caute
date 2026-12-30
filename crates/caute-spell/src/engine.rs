//! The `spellbook` library behind the application's [`Dictionary`] port.

use caute_application::ports::Dictionary;

use crate::encoding;

pub(crate) struct Hunspell(spellbook::Dictionary);

/// Reads a dictionary from the bytes of its two files.
pub(crate) fn read(aff: Vec<u8>, dic: Vec<u8>) -> Result<Hunspell, String> {
    let set = encoding::declared(&aff);
    let mut aff = encoding::decode(aff, &set)?;
    let dic = encoding::decode(dic, &set)?;
    if !encoding::is_utf8(&set) && !aff.lines().any(|line| line.starts_with("FLAG")) {
        // Flags are single characters, some above ASCII. The engine reads
        // the first byte of one, which is no longer the whole character
        // once the text is UTF-8: two flags would become the same.
        aff.insert_str(0, "FLAG UTF-8\n");
    }
    spellbook::Dictionary::new(&aff, &dic).map(Hunspell).map_err(|error| format!("It cannot be read: {error}."))
}

impl Dictionary for Hunspell {
    fn accepts(&self, word: &str) -> bool {
        self.0.check(word)
    }

    fn suggest(&self, word: &str) -> Vec<String> {
        let mut words = Vec::new();
        self.0.suggest(word, &mut words);
        words
    }
}
