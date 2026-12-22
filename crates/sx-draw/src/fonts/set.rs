use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};
use std::rc::Rc;

use ab_glyph::{point, Font, FontArc, FontRef, FontVec, GlyphId, GlyphImageFormat, PxScale};

use super::locate::{system_font_cache, FontLocator, FontQuery, FontSource, Fontconfig};
use super::{
    CachedLocator, EmojiBitmap, Family, FontKey, FontMetrics, GlyphBitmap, GlyphSource, VMetrics, SUBPIXEL_STEPS,
};
use crate::image::{premultiply, scale, Bitmap};

/// Drop all cached glyph masks once they take this many bytes. Simple and
/// bounded; a full window of text needs a few hundred kilobytes.
const GLYPH_CACHE_BYTES: usize = 4 * 1024 * 1024;
/// The same for scaled colour emoji (4 bytes per pixel).
const EMOJI_CACHE_BYTES: usize = 8 * 1024 * 1024;
/// Glyph sizes are cached in steps of 1/4 px.
const SIZE_STEPS: f32 = 4.0;

/// The font family names to use for each generic family.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FontNames {
    pub sans: String,
    pub mono: String,
    /// The colour emoji font.
    pub emoji: String,
}

impl Default for FontNames {
    fn default() -> Self {
        Self { sans: "sans-serif".into(), mono: "monospace".into(), emoji: "emoji".into() }
    }
}

/// Characters below this code point (Latin, Greek, Cyrillic) are cached in
/// a flat array instead of a hash map: one indexed load per character on
/// the hottest path of layout.
const DIRECT_CHARS: usize = 0x530;
/// Forget cached kerning pairs of a face beyond this many.
const KERN_CACHE_LIMIT: usize = 16_384;

/// A minimal multiplicative hasher for the small integer keys used here.
/// The default SipHash defends against hostile keys, which glyph ids are
/// not, and it dominated layout time when profiled.
#[derive(Default)]
struct FastHasher(u64);

impl Hasher for FastHasher {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.write_u64(u64::from(byte));
        }
    }
    fn write_u8(&mut self, value: u8) {
        self.write_u64(u64::from(value));
    }
    fn write_u16(&mut self, value: u16) {
        self.write_u64(u64::from(value));
    }
    fn write_u32(&mut self, value: u32) {
        self.write_u64(u64::from(value));
    }
    fn write_u64(&mut self, value: u64) {
        self.0 = (self.0.rotate_left(5) ^ value).wrapping_mul(0x517c_c1b7_2722_0a95);
    }
}

type FastMap<K, V> = HashMap<K, V, BuildHasherDefault<FastHasher>>;

/// One loaded font face.
struct Face {
    font: FontArc,
    units_per_em: f32,
    /// Kerning in em by `(left glyph << 16) | right glyph`.
    kerning: FastMap<u32, f32>,
    /// Read for the emoji font only.
    ligatures: Ligatures,
}

/// The ligature substitutions of a font: which runs of glyphs are drawn
/// as one. This is how an emoji font says that two regional indicators
/// are a flag, that a hand and a skin tone are one hand, and that people
/// joined by zero-width joiners are a family. ab_glyph does not look at
/// this table and there is no shaping engine here, so the little that
/// emoji need is read directly.
#[derive(Default)]
struct Ligatures {
    /// By first glyph, longest first, so that the fullest match wins.
    by_first: FastMap<u16, Vec<Ligature>>,
}

/// The glyphs that must follow the first one, and the glyph drawn for
/// the whole run.
type Ligature = (Box<[u16]>, u16);

/// Refuse tables that claim more entries than any real font has.
const MAX_LIGATURES: usize = 100_000;

impl Ligatures {
    fn read(data: &[u8], index: u32) -> Self {
        use ttf_parser::gsub::SubstitutionSubtable;
        use ttf_parser::opentype_layout::Coverage;

        let mut by_first: FastMap<u16, Vec<Ligature>> = FastMap::default();
        let mut count = 0;
        let face = ttf_parser::Face::parse(data, index).ok();
        let lookups = face.as_ref().and_then(|face| face.tables().gsub).map(|gsub| gsub.lookups);
        for lookup in lookups.into_iter().flatten() {
            for subtable in lookup.subtables.into_iter::<SubstitutionSubtable<'_>>() {
                let SubstitutionSubtable::Ligature(table) = subtable else {
                    continue;
                };
                let firsts: Vec<u16> = match table.coverage {
                    Coverage::Format1 { glyphs } => glyphs.into_iter().map(|glyph| glyph.0).collect(),
                    Coverage::Format2 { records } => {
                        records.into_iter().flat_map(|record| record.start.0..=record.end.0).collect()
                    }
                };
                for (first, set) in firsts.into_iter().zip(table.ligature_sets) {
                    for ligature in set {
                        count += 1;
                        if count > MAX_LIGATURES {
                            return Self { by_first };
                        }
                        let rest: Box<[u16]> = ligature.components.into_iter().map(|glyph| glyph.0).collect();
                        by_first.entry(first).or_default().push((rest, ligature.glyph.0));
                    }
                }
            }
        }
        for candidates in by_first.values_mut() {
            candidates.sort_by_key(|(rest, _)| std::cmp::Reverse(rest.len()));
        }
        Self { by_first }
    }

    /// Replace every run of glyphs that has a ligature by it. The flag
    /// of each glyph says whether it is "glue" (a joiner, a skin tone);
    /// a ligature never is.
    fn apply(&self, glyphs: &mut Vec<(u16, bool)>) {
        if self.by_first.is_empty() {
            return;
        }
        // A result may itself start a longer sequence (a couple joined
        // to a child): go over the run until nothing changes.
        for _ in 0..4 {
            let mut changed = false;
            let mut at = 0;
            while at < glyphs.len() {
                let found = self.by_first.get(&glyphs[at].0).and_then(|candidates| {
                    candidates.iter().find(|(rest, _)| {
                        glyphs.len() - at > rest.len()
                            && glyphs[at + 1..=at + rest.len()].iter().map(|(glyph, _)| glyph).eq(rest.iter())
                    })
                });
                if let Some((rest, result)) = found {
                    glyphs.splice(at..=at + rest.len(), [(*result, false)]);
                    changed = true;
                }
                at += 1;
            }
            if !changed {
                break;
            }
        }
    }
}

