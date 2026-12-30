//! Names that come from other people, made safe to show and to use as file names.
//!
//! A contact's name, a group's name or a received file's name is chosen by
//! someone else. Bidirectional controls (U+202E turns `gpj.exe` into what
//! reads as `exe.jpg`), zero-width and other invisible format characters, and
//! control characters let that person make the text look like something it is
//! not. These functions take them out.
//!
//! They are stripped, not shown as a visible mark: a name has no legitimate
//! use for them, a mark (such as `�`) would itself have to be drawn by every
//! front end and would make names longer and noisier, and stripping gives the
//! same result in the TUI, the GUI and a file system. What is legitimate is
//! kept: a zero-width joiner and variation selector inside an emoji sequence
//! (👨‍👩‍👧, ❤️) and the tag characters of a flag sequence (🏴󠁧󠁢󠁳󠁣󠁴󠁿).
//!
//! Message bodies are not passed through here; they are the sender's words.

const ZWJ: char = '\u{200D}';
const BLACK_FLAG: char = '\u{1F3F4}';
const CANCEL_TAG: char = '\u{E007F}';

/// A display name or full name as it can be shown: without bidi controls,
/// invisible format characters or control characters, line breaks and tabs
/// turned into spaces, trimmed.
/// A picture from another party, kept only when it is what a profile
/// picture must be: a base64 `data:` URI of a common image type, of a
/// reasonable size. Anything else is dropped rather than shown.
pub fn picture(image: Option<&str>) -> Option<String> {
    const MAX: usize = 512 * 1024;
    let image = image?.trim();
    let allowed = ["data:image/png;base64,", "data:image/jpeg;base64,", "data:image/jpg;base64,", "data:image/webp;base64,", "data:image/gif;base64,"];
    let ok = image.len() <= MAX
        && allowed.iter().any(|start| image.starts_with(start))
        && image.split_once(',').is_some_and(|(_, data)| !data.is_empty() && data.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'=' | b'\n' | b'\r')));
    ok.then(|| image.to_owned())
}

pub fn display_name(name: &str) -> String {
    clean(name).trim().to_owned()
}

/// A received file's name as it can be shown and used as the last part of a
/// path: cleaned as [`display_name`], and further
/// - path separators (`/`, `\`) and NUL become `_`, so it names one file in
///   the folder it is put in;
/// - `.` and `..` (and an empty name) become `file`;
/// - a leading `-` becomes `_`, so the name is never read as an option by a
///   program it is handed to;
/// - it is cut to at most 255 bytes, the usual file system limit, keeping the
///   extension when it is short.
pub fn file_name(name: &str) -> String {
    let cleaned: String =
        display_name(name).chars().map(|c| if matches!(c, '/' | '\\' | '\0') { '_' } else { c }).collect();
    let mut name = cleaned.trim().to_owned();
    if name.is_empty() || name.chars().all(|c| c == '.') {
        return "file".to_owned();
    }
    if name.starts_with('-') {
        name.replace_range(0..1, "_");
    }
    shorten(name, 255)
}

fn shorten(name: String, max: usize) -> String {
    if name.len() <= max {
        return name;
    }
    let extension = name.rfind('.').map(|dot| &name[dot..]).filter(|ext| ext.len() <= 16).unwrap_or("");
    let mut end = max - extension.len();
    while !name.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}{extension}", &name[..end])
}

fn clean(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        // A flag tag sequence: black flag, tag letters, cancel tag.
        if c == BLACK_FLAG {
            let run = chars[i + 1..].iter().take_while(|t| is_tag(**t)).count();
            if run >= 2 && chars[i + run] == CANCEL_TAG {
                out.extend(&chars[i..=i + run]);
                i += run + 1;
                continue;
            }
        }
        let previous = out.chars().last();
        let next = chars.get(i + 1).copied();
        match c {
            ZWJ => {
                // The emoji before it may carry a variation selector (🏳️‍🌈, ❤️‍🔥).
                let joined = out.chars().rev().find(|c| *c != '\u{FE0F}');
                if joined.is_some_and(is_emoji) && next.is_some_and(is_emoji) {
                    out.push(c);
                }
            }
            '\u{FE0E}' | '\u{FE0F}' => {
                if previous.is_some_and(|p| is_emoji(p) || p.is_ascii_digit() || p == '#' || p == '*') {
                    out.push(c);
                }
            }
            '\n' | '\r' | '\t' | '\u{2028}' | '\u{2029}' | '\u{85}' => out.push(' '),
            c if c.is_control() || is_invisible_format(c) => {}
            c => out.push(c),
        }
        i += 1;
    }
    out
}

fn is_tag(c: char) -> bool {
    ('\u{E0020}'..='\u{E007F}').contains(&c)
}

