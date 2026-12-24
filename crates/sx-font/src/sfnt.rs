//! The container: a directory of tables, alone or several in a collection.

use crate::read::{u32_at, Reader, Span};

/// Why a face cannot be used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FontError {
    /// Not a TrueType or OpenType font or collection.
    NotAFont,
    /// The file has no face with this number.
    NoSuchFace,
    /// A table without which nothing can be drawn is missing or damaged.
    Damaged(&'static str),
}

impl std::fmt::Display for FontError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotAFont => f.write_str("not a TrueType or OpenType font"),
            Self::NoSuchFace => f.write_str("the font file has no face with this number"),
            Self::Damaged(table) => write!(f, "the font's '{table}' table is missing or damaged"),
        }
    }
}

impl std::error::Error for FontError {}

const COLLECTION: &[u8] = b"ttcf";
/// TrueType, TrueType as Apple marks it, and CFF outlines.
const FLAVOURS: [&[u8]; 3] = [&[0, 1, 0, 0], b"true", b"OTTO"];

/// How many faces the file holds: 1 unless it is a collection.
pub fn face_count(data: &[u8]) -> u32 {
    match data.get(..4) {
        Some(COLLECTION) => u32_at(data, 8).unwrap_or(0),
        _ => 1,
    }
}

/// The table directory of one face.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Directory<'a> {
    data: &'a [u8],
    flavour: &'a [u8],
    /// Tag, checksum, offset, length: 4 bytes each.
    records: &'a [[u8; 16]],
}

impl<'a> Directory<'a> {
    pub fn open(data: &'a [u8], index: u32) -> Result<Self, FontError> {
        let is_collection = data.get(..4).ok_or(FontError::NotAFont)? == COLLECTION;
        if index >= face_count(data) {
            return Err(FontError::NoSuchFace);
        }
        let start = if is_collection {
            let offsets = data.get(12..).unwrap_or(&[]).as_chunks::<4>().0;
            let offset = usize::try_from(index).ok().and_then(|index| offsets.get(index));
            offset.map_or(usize::MAX, |bytes| u32::from_be_bytes(*bytes) as usize)
        } else {
            0
        };
        let mut reader = Reader::at(data, start).ok_or(FontError::Damaged("ttcf"))?;
        let flavour = reader.take(4).filter(|flavour| FLAVOURS.contains(flavour)).ok_or(FontError::NotAFont)?;
        let records = reader
            .u16()
            .and_then(|count| {
                reader.skip(6)?; // Search hints for a binary search.
                reader.records(usize::from(count))
            })
            .ok_or(FontError::Damaged("directory"))?;
        Ok(Self { data, flavour, records })
    }

    /// Where a table lies; `None` if the font does not have all of it.
    /// (A linear search: it runs a dozen times per font, and does not
    /// depend on the directory being sorted.)
    pub fn table(&self, tag: &[u8; 4]) -> Option<Span> {
        let record = self.records.iter().find(|record| record.starts_with(tag))?;
        self.span(record)
    }

    fn span(&self, record: &[u8; 16]) -> Option<Span> {
        Span::within(self.data, u32_at(record, 8)? as usize, u32_at(record, 12)? as usize)
    }
}