impl Face {
    fn kerning(&mut self, left: GlyphId, right: GlyphId) -> f32 {
        let key = (u32::from(left.0) << 16) | u32::from(right.0);
        if let Some(&known) = self.kerning.get(&key) {
            return known;
        }
        if self.kerning.len() >= KERN_CACHE_LIMIT {
            self.kerning.clear();
        }
        let value = self.font.kern_unscaled(left, right) / self.units_per_em;
        self.kerning.insert(key, value);
        value
    }
}

/// What is known about one character in one font key.
#[derive(Clone, Copy)]
enum Slot {
    Unknown,
    /// Looked up before: `None` means no font can be loaded at all.
    Known(Option<Resolved>),
}

/// Character lookups for one [`FontKey`].
struct CharCache {
    direct: Box<[Slot]>,
    others: FastMap<char, Option<Resolved>>,
}

impl CharCache {
    fn new() -> Self {
        Self { direct: vec![Slot::Unknown; DIRECT_CHARS].into_boxed_slice(), others: FastMap::default() }
    }

    fn get(&self, ch: char) -> Slot {
        match self.direct.get(ch as usize) {
            Some(&slot) => slot,
            None => self.others.get(&ch).map_or(Slot::Unknown, |&resolved| Slot::Known(resolved)),
        }
    }

    fn set(&mut self, ch: char, resolved: Option<Resolved>) {
        match self.direct.get_mut(ch as usize) {
            Some(slot) => *slot = Slot::Known(resolved),
            None => {
                self.others.insert(ch, resolved);
            }
        }
    }
}

/// After this many characters of a block of 256 that no installed font
/// has, the system is not asked about the rest of the block.
const UNCOVERED_LIMIT: u8 = 4;

/// Number of distinct [`FontKey`]s: 2 families x bold x italic.
const KEY_COUNT: usize = 8;

fn key_index(key: FontKey) -> usize {
    (key.family as usize) * 4 + usize::from(key.bold) * 2 + usize::from(key.italic)
}

/// The face has no bold of its own: thicken the regular glyphs.
const SYNTH_BOLD: u8 = 1;
/// The face has no italic of its own: slant the upright glyphs.
const SYNTH_ITALIC: u8 = 2;

/// Where a character's glyph comes from, and how wide it is.
#[derive(Clone, Copy)]
struct Resolved {
    face: u16,
    glyph: GlyphId,
    /// Advance in em; multiply by the font size.
    advance: f32,
    /// `SYNTH_*` bits.
    synth: u8,
}

#[derive(PartialEq, Eq, Hash)]
struct GlyphKey {
    face: u16,
    glyph: u16,
    size: u16,
    subpixel: u8,
    synth: u8,
}

/// One picture of the emoji font.
#[derive(Clone, Copy)]
struct EmojiGlyph {
    glyph: GlyphId,
    advance: f32,
}

#[derive(Default)]
struct State {
    faces: Vec<Face>,
    face_by_source: HashMap<FontSource, Option<u16>>,
    /// The configured face for each key (`None`: could not be loaded),
    /// with the styles that have to be synthesised.
    primary: HashMap<FontKey, Option<(u16, u8)>>,
    /// Faces loaded to cover characters the primary faces lack. Always
    /// the regular style, shared by every key (see `resolve_uncached`).
    fallbacks: Vec<u16>,
    /// By block of 256 code points: how many of its characters were
    /// found in no installed font.
    uncovered_blocks: FastMap<u32, u8>,
    characters: [Option<Box<CharCache>>; KEY_COUNT],
    glyphs: FastMap<GlyphKey, Option<Rc<GlyphBitmap>>>,
    glyph_bytes: usize,
    /// The colour emoji face; outer `None`: not looked for yet.
    emoji_face: Option<Option<u16>>,
    /// What each emoji cluster seen so far is drawn with.
    emoji_clusters: HashMap<Box<str>, Option<Rc<[EmojiGlyph]>>>,
    emoji: FastMap<(u16, u16), Option<Rc<EmojiBitmap>>>,
    emoji_bytes: usize,
}

/// The program's fonts: implements [`FontMetrics`] and [`GlyphSource`].
///
/// Faces are loaded lazily - a window that never shows bold monospace or
/// an emoji never loads those files. The type is single-threaded by design
/// (`RefCell` caches), which matches how a UI uses it and avoids locking
/// on the hottest path.
pub struct FontSet {
    locator: Box<dyn FontLocator>,
    names: FontNames,
    state: RefCell<State>,
}

impl std::fmt::Debug for FontSet {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let state = self.state.borrow();
        f.debug_struct("FontSet")
            .field("names", &self.names)
            .field("faces", &state.faces.len())
            .field("cached_glyphs", &state.glyphs.len())
            .field("glyph_bytes", &state.glyph_bytes)
            .field("emoji_bytes", &state.emoji_bytes)
            .finish()
    }
}