/// Format (Cf) characters, variation selectors and other characters that
/// draw nothing but change how text around them reads.
fn is_invisible_format(c: char) -> bool {
    matches!(c,
        '\u{00AD}' | '\u{034F}' | '\u{061C}' | '\u{0600}'..='\u{0605}' | '\u{06DD}' | '\u{070F}'
        | '\u{0890}'..='\u{0891}' | '\u{08E2}' | '\u{115F}' | '\u{1160}' | '\u{17B4}' | '\u{17B5}'
        | '\u{180B}'..='\u{180F}' | '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}'
        | '\u{2060}'..='\u{206F}' | '\u{3164}' | '\u{FE00}'..='\u{FE0F}' | '\u{FEFF}' | '\u{FFA0}'
        | '\u{FFF0}'..='\u{FFFB}' | '\u{110BD}' | '\u{110CD}' | '\u{13430}'..='\u{1343F}'
        | '\u{1BCA0}'..='\u{1BCA3}' | '\u{1D173}'..='\u{1D17A}' | '\u{E0000}'..='\u{E0FFF}')
}

/// Close enough to Unicode's Extended_Pictographic plus emoji modifiers to
/// decide whether a joiner or variation selector belongs to an emoji.
fn is_emoji(c: char) -> bool {
    matches!(c,
        '\u{00A9}' | '\u{00AE}' | '\u{203C}' | '\u{2049}' | '\u{2122}' | '\u{2139}'
        | '\u{2194}'..='\u{21AA}' | '\u{231A}'..='\u{23FF}' | '\u{24C2}' | '\u{25AA}'..='\u{25FE}'
        | '\u{2600}'..='\u{27BF}' | '\u{2934}' | '\u{2935}' | '\u{2B05}'..='\u{2B55}' | '\u{3030}'
        | '\u{303D}' | '\u{3297}' | '\u{3299}' | '\u{1F000}'..='\u{1FAFF}')
        || c == '\u{20E3}'
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_data_uris_of_pictures_are_kept() {
        assert_eq!(picture(Some("data:image/png;base64,iVBORw0K")).as_deref(), Some("data:image/png;base64,iVBORw0K"));
        assert_eq!(picture(Some("https://example.com/a.png")), None);
        assert_eq!(picture(Some("data:text/html;base64,PGI+")), None);
        assert_eq!(picture(Some("data:image/png;base64,<script>")), None);
        assert_eq!(picture(Some("data:image/png;base64,")), None);
        assert_eq!(picture(None), None);
    }

    #[test]
    fn bidi_controls_are_stripped() {
        assert_eq!(display_name("bob\u{202E}gpj.exe"), "bobgpj.exe");
        for c in ['\u{200E}', '\u{200F}', '\u{202A}', '\u{202D}', '\u{2066}', '\u{2069}', '\u{061C}'] {
            assert_eq!(display_name(&format!("a{c}b")), "ab", "{:X}", c as u32);
        }
    }

    #[test]
    fn invisible_and_control_characters_are_stripped() {
        for c in ['\u{200B}', '\u{200C}', '\u{2060}', '\u{2064}', '\u{FEFF}', '\u{00AD}', '\u{180E}', '\u{E0041}', '\u{FE0F}', '\u{1}', '\u{7F}', '\u{9B}'] {
            assert_eq!(display_name(&format!("a{c}b")), "ab", "{:X}", c as u32);
        }
        assert_eq!(display_name("a\u{200D}b"), "ab");
        assert_eq!(display_name(" two\nlines\t"), "two lines");
    }

    #[test]
    fn emoji_sequences_are_kept() {
        for emoji in ["👨\u{200D}👩\u{200D}👧", "🏳\u{FE0F}\u{200D}🌈", "❤\u{FE0F}\u{200D}🔥", "❤\u{FE0F}", "1\u{FE0F}\u{20E3}", "🏴\u{E0067}\u{E0062}\u{E0073}\u{E0063}\u{E0074}\u{E007F}", "👍🏽"] {
            assert_eq!(display_name(&format!("x {emoji}")), format!("x {emoji}"));
        }
        // A broken tag run is not a flag.
        assert_eq!(display_name("🏴\u{E0067}\u{E0062}"), "🏴");
    }

    #[test]
    fn ordinary_names_are_unchanged() {
        for name in ["Alice", "Ålesund Ünïcødé", "Иван", "李雷", "مرحبا", "שלום"] {
            assert_eq!(display_name(name), name);
        }
    }

    #[test]
    fn file_names_name_one_file() {
        assert_eq!(file_name("photo\u{202E}gpj.exe"), "photogpj.exe");
        assert_eq!(file_name("../../etc/passwd"), ".._.._etc_passwd");
        assert_eq!(file_name("a\\b"), "a_b");
        assert_eq!(file_name(".."), "file");
        assert_eq!(file_name("."), "file");
        assert_eq!(file_name("\u{200B}"), "file");
        assert_eq!(file_name("-rf"), "_rf");
        assert_eq!(file_name("report.pdf"), "report.pdf");
        let long = file_name(&format!("{}.jpg", "é".repeat(300)));
        assert!(long.len() <= 255 && long.ends_with(".jpg"));
    }
}
