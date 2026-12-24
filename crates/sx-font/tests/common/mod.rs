//! Fonts to test with: a small one made here, and installed ones.
#![allow(dead_code)] // Each test file uses a part.

use std::path::{Path, PathBuf};

/// A generator of test data (xorshift): the same numbers on every run.
pub struct Random(pub u64);

impl Random {
    pub fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    pub fn below(&mut self, limit: usize) -> usize {
        (self.next() % limit.max(1) as u64) as usize
    }
}

fn words(values: &[i32]) -> Vec<u8> {
    values.iter().flat_map(|value| (*value as u16).to_be_bytes()).collect()
}

/// A font file of these tables.
pub fn font_file(tables: &[(&[u8; 4], Vec<u8>)]) -> Vec<u8> {
    let mut out = vec![0, 1, 0, 0, 0, tables.len() as u8, 0, 0, 0, 0, 0, 0];
    let mut offset = 12 + 16 * tables.len();
    for (tag, table) in tables {
        out.extend(*tag);
        out.extend([0; 4]);
        out.extend((offset as u32).to_be_bytes());
        out.extend((table.len() as u32).to_be_bytes());
        offset += table.len().next_multiple_of(4);
    }
    for (_, table) in tables {
        out.extend(table);
        out.resize(out.len().next_multiple_of(4), 0);
    }
    out
}

/// The tables every font needs: 1000 units, 800 up, 200 down.
pub fn essential_tables(glyphs: u8) -> Vec<(&'static [u8; 4], Vec<u8>)> {
    let mut head = vec![0; 54];
    head[18..20].copy_from_slice(&1000u16.to_be_bytes());
    let mut hhea = vec![0; 36];
    hhea[4..8].copy_from_slice(&words(&[800, -200]));
    hhea[35] = 1;
    vec![(b"head", head), (b"hhea", hhea), (b"maxp", vec![0, 1, 0, 0, 0, glyphs]), (b"hmtx", vec![2, 88, 0, 0])]
}

/// A font with a square for 'A' and the square twice for 'B', which is
/// kerned after 'A'.
pub fn small_font() -> Vec<u8> {
    // From (100, 0) to (500, 400).
    let square = [&words(&[1, 0, 0, 0, 0, 3, 0])[..], &[1, 1, 1, 1], &words(&[100, 400, 0, -400, 0, 0, 400, 0])].concat();
    // Glyph 1, and glyph 1 again 100 to the right and 400 up.
    let twice = words(&[-1, 0, 0, 0, 0, 0b100011, 1, 0, 0, 0b11, 1, 100, 400]);
    let loca = words(&[0, 0, square.len() as i32 / 2, (square.len() + twice.len()) as i32 / 2]);
    let mut tables = essential_tables(3);
    tables.push((b"cmap", words(&[0, 1, 0, 3, 0, 12, 6, 0, 0, 65, 2, 1, 2])));
    tables.push((b"glyf", [square, twice].concat()));
    tables.push((b"loca", loca));
    tables.push((b"kern", words(&[0, 1, 0, 20, 1, 1, 0, 0, 0, 1, 2, -50])));
    font_file(&tables)
}

/// The installed font files with one of these names, each once.
pub fn installed(names: &[&str]) -> Vec<PathBuf> {
    fn walk(folder: &Path, depth: u8, files: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
            let path = entry.path();
            match entry.file_type() {
                Ok(kind) if kind.is_dir() && depth < 5 => walk(&path, depth + 1, files),
                Ok(kind) if kind.is_file() => files.push(path),
                _ => {}
            }
        }
    }
    let mut files = Vec::new();
    walk(Path::new("/usr/share/fonts"), 0, &mut files);
    files.sort();
    let find = |name: &&str| files.iter().find(|file| file.file_name().is_some_and(|own| *own == **name)).cloned();
    names.iter().filter_map(find).collect()
}