impl FontSet {
    /// Fonts chosen by the system's fontconfig, with its answers cached
    /// on disk (see [`system_font_cache`]) so that later starts do not
    /// have to ask again.
    pub fn system() -> Self {
        match system_font_cache() {
            Some((path, watched)) => {
                Self::new(CachedLocator::new(Fontconfig, path, &watched), FontNames::default())
            }
            None => Self::new(Fontconfig, FontNames::default()),
        }
    }

    pub fn new(locator: impl FontLocator + 'static, names: FontNames) -> Self {
        Self { locator: Box::new(locator), names, state: RefCell::new(State::default()) }
    }

    /// Whether any font for ordinary text could be loaded.
    pub fn is_usable(&self) -> bool {
        self.resolve(FontKey::SANS, 'a').is_some()
    }

    /// Bytes held by the glyph and emoji caches (both are bounded).
    pub fn cache_bytes(&self) -> usize {
        let state = self.state.borrow();
        state.glyph_bytes + state.emoji_bytes
    }

    fn family_name(&self, family: Family) -> &str {
        match family {
            Family::Sans => &self.names.sans,
            Family::Mono => &self.names.mono,
        }
    }

    /// Locate and load a face, remembering failures so they are not retried.
    fn load(&self, state: &mut State, query: &FontQuery<'_>) -> Option<u16> {
        self.load_with(state, query, false)
    }

    /// `ligatures`: also read the font's ligature table (see [`Ligatures`]).
    fn load_with(&self, state: &mut State, query: &FontQuery<'_>, ligatures: bool) -> Option<u16> {
        let source = self.locator.locate(query)?;
        if let Some(&known) = state.face_by_source.get(&source) {
            return known;
        }
        let read = |data: &[u8], index: u32| if ligatures { Ligatures::read(data, index) } else { Ligatures::default() };
        let font = match &source {
            FontSource::File(file) => std::fs::read(&file.path).ok().and_then(|data| {
                // Of a collection only the face in use is kept.
                let (data, index) = match face_only(&data, file.index) {
                    Some(alone) => (alone, 0),
                    None => (data, file.index),
                };
                let ligatures = read(&data, index);
                let font = FontVec::try_from_vec_and_index(data, index).ok()?;
                Some((FontArc::new(font), ligatures))
            }),
            // Used where it lies in the program's own memory: no copy.
            FontSource::Embedded(embedded) => FontRef::try_from_slice(embedded.data)
                .ok()
                .map(|font| (FontArc::new(font), read(embedded.data, 0))),
        };
        let loaded = font.and_then(|(font, ligatures)| {
            let units_per_em = font.units_per_em().filter(|u| *u > 0.0)?;
            state.faces.push(Face { font, units_per_em, kerning: FastMap::default(), ligatures });
            u16::try_from(state.faces.len() - 1).ok()
        });
        state.face_by_source.insert(source, loaded);
        loaded
    }

    fn primary(&self, state: &mut State, key: FontKey) -> Option<(u16, u8)> {
        if let Some(&face) = state.primary.get(&key) {
            return face;
        }
        let family = self.family_name(key.family);
        let query = |bold, italic| FontQuery { family, bold, italic, covering: None };
        let face = self.load(state, &query(key.bold, key.italic)).map(|face| {
            // Asked for bold and got the same file as without: the family
            // has no bold face, so it is imitated. The same for italic.
            let mut synth = 0;
            if key.bold && self.load(state, &query(false, key.italic)) == Some(face) {
                synth |= SYNTH_BOLD;
            }
            if key.italic && self.load(state, &query(key.bold, false)) == Some(face) {
                synth |= SYNTH_ITALIC;
            }
            (face, synth)
        });
        state.primary.insert(key, face);
        face
    }

    /// Find the face and glyph for a character, falling back to other fonts
    /// when the configured one does not have it.
    fn resolve(&self, key: FontKey, ch: char) -> Option<Resolved> {
        self.resolve_in(&mut self.state.borrow_mut(), key, ch)
    }

    /// [`FontSet::resolve`] for callers that already hold the state, so a
    /// whole string costs one borrow.
    fn resolve_in(&self, state: &mut State, key: FontKey, ch: char) -> Option<Resolved> {
        let index = key_index(key);
        if let Some(Slot::Known(resolved)) = state.characters[index].as_ref().map(|cache| cache.get(ch)) {
            return resolved;
        }
        let resolved = self.resolve_uncached(state, key, ch);
        state.characters[index].get_or_insert_with(|| Box::new(CharCache::new())).set(ch, resolved);
        resolved
    }