/// One face of a collection as a font file of its own, without the tables in
/// `without`. A collection holds several faces (the CJK one: Japanese,
/// Korean, Chinese...), and keeping it whole would keep all of their tables
/// in memory. `None` when `data` is no collection or does not read right (it
/// is then used as it is).
pub fn extract_face(data: &[u8], index: u32, without: &[&[u8; 4]]) -> Option<Vec<u8>> {
    if !data.starts_with(COLLECTION) {
        return None;
    }
    let directory = Directory::open(data, index).ok()?;
    let mut tables = Vec::with_capacity(directory.records.len());
    let mut size = 12usize;
    for record in directory.records {
        let (tag, _) = record.split_first_chunk::<4>()?;
        if without.contains(&tag) {
            continue;
        }
        let table = directory.span(record)?.of(data);
        size = size.checked_add(16)?.checked_add(table.len().checked_next_multiple_of(4)?)?;
        // Records may name the same bytes many times over; an extract
        // larger than its source is not what this is for.
        if size > data.len() {
            return None;
        }
        tables.push((record, table));
    }
    let count = u16::try_from(tables.len()).ok().filter(|count| *count > 0)?;
    // The search hints: the largest power of two within the count, times
    // the record size; its logarithm; and what is left.
    let log = count.ilog2();
    let hint = 16u16.checked_shl(log)?;
    let mut out = Vec::with_capacity(size);
    out.extend_from_slice(directory.flavour);
    out.extend(count.to_be_bytes());
    out.extend(hint.to_be_bytes());
    out.extend(u16::try_from(log).ok()?.to_be_bytes());
    out.extend(count.checked_mul(16)?.checked_sub(hint)?.to_be_bytes());
    let mut offset = tables.len().checked_mul(16)?.checked_add(12)?;
    for (record, table) in &tables {
        out.extend_from_slice(record.get(..8)?);
        out.extend(u32::try_from(offset).ok()?.to_be_bytes());
        out.extend(u32::try_from(table.len()).ok()?.to_be_bytes());
        offset = offset.checked_add(table.len().checked_next_multiple_of(4)?)?;
    }
    for (_, table) in &tables {
        out.extend_from_slice(table);
        out.resize(out.len().checked_next_multiple_of(4)?, 0);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::read::u16_at;

    /// A collection of two faces sharing one table, each with one of its own.
    fn collection() -> Vec<u8> {
        let mut data = b"ttcf".to_vec();
        for value in [0x0001_0000u32, 2, 20, 64] {
            data.extend(value.to_be_bytes());
        }
        // Face directories at 20 and 64; tables from 108.
        for (own, own_at) in [(b"glyf", 112u32), (b"vmtx", 116)] {
            data.extend([0, 1, 0, 0, 0, 2, 0, 0, 0, 0, 0, 0]);
            for (tag, at) in [(b"cmap", 108u32), (own, own_at)] {
                data.extend(tag);
                for value in [0, at, 4] {
                    data.extend(value.to_be_bytes());
                }
            }
        }
        data.extend(b"CMAPGLYFVMTX");
        data
    }

    #[test]
    fn one_face_of_a_collection_is_cut_out_with_its_tables() {
        let data = collection();
        assert_eq!(face_count(&data), 2);
        let alone = extract_face(&data, 0, &[b"vmtx"]).expect("a face");
        assert_eq!(face_count(&alone), 1);
        let directory = Directory::open(&alone, 0).expect("a font");
        assert_eq!(directory.table(b"cmap").map(|span| span.of(&alone)), Some(&b"CMAP"[..]));
        assert_eq!(directory.table(b"glyf").map(|span| span.of(&alone)), Some(&b"GLYF"[..]));
        // Two tables: search range 32, selector 1, nothing left over.
        assert_eq!(&alone[4..12], &[0, 2, 0, 32, 0, 1, 0, 0]);
        // The second face loses its vertical table: only the shared one is left.
        let second = extract_face(&data, 1, &[b"vmtx"]).expect("a face");
        assert_eq!(u16_at(&second, 4), Some(1));
        assert!(extract_face(&data, 2, &[]).is_none() && extract_face(b"OTTO and more", 0, &[]).is_none());
    }

    #[test]
    fn what_is_no_font_is_refused() {
        let data = collection();
        assert_eq!(Directory::open(b"", 0).unwrap_err(), FontError::NotAFont);
        assert_eq!(Directory::open(b"%PDF-1.7", 0).unwrap_err(), FontError::NotAFont);
        assert_eq!(Directory::open(&data, 2).unwrap_err(), FontError::NoSuchFace);
        assert_eq!(Directory::open(&data[..70], 1).unwrap_err(), FontError::Damaged("directory"));
        assert!(Directory::open(&data[..110], 0).unwrap().table(b"cmap").is_none(), "cut short");
    }
}
