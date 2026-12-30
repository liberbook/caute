//! The ligatures of an emoji font: which runs of glyphs are drawn as one.

use caute_font::{GlyphId, Ligature};

use super::hash::FastMap;

/// The glyphs that must follow the first one, and the glyph drawn for the
/// whole run.
type Continuation = (Box<[GlyphId]>, GlyphId);

/// This is how an emoji font says that two regional indicators are a flag,
/// that a hand and a skin tone are one hand, and that people joined by
/// zero-width joiners are a family. There is no shaping engine here; this is
/// the little of one that emoji need.
#[derive(Debug, Default)]
pub(super) struct Ligatures {
    /// By first glyph, longest first, so that the fullest match wins.
    by_first: FastMap<u16, Vec<Continuation>>,
}

impl Ligatures {
    pub fn new(ligatures: Vec<Ligature>) -> Self {
        let mut by_first: FastMap<u16, Vec<Continuation>> = FastMap::default();
        for Ligature { first, rest, glyph } in ligatures {
            by_first.entry(first.0).or_default().push((rest, glyph));
        }
        for candidates in by_first.values_mut() {
            candidates.sort_by_key(|(rest, _)| std::cmp::Reverse(rest.len()));
        }
        Self { by_first }
    }

    /// Replace every run of glyphs that has a ligature by it. The flag
    /// of each glyph says whether it is "glue" (a joiner, a skin tone);
    /// a ligature never is.
    pub fn apply(&self, glyphs: &mut Vec<(GlyphId, bool)>) {
        if self.by_first.is_empty() {
            return;
        }
        // A result may itself start a longer sequence (a couple joined
        // to a child): go over the run until nothing changes.
        for _ in 0..4 {
            let mut changed = false;
            let mut at = 0;
            while at < glyphs.len() {
                let found = self.by_first.get(&glyphs[at].0 .0).and_then(|candidates| {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ligatures_replace_the_longest_run() {
        let ligature = |first, rest: &[u16], glyph| Ligature {
            first: GlyphId(first),
            rest: rest.iter().copied().map(GlyphId).collect(),
            glyph: GlyphId(glyph),
        };
        let ligatures = Ligatures::new(vec![ligature(1, &[2], 11), ligature(1, &[2, 3], 10), ligature(10, &[4], 20)]);
        let run = |glyphs: &[u16]| {
            let mut glyphs: Vec<(GlyphId, bool)> = glyphs.iter().map(|g| (GlyphId(*g), true)).collect();
            ligatures.apply(&mut glyphs);
            glyphs.into_iter().map(|(glyph, glue)| (glyph.0, glue)).collect::<Vec<_>>()
        };
        assert_eq!(run(&[1, 2, 3]), [(10, false)]);
        assert_eq!(run(&[1, 2]), [(11, false)]);
        assert_eq!(run(&[1, 2, 3, 4]), [(20, false)], "a result starts a longer run");
        assert_eq!(run(&[5, 1, 2, 9]), [(5, true), (11, false), (9, true)]);
        assert_eq!(run(&[1]), [(1, true)]);
        assert_eq!(run(&[]), []);
    }
}