    fn resolve_uncached(&self, state: &mut State, key: FontKey, ch: char) -> Option<Resolved> {
        let (primary, synth) = self.primary(state, key)?;
        let lookup = |state: &State, face: u16| {
            let glyph = state.faces[face as usize].font.glyph_id(ch);
            (glyph.0 != 0).then_some((face, glyph))
        };
        let resolved = |state: &State, (face, glyph): (u16, GlyphId), synth: u8| {
            let data = &state.faces[face as usize];
            Resolved { face, glyph, advance: data.font.h_advance_unscaled(glyph) / data.units_per_em, synth }
        };
        if let Some(found) = lookup(state, primary) {
            return Some(resolved(state, found, synth));
        }
        // Another font has to supply the character. Fallback fonts are
        // loaded in their regular style only, whatever style is asked
        // for, and bold and italic are imitated on them: a CJK font is
        // some 20 MB in memory per weight, and one is enough.
        let block = ch as u32 >> 8;
        let found = state.fallbacks.clone().into_iter().find_map(|face| lookup(state, face)).or_else(|| {
            // No installed font had several neighbouring characters
            // either: asking again for each one would cost a process
            // launch per character of a text in a script nothing covers.
            if state.uncovered_blocks.get(&block).is_some_and(|misses| *misses >= UNCOVERED_LIMIT) {
                return None;
            }
            // Ask the system for any font that has this character.
            let query =
                FontQuery { family: &self.names.sans, bold: false, italic: false, covering: Some(ch) };
            let found = self.load(state, &query).and_then(|face| {
                let found = lookup(state, face)?;
                if !state.fallbacks.contains(&face) {
                    state.fallbacks.push(face);
                }
                Some(found)
            });
            if found.is_none() {
                *state.uncovered_blocks.entry(block).or_insert(0) += 1;
            }
            found
        });
        let imitated = if key.bold { SYNTH_BOLD } else { 0 } | if key.italic { SYNTH_ITALIC } else { 0 };
        Some(match found {
            Some(found) => resolved(state, found, imitated),
            // Nothing has it: use the primary face's "missing glyph" box.
            None => resolved(state, (primary, GlyphId(0)), synth),
        })
    }

    fn emoji_face(&self, state: &mut State) -> Option<u16> {
        if let Some(known) = state.emoji_face {
            return known;
        }
        let query = FontQuery { family: &self.names.emoji, bold: false, italic: false, covering: None };
        let face = self.load_with(state, &query, true).filter(|&face| {
            // Only a font with embedded pictures is of use here; any other
            // answer (fontconfig always answers something) is ordinary text.
            let font = &state.faces[face as usize].font;
            let probe = font.glyph_id('\u{1F600}');
            probe.0 != 0 && font.glyph_raster_image2(probe, u16::MAX).is_some()
        });
        state.emoji_face = Some(face);
        face
    }

    /// The pictures an emoji cluster is drawn with: one if the font knows
    /// the sequence, otherwise one per part it does know. `None` if any
    /// visible part has no picture; the cluster is then ordinary text.
    fn emoji_cluster(&self, state: &mut State, cluster: &str) -> Option<Rc<[EmojiGlyph]>> {
        if let Some(known) = state.emoji_clusters.get(cluster) {
            return known.clone();
        }
        let found = self.emoji_face(state).and_then(|face| {
            let data = &state.faces[face as usize];
            // Variation selectors only say "as emoji", which is what
            // happens here anyway.
            let mut glyphs: Vec<(u16, bool)> = cluster
                .chars()
                .filter(|ch| !matches!(ch, '\u{fe00}'..='\u{fe0f}'))
                .map(|ch| (data.font.glyph_id(ch).0, is_emoji_glue(ch)))
                .collect();
            data.ligatures.apply(&mut glyphs);
            // Glue the font did not use (a combination it has no
            // picture for) is not drawn; the parts are.
            glyphs.retain(|(_, glue)| !glue);
            let pictures: Option<Vec<EmojiGlyph>> = glyphs
                .iter()
                .map(|&(glyph, _)| {
                    let glyph = GlyphId(glyph);
                    let image = data.font.glyph_raster_image2(glyph, u16::MAX).filter(|_| glyph.0 != 0)?;
                    matches!(image.format, GlyphImageFormat::Png).then(|| EmojiGlyph {
                        glyph,
                        advance: data.font.h_advance_unscaled(glyph) / data.units_per_em,
                    })
                })
                .collect();
            pictures.filter(|pictures| !pictures.is_empty()).map(Rc::from)
        });
        if state.emoji_clusters.len() >= EMOJI_CLUSTER_LIMIT {
            state.emoji_clusters.clear();
        }
        state.emoji_clusters.insert(cluster.into(), found.clone());
        found
    }
}

/// Forget what clusters resolve to beyond this many (they are cheap to
/// find again).
const EMOJI_CLUSTER_LIMIT: usize = 8192;

/// Parts of an emoji cluster that modify or join its neighbours and are
/// not drawn on their own: joiners, skin tones, tags, the keycap mark.
fn is_emoji_glue(ch: char) -> bool {
    matches!(ch as u32, 0x200D | 0x1F3FB..=0x1F3FF | 0xE0020..=0xE007F | 0x20E3)
}

/// Characters that take no space and draw nothing.
fn is_invisible(ch: char) -> bool {
    matches!(ch, '\u{ad}' | '\u{200b}'..='\u{200f}' | '\u{2060}' | '\u{feff}' | '\u{fe00}'..='\u{fe0f}'
        | '\u{e0000}'..='\u{e0fff}')
        || ch.is_control()
}

impl FontMetrics for FontSet {
    fn v_metrics(&self, font: FontKey, px: f32) -> VMetrics {
        let state = &mut *self.state.borrow_mut();
        match self.primary(state, font) {
            Some((face, _)) => {
                let face = &state.faces[face as usize];
                let scale = px / face.units_per_em;
                VMetrics {
                    ascent: face.font.ascent_unscaled() * scale,
                    descent: -face.font.descent_unscaled() * scale,
                }
            }
            // No usable font at all: plausible numbers keep layout sane.
            None => VMetrics { ascent: px * 0.8, descent: px * 0.2 },
        }
    }

    fn advance(&self, font: FontKey, px: f32, ch: char) -> f32 {
        if is_invisible(ch) {
            return 0.0;
        }
        self.resolve(font, ch).map_or(px * 0.5, |r| r.advance * px)
    }

