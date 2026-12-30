//! Spell checking with what the system has: its Hunspell dictionaries and
//! its language settings, behind the ports of `caute_application`.
//!
//! * [`HunspellFolders`] - finds and opens the installed dictionaries.
//! * [`SessionLanguages`] - the languages of the locale and the keyboard.
//! * `engine` - the only module that knows the `spellbook` library.
//! * `encoding` - dictionaries that are not written in UTF-8.
//!
//! Only dictionaries installed on the system are read, never a file the
//! user or a chat partner supplies, and nothing is ever downloaded.

mod encoding;
mod engine;
mod folders;
mod languages;

pub use folders::HunspellFolders;
pub use languages::SessionLanguages;
