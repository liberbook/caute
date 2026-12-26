use std::cell::{Cell, OnceCell};
use std::path::PathBuf;
use std::process::Command;

/// What kind of font file is wanted.
#[derive(Debug, Clone, Copy)]
pub struct FontQuery<'a> {
    /// Family name or a generic name (`sans-serif`, `monospace`, `emoji`).
    pub family: &'a str,
    pub bold: bool,
    pub italic: bool,
    /// If set, prefer a font that contains this character.
    pub covering: Option<char>,
}

/// A face inside a font file.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct FontFile {
    pub path: PathBuf,
    /// Face index for collections (`.ttc`); 0 otherwise.
    pub index: u32,
}

/// A font that is part of the program itself rather than a file.
#[derive(Clone, Copy)]
pub struct EmbeddedFont {
    /// Identifies the font; two embedded fonts are the same if their
    /// names are.
    pub name: &'static str,
    pub data: &'static [u8],
}

impl PartialEq for EmbeddedFont {
    fn eq(&self, other: &Self) -> bool {
        self.name == other.name
    }
}

impl Eq for EmbeddedFont {}

impl std::hash::Hash for EmbeddedFont {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.name.hash(state);
    }
}

impl std::fmt::Debug for EmbeddedFont {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "EmbeddedFont({}, {} bytes)", self.name, self.data.len())
    }
}

/// Where the data of a font face comes from.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum FontSource {
    File(FontFile),
    Embedded(EmbeddedFont),
}

impl FontSource {
    /// The file, for a font that is one.
    pub fn file(&self) -> Option<&FontFile> {
        match self {
            FontSource::File(file) => Some(file),
            FontSource::Embedded(_) => None,
        }
    }
}

/// Finds fonts. Separate from loading and rasterising so the lookup
/// strategy can be replaced (bundled fonts, another platform, tests).
///
/// Returning `None` means "not mine": a locator may answer only some
/// queries and leave the rest to the next one in a [`Chain`].
pub trait FontLocator {
    fn locate(&self, query: &FontQuery<'_>) -> Option<FontSource>;
}

/// Two locators as one: the first is asked, and the second only for what
/// the first does not provide. Chains nest, so any number can be lined up.
#[derive(Debug, Clone, Copy, Default)]
pub struct Chain<A, B>(pub A, pub B);

impl<A: FontLocator, B: FontLocator> FontLocator for Chain<A, B> {
    fn locate(&self, query: &FontQuery<'_>) -> Option<FontSource> {
        self.0.locate(query).or_else(|| self.1.locate(query))
    }
}

/// After this many questions for a font with some character, one more
/// question gets the coverage of all fonts, and the rest is answered here.
const COVERING_LAUNCHES: u32 = 16;

/// Asks the system's fontconfig, via its `fc-match` tool.
///
/// Running a tool instead of scanning font directories keeps start-up fast
/// (fontconfig maintains its own cache) and honours the user's font
/// configuration. Each distinct query runs once; results are cached by
/// [`super::FontSet`].
///
/// The characters come from messages, so their number is the sender's
/// choice. A process launch for each (~15 ms) would hold the window for a
/// minute: see [`COVERING_LAUNCHES`].
#[derive(Debug, Default)]
pub struct Fontconfig {
    covering_launches: Cell<u32>,
    /// The fonts to fall back to, best first, once they were asked for.
    fallbacks: OnceCell<Vec<Coverage>>,
}

/// A font and the characters it has, as ascending inclusive ranges.
#[derive(Debug)]
struct Coverage {
    file: FontFile,
    ranges: Vec<(u32, u32)>,
}

impl Coverage {
    fn has(&self, ch: char) -> bool {
        let ch = ch as u32;
        let next = self.ranges.partition_point(|&(first, _)| first <= ch);
        next.checked_sub(1).is_some_and(|at| ch <= self.ranges[at].1)
    }