    fn kerning(&self, font: FontKey, px: f32, left: char, right: char) -> f32 {
        let state = &mut *self.state.borrow_mut();
        let (Some(a), Some(b)) = (self.resolve_in(state, font, left), self.resolve_in(state, font, right))
        else {
            return 0.0;
        };
        pair_kerning(state, a, b) * px
    }

    fn emoji_advance(&self, px: f32, cluster: &str) -> Option<f32> {
        let state = &mut *self.state.borrow_mut();
        let pictures = self.emoji_cluster(state, cluster)?;
        Some(pictures.iter().map(|picture| picture.advance).sum::<f32>() * px)
    }

    // Same result as the default implementation, but resolving every
    // character once and borrowing the caches once per string.
    fn text_width(&self, font: FontKey, px: f32, text: &str) -> f32 {
        let state = &mut *self.state.borrow_mut();
        let mut em = 0.0;
        let mut fallback = 0.0;
        let mut previous: Option<Resolved> = None;
        for ch in text.chars() {
            if is_invisible(ch) {
                previous = None;
                continue;
            }
            match self.resolve_in(state, font, ch) {
                Some(resolved) => {
                    if let Some(left) = previous {
                        em += pair_kerning(state, left, resolved);
                    }
                    em += resolved.advance;
                    previous = Some(resolved);
                }
                None => {
                    fallback += 0.5;
                    previous = None;
                }
            }
        }
        (em + fallback) * px
    }
}

/// Kerning between two resolved glyphs, in em. Kerning only exists
/// between glyphs of the same face.
fn pair_kerning(state: &mut State, left: Resolved, right: Resolved) -> f32 {
    if left.face != right.face {
        return 0.0;
    }
    state.faces[left.face as usize].kerning(left.glyph, right.glyph)
}

