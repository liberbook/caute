//! Dictionaries: the settings of a PostScript font, as operands followed by
//! the operator they belong to.

use crate::read::Reader;

/// The operators read here. Those of two bytes begin with 12.
pub(super) mod op {
    pub const CHARSET: u16 = 15;
    pub const GLYPHS: u16 = 17;
    /// Size and position of the private dictionary.
    pub const PRIVATE: u16 = 18;
    /// Position of the local subroutines, from the private dictionary.
    pub const SUBRS: u16 = 19;
    pub const VARIATION: u16 = 22;
    pub const VARIATIONS: u16 = 24;
    /// The font is put together from parts ("CID-keyed").
    pub const COMPOSED: u16 = 12 << 8 | 30;
    pub const PARTS: u16 = 12 << 8 | 36;
    pub const PART_SELECT: u16 = 12 << 8 | 37;
}

#[derive(Debug, Clone, Copy)]
pub(super) struct Dict<'a>(&'a [u8]);

impl<'a> Dict<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self(data)
    }

    pub fn has(&self, operator: u16) -> bool {
        self.last_operands(operator).is_some()
    }

    /// The operand of `operator`, if it is a whole number that can be a
    /// position.
    pub fn offset(&self, operator: u16) -> Option<usize> {
        let (_, last) = self.last_operands(operator)?;
        usize::try_from(last?).ok()
    }

    pub fn pair(&self, operator: u16) -> Option<(usize, usize)> {
        let (first, last) = self.last_operands(operator)?;
        Some((usize::try_from(first?).ok()?, usize::try_from(last?).ok()?))
    }

    /// The last two operands before `operator` (none of the settings used
    /// here has more). Fractions count as absent.
    fn last_operands(&self, operator: u16) -> Option<(Option<i32>, Option<i32>)> {
        let mut reader = Reader::new(self.0);
        let mut operands = (None, None);
        loop {
            let byte = reader.u8()?;
            let value = match byte {
                0..=24 => {
                    let found = if byte == 12 { (12 << 8) | u16::from(reader.u8()?) } else { u16::from(byte) };
                    if found == operator {
                        return Some(operands);
                    }
                    operands = (None, None);
                    continue;
                }
                28 => Some(i32::from(reader.i16()?)),
                29 => Some(reader.i32()?),
                30 => {
                    // Decimal digits, two to a byte, up to the end mark.
                    while reader.u8().map(|pair| pair & 0x0F != 0x0F && pair >> 4 != 0x0F)? {}
                    None
                }
                32..=254 => Some(small_number(byte, &mut reader)?),
                _ => return None,
            };
            operands = (operands.1, value);
        }
    }
}

/// Whole numbers of one or two bytes, written the same way in dictionaries
/// and in glyph programs. `first` is 32 to 254.
#[inline]
pub(super) fn small_number(first: u8, reader: &mut Reader<'_>) -> Option<i32> {
    let number = i32::from(first);
    Some(match first {
        247..=250 => number.wrapping_sub(247).wrapping_mul(256).wrapping_add(108).wrapping_add(i32::from(reader.u8()?)),
        251..=254 => number.wrapping_sub(251).wrapping_mul(-256).wrapping_sub(108).wrapping_sub(i32::from(reader.u8()?)),
        _ => number.wrapping_sub(139),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn operands_belong_to_the_operator_after_them() {
        let data = [
            139 + 7, 17, // 7 GLYPHS
            28, 1, 0, 29, 0, 1, 0, 0, 18, // 256 65536 PRIVATE
            30, 0x1A, 0x5F, 19, // 1.5 SUBRS
            247, 0, 251, 0, 12, 36, // 108 -108 PARTS
        ];
        let dict = Dict::new(&data);
        assert_eq!(dict.offset(op::GLYPHS), Some(7));
        assert_eq!(dict.pair(op::PRIVATE), Some((256, 65536)));
        assert_eq!(dict.offset(op::SUBRS), None, "no whole number");
        assert!(dict.has(op::PARTS) && dict.offset(op::PARTS).is_none(), "negative");
        assert!(!dict.has(op::COMPOSED));
        assert_eq!(Dict::new(&data[..6]).pair(op::PRIVATE), None);
    }
}
