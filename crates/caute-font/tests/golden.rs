//! What the reader gives for whole fonts.
//!
//! The digests were taken after comparing the reader with `ab_glyph` 0.2.33
//! and `ttf-parser` 0.25.1, which it replaced, on every font of a machine
//! with 2,945 faces. They are for certain versions of the fonts; others are
//! passed over.

mod common;

use common::{installed, small_font};
use caute_font::{Command, Face, GlyphId, Outline, Point, Rasterizer};

/// FNV-1a over 64-bit words.
struct Digest(u64);

impl Digest {
    fn new() -> Self {
        Self(0xCBF2_9CE4_8422_2325)
    }

    fn add(&mut self, value: impl TryInto<i64>) {
        let value = value.try_into().unwrap_or(i64::MIN) as u64;
        self.0 = (self.0 ^ value).wrapping_mul(0x0000_0100_0000_01B3);
    }

    /// In 1/64 of a unit, so that the last bits of a sum do not matter.
    fn point(&mut self, point: Point) {
        self.add((point.x * 64.0).round() as i64);
        self.add((point.y * 64.0).round() as i64);
    }
}

fn digest(face: &Face<&[u8]>) -> u64 {
    let mut digest = Digest::new();
    digest.add(face.units_per_em());
    digest.add(face.ascent());
    digest.add(face.descent());
    let mut letters = Vec::new();
    for ch in (0..0x2_0000).filter_map(char::from_u32) {
        if let Some(glyph) = face.glyph(ch) {
            digest.add(u32::from(ch));
            digest.add(glyph.0);
            if (ch as u32) < 0x250 {
                letters.push(glyph);
            }
        }
    }
    let mut outline = Outline::default();
    for glyph in (0..face.glyph_count()).step_by(3).map(GlyphId) {
        digest.add(face.advance(glyph));
        outline.clear();
        if face.outline(glyph, &mut outline) {
            for command in outline.commands() {
                match *command {
                    Command::Move(a) | Command::Line(a) => digest.point(a),
                    Command::Quad(a, b) => [a, b].into_iter().for_each(|p| digest.point(p)),
                    Command::Cubic(a, b, c) => [a, b, c].into_iter().for_each(|p| digest.point(p)),
                }
            }
        }
        if let Some(picture) = face.picture(glyph, 20) {
            digest.add(picture.left);
            digest.add(picture.bottom);
            digest.add(picture.pixels_per_em);
            digest.add(picture.png.len());
        }
    }
    let pairs = face.pair_positioning();
    for &left in &letters {
        for &right in letters.iter().step_by(5) {
            digest.add(face.kerning(left, right));
            digest.add(pairs.as_ref().map_or(0, |pairs| pairs.get(left, right)));
        }
    }
    for ligature in face.ligatures() {
        digest.add(ligature.first.0);
        ligature.rest.iter().for_each(|glyph| digest.add(glyph.0));
        digest.add(ligature.glyph.0);
    }
    digest.0
}

/// File name, face, digest of the file, digest of what is read from it.
const FONTS: [(&str, u32, u64, u64); 4] = [
    ("DejaVuSans.ttf", 0, 0x5477bf4be8b23cbd, 0x9937242e21db0f86),
    ("NotoSans-Regular.ttf", 0, 0x6b0e5bf45d846ffd, 0x9f871bb47b192525),
    ("NotoSansCJK-Regular.ttc", 1, 0xed1ef183e3ff70c9, 0xa1d14b6a838dbcca),
    ("NotoColorEmoji.ttf", 0, 0x5eb349cf31fd21c9, 0xec17c4a95b358b17),
];

#[test]
fn whole_fonts_read_as_they_did_when_compared() {
    for (name, index, file_digest, expected) in FONTS {
        let Some(data) = installed(&[name]).first().and_then(|path| std::fs::read(path).ok()) else { continue };
        let mut file = Digest::new();
        data.chunks(4).for_each(|chunk| file.add(chunk.iter().fold(0i64, |sum, byte| sum << 8 | i64::from(*byte))));
        let read = digest(&Face::open(&data[..], index).expect("an installed font"));
        if file.0 == file_digest {
            assert_eq!(read, expected, "{name}: {read:#018x}");
        }
    }
}

#[test]
fn a_small_font_from_file_to_pixels() {
    let data = small_font();
    let face = Face::open(&data[..], 0).unwrap();
    assert_eq!((face.units_per_em(), face.ascent(), face.descent(), face.glyph_count()), (1000, 800, -200, 3));
    let (a, b) = (face.glyph('A').unwrap(), face.glyph('B').unwrap());
    assert_eq!((a, b, face.glyph('C')), (GlyphId(1), GlyphId(2), None));
    assert_eq!([face.advance(a), face.advance(b), face.advance(GlyphId(3))], [600, 600, 0]);
    assert_eq!([face.kerning(a, b), face.kerning(b, a)], [-50, 0]);
    assert!(face.picture(a, 16).is_none() && face.ligatures().is_empty() && face.pair_positioning().is_none());

    let (mut outline, mut rasterizer) = (Outline::default(), Rasterizer::default());
    let mut draw = |glyph| {
        outline.clear();
        assert!(face.outline(glyph, &mut outline));
        rasterizer.fill(&outline, 5.0, 1000, 0.0).unwrap()
    };
    // Five pixels per em: the square goes from 0.5 to 2.5 and up to 2.
    let mask = draw(a);
    assert_eq!((mask.left, mask.top, mask.width, mask.height), (0, -2, 3, 2));
    assert_eq!(*mask.coverage, [128, 255, 128, 128, 255, 128]);
    let mask = draw(b);
    assert_eq!((mask.left, mask.top, mask.width, mask.height), (0, -4, 3, 4));
    assert_eq!(*mask.coverage, [0, 255, 255, 0, 255, 255, 128, 255, 128, 128, 255, 128]);
}