impl GlyphSource for FontSet {
    fn glyph(&self, font: FontKey, px: f32, ch: char, subpixel: u8) -> Option<Rc<GlyphBitmap>> {
        if ch.is_whitespace() || is_invisible(ch) {
            return None;
        }
        let resolved = self.resolve(font, ch)?;
        let size = (px * SIZE_STEPS).round().clamp(1.0, f32::from(u16::MAX));
        let subpixel = subpixel % SUBPIXEL_STEPS;
        let key = GlyphKey {
            face: resolved.face,
            glyph: resolved.glyph.0,
            size: size as u16,
            subpixel,
            synth: resolved.synth,
        };

        let state = &mut *self.state.borrow_mut();
        if let Some(cached) = state.glyphs.get(&key) {
            return cached.clone();
        }
        if state.glyph_bytes >= GLYPH_CACHE_BYTES {
            state.glyphs.clear();
            state.glyph_bytes = 0;
        }
        let face = &state.faces[resolved.face as usize];
        let px = size / SIZE_STEPS;
        // ab_glyph scales by line height, we size by em.
        let scale = PxScale::from(px * face.font.height_unscaled() / face.units_per_em);
        let offset = f32::from(subpixel) / f32::from(SUBPIXEL_STEPS);
        let bitmap = face
            .font
            .outline_glyph(resolved.glyph.with_scale_and_position(scale, point(offset, 0.0)))
            .and_then(|outline| {
                let bounds = outline.px_bounds();
                let width = bounds.width().ceil() as u32;
                let height = bounds.height().ceil() as u32;
                if width == 0 || height == 0 || width > 4096 || height > 4096 {
                    return None;
                }
                let mut coverage = vec![0u8; (width * height) as usize];
                outline.draw(|x, y, c| {
                    if let Some(cell) = coverage.get_mut((y * width + x) as usize) {
                        *cell = (c.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
                    }
                });
                let mut glyph = GlyphBitmap {
                    left: bounds.min.x.floor() as i32,
                    top: bounds.min.y.floor() as i32,
                    width,
                    height,
                    coverage: coverage.into_boxed_slice(),
                };
                if resolved.synth & SYNTH_ITALIC != 0 {
                    glyph = slant(&glyph);
                }
                if resolved.synth & SYNTH_BOLD != 0 {
                    glyph = embolden(&glyph, (px / 14.0).round().max(1.0) as u32);
                }
                Some(Rc::new(glyph))
            });
        // The key and the map's own overhead count too, so that a flood
        // of empty glyphs is bounded as well.
        state.glyph_bytes += 48 + bitmap.as_ref().map_or(0, |b| b.coverage.len());
        state.glyphs.insert(key, bitmap.clone());
        bitmap
    }

    fn emoji(&self, px: f32, cluster: &str, part: usize) -> Option<(Option<Rc<EmojiBitmap>>, f32)> {
        let state = &mut *self.state.borrow_mut();
        let emoji = *self.emoji_cluster(state, cluster)?.get(part)?;
        let advance = emoji.advance * px;
        let size = px.round().clamp(1.0, 512.0) as u16;
        let key = (emoji.glyph.0, size);
        if let Some(cached) = state.emoji.get(&key) {
            return Some((cached.clone(), advance));
        }
        if state.emoji_bytes >= EMOJI_CACHE_BYTES {
            state.emoji.clear();
            state.emoji_bytes = 0;
        }
        let face = state.emoji_face.flatten()?;
        let font = &state.faces[face as usize].font;
        let bitmap = font.glyph_raster_image2(emoji.glyph, size).and_then(|image| {
            let decoded = image::load_from_memory_with_format(image.data, image::ImageFormat::Png).ok()?;
            let mut rgba = decoded.into_rgba8();
            premultiply(&mut rgba);
            // The picture is drawn for `pixels_per_em`; bring it to ours.
            let ratio = f32::from(size) / f32::from(image.pixels_per_em.max(1));
            let width = (rgba.width() as f32 * ratio).round().max(1.0) as u32;
            let height = (rgba.height() as f32 * ratio).round().max(1.0) as u32;
            let scaled = scale(rgba, width, height);
            // `origin` is the picture's bottom-left corner relative to the
            // pen on the baseline, y upwards, in the picture's own pixels.
            let left = (image.origin.x * ratio).round() as i32;
            let top = -((image.origin.y * ratio).round() as i32) - height as i32;
            let bitmap = Bitmap::from_rgba(width, height, scaled.into_raw())?;
            Some(Rc::new(EmojiBitmap { left, top, bitmap }))
        });
        state.emoji_bytes += 64 + bitmap.as_ref().map_or(0, |b| b.bitmap.byte_len());
        state.emoji.insert(key, bitmap.clone());
        Some((bitmap, advance))
    }
}

/// Imitation bold: smear the glyph `extra` pixels to the right.
fn embolden(glyph: &GlyphBitmap, extra: u32) -> GlyphBitmap {
    let (w, h) = (glyph.width as usize, glyph.height as usize);
    let extra = extra.min(8) as usize;
    let new_w = w + extra;
    let mut coverage = vec![0u8; new_w * h];
    for y in 0..h {
        let source = &glyph.coverage[y * w..(y + 1) * w];
        let target = &mut coverage[y * new_w..(y + 1) * new_w];
        for (x, &c) in source.iter().enumerate() {
            for cell in &mut target[x..=x + extra] {
                *cell = (*cell).max(c);
            }
        }
    }
    GlyphBitmap {
        left: glyph.left,
        top: glyph.top,
        width: new_w as u32,
        height: glyph.height,
        coverage: coverage.into_boxed_slice(),
    }
}

/// Imitation italic: shift each row sideways in proportion to its height
/// above the baseline (a slant of about 11 degrees).
fn slant(glyph: &GlyphBitmap) -> GlyphBitmap {
    const SLOPE: f32 = 0.2;
    let (w, h) = (glyph.width as usize, glyph.height as usize);
    // Row `y` of the bitmap is `-(top + y)` pixels above the baseline.
    let shift = |y: usize| -((glyph.top + y as i32) as f32 + 0.5) * SLOPE;
    let lowest = shift(h.saturating_sub(1)).min(shift(0)).floor();
    let highest = shift(0).max(shift(h.saturating_sub(1))).ceil();
    let new_w = w + (highest - lowest) as usize + 1;
    let mut coverage = vec![0u8; new_w * h];
    for y in 0..h {
        let offset = shift(y) - lowest;
        let whole = offset.floor() as usize;
        let part = offset - offset.floor();
        let source = &glyph.coverage[y * w..(y + 1) * w];
        let target = &mut coverage[y * new_w..(y + 1) * new_w];
        for (x, &c) in source.iter().enumerate() {
            let c = f32::from(c);
            target[x + whole] = target[x + whole].saturating_add((c * (1.0 - part)) as u8);
            if let Some(cell) = target.get_mut(x + whole + 1) {
                *cell = cell.saturating_add((c * part) as u8);
            }
        }
    }
    GlyphBitmap {
        left: glyph.left + lowest as i32,
        top: glyph.top,
        width: new_w as u32,
        height: glyph.height,
        coverage: coverage.into_boxed_slice(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// These tests need real fonts; skip quietly on machines without any.
    /// Fontconfig is asked directly: tests leave no cache file behind.
    fn fonts() -> Option<FontSet> {
        let set = FontSet::new(Fontconfig, FontNames::default());
        set.is_usable().then_some(set)
    }

    #[test]
    fn measures_and_rasterises_text() {
        let Some(fonts) = fonts() else { return };
        let key = FontKey::SANS;
        let m = fonts.v_metrics(key, 20.0);
        assert!(m.ascent > 10.0 && m.ascent < 30.0 && m.descent > 1.0);
        let narrow = fonts.advance(key, 20.0, 'i');
        let wide = fonts.advance(key, 20.0, 'W');
        assert!(narrow > 0.0 && wide > narrow);
        // Advances scale linearly with size.
        assert!((fonts.advance(key, 40.0, 'W') - 2.0 * wide).abs() < 0.01);
        assert!(fonts.text_width(key, 20.0, "Wi") > wide);
        // The optimised string measurement agrees with summing characters.
        let text = "AV To. Привет, мир\u{ad}!";
        let mut expected = 0.0;
        let mut previous = None;
        for ch in text.chars() {
            if let Some(left) = previous {
                expected += fonts.kerning(key, 20.0, left, ch);
            }
            expected += fonts.advance(key, 20.0, ch);
            previous = Some(ch);
        }
        assert!((fonts.text_width(key, 20.0, text) - expected).abs() < 0.01);
        assert_eq!(fonts.advance(key, 20.0, '\u{ad}'), 0.0);
        assert_eq!(fonts.advance(key, 20.0, '\u{fe0f}'), 0.0);

        let glyph = fonts.glyph(key, 20.0, 'W', 0).expect("glyph");
        assert_eq!(glyph.coverage.len() as u32, glyph.width * glyph.height);
        assert!(glyph.coverage.iter().any(|&c| c > 200));
        assert!(glyph.top < 0, "glyph should sit above the baseline");
        assert!(fonts.glyph(key, 20.0, ' ', 0).is_none());
        // Second request is served from the cache: same allocation.
        assert!(Rc::ptr_eq(&glyph, &fonts.glyph(key, 20.0, 'W', 0).unwrap()));
        assert!(fonts.cache_bytes() > 0);
    }

    #[test]
    fn styles_and_scripts_resolve() {
        let Some(fonts) = fonts() else { return };
        let mono = FontKey::MONO;
        assert_eq!(fonts.advance(mono, 16.0, 'i'), fonts.advance(mono, 16.0, 'W'));
        // Whatever is installed, nothing panics and everything has a width.
        for key in [FontKey::SANS, FontKey::SANS_BOLD, FontKey { italic: true, ..FontKey::SANS }, mono] {
            for ch in "aЯω字あ한ع™→हि\u{1F600}\u{10FFFF}".chars() {
                assert!(fonts.advance(key, 16.0, ch) >= 0.0);
                let _ = fonts.glyph(key, 16.0, ch, 1);
            }
        }
    }

    #[test]
    fn colour_emoji_when_an_emoji_font_is_installed() {
        let Some(fonts) = fonts() else { return };
        let Some(advance) = fonts.emoji_advance(16.0, "\u{1F600}") else { return };
        assert!(advance > 8.0 && advance < 32.0);
        let (emoji, same_advance) = fonts.emoji(16.0, "\u{1F600}", 0).expect("a picture");
        let emoji = emoji.expect("decoded");
        assert_eq!(advance, same_advance);
        assert!(fonts.emoji(16.0, "\u{1F600}", 1).is_none(), "one picture only");
        let (w, h) = (emoji.bitmap.width(), emoji.bitmap.height());
        assert!((12..=28).contains(&w) && (12..=28).contains(&h), "{w}x{h}");
        assert!(emoji.top < 0 && emoji.top > -30);
        assert!(emoji.bitmap.rgba().chunks(4).any(|p| p[3] == 255 && p[0] != p[2]), "has colour");
        assert!(Rc::ptr_eq(&emoji, &fonts.emoji(16.0, "\u{1F600}", 0).unwrap().0.unwrap()));
        assert!(fonts.emoji_advance(16.0, "a").is_none());
        assert!(fonts.emoji_advance(16.0, "").is_none());
    }

    #[test]
    fn emoji_sequences_are_drawn_as_one_picture() {
        let Some(fonts) = fonts() else { return };
        let Some(single) = fonts.emoji_advance(16.0, "\u{1F44D}") else { return };
        let parts = |cluster: &str| (0..).take_while(|&part| fonts.emoji(16.0, cluster, part).is_some()).count();
        // A flag, a skin tone, a family, a keycap, an emoji with its
        // variation selector: each one picture, one emoji wide.
        for cluster in ["🇫🇷", "👍🏽", "👨\u{200d}👩\u{200d}👧", "1\u{fe0f}\u{20e3}", "❤\u{fe0f}", "🏳\u{fe0f}\u{200d}🌈"] {
            let Some(advance) = fonts.emoji_advance(16.0, cluster) else {
                panic!("no colour glyph for {cluster}");
            };
            // Fonts differ in what they have; where the sequence is
            // known it is exactly one picture.
            if parts(cluster) == 1 {
                assert!((advance - single).abs() < 0.01, "{cluster}: {advance} against {single}");
            }
        }
        assert_eq!(parts("🇫🇷"), 1, "a flag is a ligature of two letters");
        assert_eq!(parts("👍🏽"), 1);
        // The flag differs from another flag (it is not the first letter).
        let picture = |cluster: &str| fonts.emoji(16.0, cluster, 0).unwrap().0.unwrap();
        assert_ne!(picture("🇫🇷").bitmap, picture("🇫🇮").bitmap);
        assert_ne!(picture("👍🏽").bitmap, picture("👍").bitmap);
        // A combination no font has falls apart into its parts.
        let odd = "😀\u{200d}🎉";
        assert_eq!(parts(odd), 2);
        assert!((fonts.emoji_advance(16.0, odd).unwrap() - 2.0 * single).abs() < 0.01);
    }

    #[test]
    fn ligatures_replace_the_longest_run() {
        let mut ligatures = Ligatures::default();
        ligatures.by_first.insert(1, vec![(vec![2, 3].into(), 10), (vec![2].into(), 11)]);
        ligatures.by_first.insert(10, vec![(vec![4].into(), 20)]);
        let run = |glyphs: &[u16]| {
            let mut glyphs: Vec<(u16, bool)> = glyphs.iter().map(|g| (*g, true)).collect();
            ligatures.apply(&mut glyphs);
            glyphs
        };
        assert_eq!(run(&[1, 2, 3]), [(10, false)]);
        assert_eq!(run(&[1, 2]), [(11, false)]);
        assert_eq!(run(&[1, 2, 3, 4]), [(20, false)], "a result starts a longer run");
        assert_eq!(run(&[5, 1, 2, 9]), [(5, true), (11, false), (9, true)]);
        assert_eq!(run(&[1]), [(1, true)]);
        assert_eq!(run(&[]), []);
        // Garbage instead of a font: no ligatures, no panic.
        assert!(Ligatures::read(b"not a font", 0).by_first.is_empty());
    }

    #[test]
    fn synthetic_styles_keep_the_glyph_sane() {
        let glyph = GlyphBitmap { left: 1, top: -4, width: 2, height: 4, coverage: vec![255; 8].into() };
        let bold = embolden(&glyph, 1);
        assert_eq!((bold.width, bold.height), (3, 4));
        assert!(bold.coverage.iter().all(|&c| c == 255));
        let italic = slant(&glyph);
        assert_eq!(italic.height, 4);
        assert_eq!(italic.coverage.len() as u32, italic.width * italic.height);
        // Ink is conserved (within rounding) and the top leans right.
        let ink: u32 = italic.coverage.iter().map(|&c| u32::from(c)).sum();
        assert!((8 * 255 - 16..=8 * 255).contains(&ink));
        let centre = |row: usize| {
            let cells = &italic.coverage[row * italic.width as usize..(row + 1) * italic.width as usize];
            let total: f32 = cells.iter().map(|&c| f32::from(c)).sum();
            cells.iter().enumerate().map(|(x, &c)| x as f32 * f32::from(c)).sum::<f32>() / total
        };
        assert!(centre(0) > centre(3));
    }
}

/// Tables a face is drawn without: vertical writing and its baselines.
const UNUSED_TABLES: [&[u8; 4]; 5] = [b"VORG", b"vmtx", b"vhea", b"BASE", b"DSIG"];

/// One face of a font collection (`.ttc`) as a font file of its own, with
/// only the tables this program reads: a collection holds several faces
/// (the CJK one: Japanese, Korean, Chinese...), and reading it whole would
/// keep all of their tables in memory. `None` when `data` is no collection
/// or does not read right (it is then used as it is).
fn face_only(data: &[u8], index: u32) -> Option<Vec<u8>> {
    let u16_at = |at: usize| data.get(at..at + 2).map(|b| u16::from_be_bytes([b[0], b[1]]));
    let u32_at = |at: usize| data.get(at..at + 4).map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]));
    if data.get(0..4)? != b"ttcf" || index >= u32_at(8)? {
        return None;
    }
    let face = u32_at(12 + 4 * index as usize)? as usize;
    let flavour = u32_at(face)?;
    let count = usize::from(u16_at(face + 4)?);
    let mut tables = Vec::with_capacity(count);
    for n in 0..count {
        let entry = face + 12 + 16 * n;
        let tag: [u8; 4] = data.get(entry..entry + 4)?.try_into().ok()?;
        let (checksum, offset, length) = (u32_at(entry + 4)?, u32_at(entry + 8)? as usize, u32_at(entry + 12)? as usize);
        if !UNUSED_TABLES.contains(&&tag) {
            tables.push((tag, checksum, data.get(offset..offset.checked_add(length)?)?));
        }
    }
    let kept = tables.len();
    let search = 1usize << (usize::BITS - 1 - kept.max(1).leading_zeros());
    let mut out = Vec::with_capacity(12 + 16 * kept + tables.iter().map(|(_, _, t)| t.len() + 3).sum::<usize>());
    out.extend(flavour.to_be_bytes());
    out.extend((kept as u16).to_be_bytes());
    out.extend(((search * 16) as u16).to_be_bytes());
    out.extend((search.trailing_zeros() as u16).to_be_bytes());
    out.extend(((kept * 16 - search * 16) as u16).to_be_bytes());
    let mut offset = 12 + 16 * kept;
    for (tag, checksum, table) in &tables {
        out.extend(tag);
        out.extend(checksum.to_be_bytes());
        out.extend((offset as u32).to_be_bytes());
        out.extend((table.len() as u32).to_be_bytes());
        offset += table.len().next_multiple_of(4);
    }
    for (_, _, table) in &tables {
        out.extend_from_slice(table);
        out.resize(out.len().next_multiple_of(4), 0);
    }
    Some(out)
}

