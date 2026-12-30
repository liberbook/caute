//! Damaged fonts: whatever the bytes, nothing panics, and nothing takes
//! long. Tests are built with overflow checks, so that arithmetic is
//! watched, too.

mod common;

use std::time::{Duration, Instant};

use common::{essential_tables, font_file, installed, small_font, Random};
use caute_font::{extract_face, face_count, Face, GlyphId, Outline, Rasterizer};

/// Fonts with different tables and kinds of outline: TrueType with `kern`
/// and `GPOS`, PostScript alone and composed, emoji pictures, variations.
const FONTS: [&str; 8] = [
    "DejaVuSans.ttf",
    "NotoSans-Regular.ttf",
    "LiberationSans-Regular.ttf",
    "NotoSansArabic-Regular.ttf",
    "AdwaitaSans-Regular.ttf",
    "OverpassMNerdFont-SemiBold.otf",
    "NotoColorEmoji.ttf",
    "NotoSansCJK-Regular.ttc",
];

/// Values that offsets, counts and lengths go wrong with.
const EDGES: [u32; 8] = [0, 1, 0x7F, 0xFF, 0x7FFF, 0xFFFF, 0x7FFF_FFFF, 0xFFFF_FFFF];

#[derive(Default)]
struct Reader {
    outline: Outline,
    rasterizer: Rasterizer,
    slowest: Duration,
    opened: usize,
    runs: usize,
}

impl Reader {
    /// Ask a font for everything there is, for a sample of glyphs.
    fn read(&mut self, data: &[u8], random: &mut Random) {
        let started = Instant::now();
        self.runs += 1;
        let index = random.below(face_count(data).clamp(1, 16) as usize) as u32;
        if let Ok(face) = Face::open(data, index) {
            self.opened += 1;
            let mut previous = GlyphId(0);
            for step in 0..24 {
                let ch = char::from_u32(random.below([0x80, 0x530, 0x1_0000, 0x11_0000][step % 4]) as u32).unwrap_or('A');
                let glyph = match step % 3 {
                    0 => GlyphId(random.below(usize::from(face.glyph_count())) as u16),
                    1 => GlyphId(random.next() as u16),
                    _ => face.glyph(ch).unwrap_or_default(),
                };
                let _ = (face.advance(glyph), face.kerning(previous, glyph));
                self.outline.clear();
                face.outline(glyph, &mut self.outline);
                let size = [9.0, 14.0, 33.3, 120.0][random.below(4)];
                if let Some(mask) = self.rasterizer.fill(&self.outline, size, face.units_per_em(), 0.25) {
                    assert_eq!(mask.coverage.len(), mask.width as usize * mask.height as usize);
                }
                if let Some(picture) = face.picture(glyph, random.next() as u16) {
                    assert!(picture.pixels_per_em > 0);
                }
                previous = glyph;
            }
            if random.below(4) == 0 {
                let ligatures = face.ligatures();
                assert!(ligatures.len() <= caute_font::limits::LIGATURES);
                if let Some(pairs) = face.pair_positioning() {
                    for _ in 0..16 {
                        pairs.get(GlyphId(random.next() as u16), GlyphId(random.next() as u16));
                    }
                }
            }
        }
        // Cutting out a face copies all of it; not for every try.
        if data.len() < 100_000 || random.below(50) == 0 {
            if let Some(alone) = extract_face(data, index, &[b"vmtx"]) {
                assert!(alone.len() <= data.len());
            }
        }
        self.slowest = self.slowest.max(started.elapsed());
    }

    fn finish(&self, what: &str) {
        println!("{what}: {} runs, {} opened, slowest {:?}", self.runs, self.opened, self.slowest);
        assert!(self.slowest < Duration::from_secs(5), "{what}: one font took {:?}", self.slowest);
    }
}

/// Where a change does most: the directory and the starts of the tables,
/// else anywhere.
fn position(data: &[u8], random: &mut Random) -> usize {
    let word = |at: usize| data.get(at..at + 4).map_or(0, |b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as usize);
    let directory = if data.starts_with(b"ttcf") { word(12 + 4 * random.below(word(8).min(16))) } else { 0 };
    let tables = data.get(directory + 5).map_or(0, |count| usize::from(*count));
    match random.below(8) {
        0 => directory + random.below(12 + 16 * tables),
        1 => random.below(data.len()),
        near => {
            let start = word(directory + 12 + 16 * random.below(tables) + 8);
            start + random.below(if near < 5 { 64 } else { 4096 })
        }
    }
}

