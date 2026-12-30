//! Bounds-checked big-endian reading. Nothing here can panic.

/// Position and size of a table (or a part of one) in the data around it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Span {
    pub start: usize,
    pub end: usize,
}

impl Span {
    /// The span if it lies inside `data`.
    pub fn within(data: &[u8], start: usize, len: usize) -> Option<Self> {
        let span = Self { start, end: start.checked_add(len)? };
        data.get(span.start..span.end).map(|_| span)
    }

    /// The bytes; empty if they are not there.
    pub fn of(self, data: &[u8]) -> &[u8] {
        data.get(self.start..self.end).unwrap_or(&[])
    }
}

pub(crate) fn u16_at(data: &[u8], at: usize) -> Option<u16> {
    data.get(at..)?.first_chunk().map(|bytes| u16::from_be_bytes(*bytes))
}

pub(crate) fn i16_at(data: &[u8], at: usize) -> Option<i16> {
    data.get(at..)?.first_chunk().map(|bytes| i16::from_be_bytes(*bytes))
}

pub(crate) fn u32_at(data: &[u8], at: usize) -> Option<u32> {
    data.get(at..)?.first_chunk().map(|bytes| u32::from_be_bytes(*bytes))
}

/// The table a 16-bit offset stored at `at` points to (from the start of
/// `data`). `None` for the null offset.
pub(crate) fn follow16(data: &[u8], at: usize) -> Option<&[u8]> {
    let offset = u16_at(data, at).filter(|offset| *offset != 0)?;
    data.get(usize::from(offset)..)
}

/// `count` fixed-size records at `at`; `None` if they are not all there.
/// Records are searched and iterated as slices.
pub(crate) fn records<const N: usize>(data: &[u8], at: usize, count: usize) -> Option<&[[u8; N]]> {
    data.get(at..)?.as_chunks::<N>().0.get(..count)
}

/// First 16 bits of a record.
pub(crate) fn be16(record: &[u8; 2]) -> u16 {
    u16::from_be_bytes(*record)
}

/// Reads one value after another.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self(data)
    }

    pub fn at(data: &'a [u8], offset: usize) -> Option<Self> {
        data.get(offset..).map(Self)
    }

    pub fn rest(&self) -> &'a [u8] {
        self.0
    }

    pub fn take(&mut self, len: usize) -> Option<&'a [u8]> {
        let (taken, rest) = self.0.split_at_checked(len)?;
        self.0 = rest;
        Some(taken)
    }

    pub fn skip(&mut self, len: usize) -> Option<()> {
        self.take(len).map(|_| ())
    }

    #[inline]
    fn array<const N: usize>(&mut self) -> Option<[u8; N]> {
        let (taken, rest) = self.0.split_first_chunk()?;
        self.0 = rest;
        Some(*taken)
    }

    #[inline]
    pub fn u8(&mut self) -> Option<u8> {
        self.array::<1>().map(|[byte]| byte)
    }

    pub fn i8(&mut self) -> Option<i8> {
        self.array().map(i8::from_be_bytes)
    }

    #[inline]
    pub fn u16(&mut self) -> Option<u16> {
        self.array().map(u16::from_be_bytes)
    }

    #[inline]
    pub fn i16(&mut self) -> Option<i16> {
        self.array().map(i16::from_be_bytes)
    }

    pub fn u32(&mut self) -> Option<u32> {
        self.array().map(u32::from_be_bytes)
    }

    pub fn i32(&mut self) -> Option<i32> {
        self.array().map(i32::from_be_bytes)
    }

    /// A 32-bit offset or length.
    pub fn offset32(&mut self) -> Option<usize> {
        self.u32().and_then(|value| usize::try_from(value).ok())
    }

    pub fn records<const N: usize>(&mut self, count: usize) -> Option<&'a [[u8; N]]> {
        self.take(count.checked_mul(N)?).map(|bytes| bytes.as_chunks().0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_stop_at_the_end() {
        let data = [1, 2, 3, 4, 5];
        let mut reader = Reader::new(&data);
        assert_eq!(reader.u16(), Some(0x0102));
        assert_eq!(reader.u32(), None);
        assert_eq!(reader.u8(), Some(3), "a failed read takes nothing");
        assert_eq!(reader.take(3), None);
        assert_eq!(reader.records::<2>(1), Some(&[[4, 5]][..]));
        assert_eq!(reader.records::<2>(usize::MAX), None);
        assert_eq!(u16_at(&data, usize::MAX), None);
        assert_eq!(u32_at(&data, 1), Some(0x0203_0405));
        assert_eq!(records::<2>(&data, 1, 3), None);
        assert_eq!(Span::within(&data, 1, usize::MAX), None);
        assert_eq!(Span { start: 9, end: 3 }.of(&data), &[] as &[u8]);
    }
}