#[cfg(test)]
mod collection_tests {
    use super::face_only;

    /// A collection of two faces sharing one table, each with one of its own.
    fn collection() -> Vec<u8> {
        let mut data = b"ttcf".to_vec();
        data.extend(0x0001_0000u32.to_be_bytes());
        data.extend(2u32.to_be_bytes());
        data.extend(20u32.to_be_bytes());
        data.extend(64u32.to_be_bytes());
        // Face directories at 20 and 64; tables from 108.
        let face = |own: &[u8; 4], own_at: u32| {
            let mut dir = 0x0001_0000u32.to_be_bytes().to_vec();
            dir.extend(2u16.to_be_bytes());
            dir.extend([0u8; 6]);
            for (tag, at, len) in [(b"cmap", 108u32, 4u32), (own, own_at, 4)] {
                dir.extend(tag);
                dir.extend(0u32.to_be_bytes());
                dir.extend(at.to_be_bytes());
                dir.extend(len.to_be_bytes());
            }
            dir
        };
        data.extend(face(b"glyf", 112));
        data.extend(face(b"vmtx", 116));
        data.extend(b"CMAPGLYFVMTX");
        data
    }

    #[test]
    fn one_face_of_a_collection_is_cut_out_with_its_tables() {
        let data = collection();
        let alone = face_only(&data, 0).expect("a face");
        assert_eq!(&alone[0..4], &0x0001_0000u32.to_be_bytes());
        assert_eq!(u16::from_be_bytes([alone[4], alone[5]]), 2);
        assert!(alone.windows(4).any(|w| w == b"CMAP") && alone.windows(4).any(|w| w == b"GLYF"));
        assert!(!alone.windows(4).any(|w| w == b"VMTX"));
        // The second face loses its vertical table: only the shared one is left.
        let second = face_only(&data, 1).expect("a face");
        assert_eq!(u16::from_be_bytes([second[4], second[5]]), 1);
        assert!(face_only(&data, 2).is_none() && face_only(b"OTTO and more", 0).is_none());
    }
}