/// Change some bytes, read the font, put them back.
fn damage(data: &mut [u8], random: &mut Random, reader: &mut Reader) {
    let mut undo = Vec::new();
    for _ in 0..1 + random.below(6) {
        let at = position(data, random);
        let new = match random.below(4) {
            0 => vec![data.get(at).copied().unwrap_or(0) ^ (1 << random.below(8))],
            1 => (EDGES[random.below(8)] as u16).to_be_bytes().to_vec(),
            2 => EDGES[random.below(8)].to_be_bytes().to_vec(),
            _ => random.next().to_be_bytes()[..1 + random.below(8)].to_vec(),
        };
        let Some(place) = data.get_mut(at..at + new.len()) else { continue };
        undo.push((at, place.to_vec()));
        place.copy_from_slice(&new);
    }
    // One in eight is cut short as well.
    let end = if random.below(8) == 0 { random.below(data.len()) } else { data.len() };
    reader.read(&data[..end], random);
    for (at, old) in undo.into_iter().rev() {
        data[at..at + old.len()].copy_from_slice(&old);
    }
}

/// Essential tables that are right, the others random or starting like a
/// real one.
fn random_tables(random: &mut Random) -> Vec<u8> {
    const TAGS: [&[u8; 4]; 12] =
        [b"cmap", b"glyf", b"loca", b"CFF ", b"CFF2", b"kern", b"GPOS", b"GSUB", b"sbix", b"CBLC", b"CBDT", b"OS/2"];
    let mut tables = essential_tables(200);
    for tag in TAGS {
        if random.below(3) == 0 {
            continue;
        }
        // Small numbers lead further into a table than large ones.
        let small = random.below(4) > 0;
        let mut table: Vec<u8> = (0..random.below(2000))
            .map(|at| if small && at % 2 == 0 { 0 } else { (random.next() >> if small { 58 } else { 56 }) as u8 })
            .collect();
        let start: &[u8] = match tag {
            b"CFF " => &[1, 0, 4, 1],
            b"CFF2" => &[2, 0, 5, 0],
            b"sbix" | b"GSUB" | b"GPOS" => &[0, 1, 0, 0],
            _ => &[],
        };
        let len = start.len().min(table.len());
        table[..len].copy_from_slice(&start[..len]);
        tables.push((tag, table));
    }
    font_file(&tables)
}

/// Damage every font in turn until the time is over.
fn run(time: Duration, seed: u64) {
    let mut fonts = vec![small_font()];
    fonts.extend(installed(&FONTS).iter().filter_map(|path| std::fs::read(path).ok()));
    let started = Instant::now();
    std::thread::scope(|scope| {
        for (number, mut font) in fonts.into_iter().enumerate() {
            scope.spawn(move || {
                let mut random = Random(seed.wrapping_mul(0x9E37_79B9).wrapping_add(number as u64) | 1);
                let mut reader = Reader::default();
                reader.read(&font, &mut random);
                assert_eq!(reader.opened, 1, "font {number} is fine as it is");
                while started.elapsed() < time {
                    damage(&mut font, &mut random, &mut reader);
                }
                reader.finish(&format!("font {number}"));
            });
        }
        scope.spawn(move || {
            let mut random = Random(seed | 1);
            let mut reader = Reader::default();
            while started.elapsed() < time {
                let data = random_tables(&mut random);
                reader.read(&data, &mut random);
            }
            reader.finish("random tables");
        });
    });
}

#[test]
fn every_byte_of_a_small_font_may_be_wrong() {
    let mut font = small_font();
    let mut random = Random(7);
    let mut reader = Reader::default();
    for at in 0..font.len() {
        reader.read(&font[..at], &mut random);
        let old = font[at];
        for new in [0, 1, 0x7F, 0x80, 0xFF, old ^ 1] {
            font[at] = new;
            reader.read(&font, &mut random);
        }
        font[at] = old;
    }
    reader.finish("small font");
}

#[test]
fn damaged_fonts_do_no_harm() {
    run(Duration::from_secs(3), 1);
}

/// `CAUTE_FONT_DAMAGE_SECONDS=600 cargo test --release -p caute-font --test damage -- --ignored --nocapture`
#[test]
#[ignore = "runs for minutes"]
fn damaged_fonts_do_no_harm_for_long() {
    let number = |name: &str, default| std::env::var(name).ok().and_then(|value| value.parse().ok()).unwrap_or(default);
    run(Duration::from_secs(number("CAUTE_FONT_DAMAGE_SECONDS", 180)), number("CAUTE_FONT_DAMAGE_SEED", 2));
}
