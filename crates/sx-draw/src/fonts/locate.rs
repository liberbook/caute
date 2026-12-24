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

/// Asks the system's fontconfig, via its `fc-match` tool.
///
/// Running a tool instead of scanning font directories keeps start-up fast
/// (fontconfig maintains its own cache) and honours the user's font
/// configuration. Each distinct query runs once; results are cached by
/// [`super::FontSet`].
#[derive(Debug, Default, Clone, Copy)]
pub struct Fontconfig;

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
            pattern.push_str(&format!(":charset={:x}", ch as u32));
        }
        let output = Command::new("fc-match").args(["-f", "%{file}\n%{index}\n", &pattern]).output().ok()?;
        if !output.status.success() {
            return None;
        }
        let text = String::from_utf8_lossy(&output.stdout);
        let mut lines = text.lines();
        let path = PathBuf::from(lines.next().filter(|l| !l.is_empty())?);
        // The upper half is the number of a named instance of a variable
        // font; those are drawn at their default instance.
        let index = lines.next().and_then(|l| l.trim().parse::<u32>().ok()).unwrap_or(0) & 0xFFFF;
        Some(FontSource::File(FontFile { path, index }))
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