    /// One line of `fc-match -f "%{file}\t%{index}\t%{charset}\n"`; the
    /// characters are hexadecimal ranges such as `20-7e a0 1f600-1f64f`.
    fn parse(line: &str) -> Option<Self> {
        let mut fields = line.split('\t');
        let file = font_file(fields.next()?, fields.next()?)?;
        let hex = |digits: &str| u32::from_str_radix(digits, 16).ok();
        let ranges = fields.next()?.split_whitespace().filter_map(|range| {
            let (first, last) = range.split_once('-').unwrap_or((range, range));
            Some((hex(first)?, hex(last)?))
        });
        Some(Self { file, ranges: ranges.collect() })
    }
}

fn font_file(path: &str, index: &str) -> Option<FontFile> {
    // The upper half is the number of a named instance of a variable
    // font; those are drawn at their default instance.
    let index = index.trim().parse::<u32>().unwrap_or(0) & 0xFFFF;
    (!path.is_empty()).then(|| FontFile { path: PathBuf::from(path), index })
}

fn fc_match(arguments: &[&str]) -> Option<String> {
    let output = Command::new("fc-match").args(arguments).output().ok()?;
    output.status.success().then(|| String::from_utf8_lossy(&output.stdout).into_owned())
}

impl FontLocator for Fontconfig {
    fn locate(&self, query: &FontQuery<'_>) -> Option<FontSource> {
        // Family names are data: strip everything fontconfig's pattern
        // syntax treats specially.
        let mut pattern: String =
            query.family.chars().filter(|c| c.is_alphanumeric() || matches!(c, ' ' | '-')).collect();
        pattern = pattern.replace('-', "\\-");
        if query.bold {
            pattern.push_str(":bold");
        }
        if query.italic {
            pattern.push_str(":italic");
        }
        if let Some(ch) = query.covering {
            if self.covering_launches.get() >= COVERING_LAUNCHES {
                let fallbacks = self.fallbacks.get_or_init(|| {
                    // Sorted, without the fonts that add no character.
                    let list = fc_match(&["-s", "-f", "%{file}\t%{index}\t%{charset}\n", &pattern]);
                    list.unwrap_or_default().lines().filter_map(Coverage::parse).collect()
                });
                let font = fallbacks.iter().find(|font| font.has(ch))?;
                return Some(FontSource::File(font.file.clone()));
            }
            self.covering_launches.set(self.covering_launches.get() + 1);
            pattern.push_str(&format!(":charset={:x}", ch as u32));
        }
        let text = fc_match(&["-f", "%{file}\n%{index}\n", &pattern])?;
        let mut lines = text.lines();
        font_file(lines.next()?, lines.next().unwrap_or("0")).map(FontSource::File)
    }
}

/// Where the on-disk font lookup cache of this program is kept, and the
/// paths whose modification invalidates it (font directories and
/// fontconfig settings). `None` without a home directory.
pub fn system_font_cache() -> Option<(PathBuf, Vec<PathBuf>)> {
    let home = std::env::var_os("HOME").map(PathBuf::from)?;
    let cache = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| home.join(".cache"));
    let watched = vec![
        PathBuf::from("/etc/fonts"),
        PathBuf::from("/etc/fonts/conf.d"),
        PathBuf::from("/usr/share/fonts"),
        PathBuf::from("/usr/local/share/fonts"),
        home.join(".config/fontconfig"),
        home.join(".config/fontconfig/fonts.conf"),
        home.join(".local/share/fonts"),
        home.join(".fonts"),
    ];
    Some((cache.join("simplex-lite/fonts.tsv"), watched))
}

impl<L: FontLocator + ?Sized> FontLocator for Box<L> {
    fn locate(&self, query: &FontQuery<'_>) -> Option<FontSource> {
        (**self).locate(query)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_coverage_of_a_font_is_read_from_its_line() {
        let font = Coverage::parse("/fonts/a b.ttc\t65538\t20-7e a0 1f600-1f64f").unwrap();
        assert_eq!(font.file, FontFile { path: "/fonts/a b.ttc".into(), index: 2 });
        for (ch, has) in [(' ', true), ('~', true), ('\u{7f}', false), ('\u{a0}', true), ('\u{a1}', false)] {
            assert_eq!(font.has(ch), has, "{ch:?}");
        }
        assert!(font.has('\u{1F600}') && !font.has('\u{1F650}') && !font.has('\u{1}'));
        assert!(Coverage::parse("").is_none());
        assert!(!Coverage::parse("/fonts/none.ttf\t0\t").unwrap().has('a'));
    }

    /// Needs fontconfig; passes without it as well.
    #[test]
    fn characters_beyond_the_first_ones_start_no_program_and_still_find_their_font() {
        let query = |ch| FontQuery { family: "sans-serif", bold: false, italic: false, covering: Some(ch) };
        let asked = Fontconfig::default();
        for ch in ('\u{4E00}'..).take(200) {
            asked.locate(&query(ch));
        }
        assert_eq!(asked.covering_launches.get(), COVERING_LAUNCHES);
        // Whichever way it is found, a common character has a font.
        for ch in ['a', 'Я', '→'] {
            assert_eq!(asked.locate(&query(ch)).is_some(), Fontconfig::default().locate(&query(ch)).is_some());
        }
        // A noncharacter is in no font, and nothing is offered for it.
        assert!(asked.locate(&query('\u{10FFFF}')).is_none());
    }
}
