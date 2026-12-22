//! Rules for views that set a chat on a character grid (the window
//! client's minimal style, the terminal client): how wide the name column
//! is, how a long name is cut, which of the sender colours a name gets,
//! and the short names of a prompt.
//!
//! Plain functions of text; they know cells (characters), not pixels.

/// The name column is never narrower than this many cells ...
pub const NAME_MIN: usize = 6;
/// ... nor wider: a longer name is cut in the middle ([`middle_cut`]).
pub const NAME_MAX: usize = 16;

/// How many colours tell senders apart on the grid.
pub const SENDER_COLOURS: u8 = 6;

/// `name` in at most `max` characters: a longer one keeps its start and
/// its end with an ellipsis between, so two long names that differ only at
/// the end stay apart (`alexander-pavlovsky` → `alexande…vlovsky` for 16).
/// The start gets the extra character when the rest is odd.
pub fn middle_cut(name: &str, max: usize) -> String {
    let chars: Vec<char> = name.chars().collect();
    if chars.len() <= max {
        return name.to_owned();
    }
    if max == 0 {
        return String::new();
    }
    let keep = max - 1;
    let head = keep - keep / 2;
    let tail = keep / 2;
    let mut cut: String = chars[..head].iter().collect();
    cut.push('…');
    cut.extend(&chars[chars.len() - tail..]);
    cut
}

/// The width of a chat's name column: the longest of the names shown,
/// between [`NAME_MIN`] and [`NAME_MAX`] characters.
pub fn name_cells<'a>(names: impl IntoIterator<Item = &'a str>) -> usize {
    names.into_iter().map(|name| name.chars().count()).max().unwrap_or(0).clamp(NAME_MIN, NAME_MAX)
}

/// One of `slots` colours for `name`: the same name always gets the same
/// one, on every run and platform (FNV-1a of its bytes).
pub fn colour_slot(name: &str, slots: u8) -> u8 {
    let hash = name.bytes().fold(0x811c_9dc5_u32, |hash, byte| (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193));
    (hash % u32::from(slots.max(1))) as u8
}

/// The sender colour of `name` on the grid, one of [`SENDER_COLOURS`].
pub fn sender_colour(name: &str) -> u8 {
    colour_slot(name, SENDER_COLOURS)
}

/// A name as a shell prompt writes it: lower case, words joined by `-`
/// (`Reading group` → `reading-group`). Characters that are neither
/// letters nor digits become `-`, never two in a row.
pub fn slug(name: &str) -> String {
    let mut out = String::new();
    for ch in name.chars().flat_map(char::to_lowercase) {
        if ch.is_alphanumeric() || ch == '_' {
            out.push(ch);
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    out
}

/// The prompt that names the user and the chat: `sam@reading-group`.
pub fn prompt(user: &str, chat: &str) -> String {
    match (slug(user), slug(chat)) {
        (user, chat) if user.is_empty() => chat,
        (user, chat) if chat.is_empty() => user,
        (user, chat) => format!("{user}@{chat}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_names_are_cut_in_the_middle_keeping_both_ends() {
        assert_eq!(middle_cut("alexander-pavlovsky", NAME_MAX), "alexande…vlovsky");
        assert_eq!(middle_cut("alexander-petrovsky", NAME_MAX), "alexande…trovsky");
        assert_eq!(middle_cut("alexander-pavlovsky", NAME_MAX).chars().count(), NAME_MAX);
        assert_eq!(middle_cut("anna", NAME_MAX), "anna");
        assert_eq!(middle_cut("exactly-sixteen!", NAME_MAX), "exactly-sixteen!", "16 is not cut");
        assert_eq!(middle_cut("seventeen-letters", NAME_MAX), "seventee…letters");
        assert_eq!(middle_cut("Жозефина-Петровна-Иванова", 16), "Жозефина…Иванова", "characters, not bytes");
        assert_eq!(middle_cut("abcdef", 5), "ab…ef");
        assert_eq!(middle_cut("abc", 0), "");
    }

    #[test]
    fn the_name_column_fits_the_longest_name_from_6_to_16() {
        assert_eq!(name_cells(["me", "anna"]), 6);
        assert_eq!(name_cells(["me", "mira", "benedikt"]), 8);
        assert_eq!(name_cells(["alexander-petrovsky"]), 16);
        assert_eq!(name_cells(Vec::<&str>::new()), 6);
        assert_eq!(name_cells(["日本語"]), 6, "counted in characters");
    }

    #[test]
    fn a_name_keeps_its_colour_and_the_colours_spread() {
        assert_eq!(sender_colour("anna"), sender_colour("anna"));
        assert!(sender_colour("alexander-pavlovsky") < SENDER_COLOURS);
        assert_ne!(
            sender_colour("alexander-pavlovsky"),
            sender_colour("alexander-petrovsky"),
            "the two names of the design that share their start are told apart"
        );
        let names = ["anna", "mira", "tomas", "leo", "marta", "dana", "erin", "frank", "bob", "carol", "sam", "alice"];
        let used: std::collections::BTreeSet<u8> = names.iter().map(|name| sender_colour(name)).collect();
        assert!(used.len() >= 5, "a dozen names use most of the six colours: {used:?}");
        assert_eq!(colour_slot("anna", 0), 0, "no slots is one slot");
        // The four-colour palettes keep the slot they always had.
        assert_eq!(colour_slot("anna", 4), {
            let hash = "anna".bytes().fold(0x811c_9dc5_u32, |h, b| (h ^ u32::from(b)).wrapping_mul(0x0100_0193));
            (hash % 4) as u8
        });
    }

    #[test]
    fn prompts_use_lower_case_words_joined_by_hyphens() {
        assert_eq!(slug("Reading group"), "reading-group");
        assert_eq!(slug("  Rust  friends! "), "rust-friends");
        assert_eq!(slug("reading-group"), "reading-group");
        assert_eq!(slug("Анна К."), "анна-к");
        assert_eq!(prompt("Sam", "Reading group"), "sam@reading-group");
        assert_eq!(prompt("", "Reading group"), "reading-group");
        assert_eq!(prompt("sam", ""), "sam");
    }
}
