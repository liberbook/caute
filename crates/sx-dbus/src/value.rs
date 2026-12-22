//! D-Bus values, signatures and their wire form (marshalling).
//!
//! Only the types the clients here need: no doubles, no unix fds. Values are written
//! little-endian; both byte orders are read, because the bus forwards other
//! clients' messages unchanged.

use std::fmt;

/// Why bytes from the wire were refused. The text is for tests and debugging.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodeError(pub &'static str);

impl fmt::Display for DecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}

impl std::error::Error for DecodeError {}

/// The longest array body accepted (the D-Bus limit).
const MAX_ARRAY: usize = 1 << 26;
/// Containers inside containers, variants included; the spec's own limit.
const MAX_DEPTH: u32 = 64;

/// One D-Bus value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value {
    Byte(u8),
    Bool(bool),
    I16(i16),
    U16(u16),
    I32(i32),
    U32(u32),
    I64(i64),
    U64(u64),
    Str(String),
    Path(String),
    Sig(String),
    /// `ay`: kept as bytes, not one value per byte, because icon pixels are
    /// tens of kilobytes. Decoding `ay` always gives this form.
    Bytes(Vec<u8>),
    /// Any other array; `elem` is the signature of one element, needed
    /// because an empty array still has one. Every item must match it.
    Array { elem: String, items: Vec<Value> },
    Struct(Vec<Value>),
    /// A dict entry `{kv}`; only inside an array.
    Entry(Box<Value>, Box<Value>),
    Variant(Box<Value>),
}

impl Value {
    pub fn str(text: impl Into<String>) -> Self {
        Self::Str(text.into())
    }

    pub fn variant(value: Value) -> Self {
        Self::Variant(Box::new(value))
    }

    pub fn array(elem: &str, items: Vec<Value>) -> Self {
        Self::Array { elem: elem.to_owned(), items }
    }

    /// An `a{sv}` from names and values.
    pub fn dict_sv(pairs: Vec<(&str, Value)>) -> Self {
        let items = pairs
            .into_iter()
            .map(|(key, value)| Self::Entry(Box::new(Self::str(key)), Box::new(Self::variant(value))))
            .collect();
        Self::array("{sv}", items)
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::Str(text) | Self::Path(text) | Self::Sig(text) => Some(text),
            _ => None,
        }
    }

    pub fn as_i32(&self) -> Option<i32> {
        match self {
            Self::I32(n) => Some(*n),
            _ => None,
        }
    }

    pub fn as_u32(&self) -> Option<u32> {
        match self {
            Self::U32(n) => Some(*n),
            _ => None,
        }
    }

    /// The items of an array (not of `ay`).
    pub fn items(&self) -> Option<&[Value]> {
        match self {
            Self::Array { items, .. } => Some(items),
            _ => None,
        }
    }

    pub fn signature(&self) -> String {
        let mut out = String::new();
        self.write_signature(&mut out);
        out
    }

    fn write_signature(&self, out: &mut String) {
        match self {
            Self::Byte(_) => out.push('y'),
            Self::Bool(_) => out.push('b'),
            Self::I16(_) => out.push('n'),
            Self::U16(_) => out.push('q'),
            Self::I32(_) => out.push('i'),
            Self::U32(_) => out.push('u'),
            Self::I64(_) => out.push('x'),
            Self::U64(_) => out.push('t'),
            Self::Str(_) => out.push('s'),
            Self::Path(_) => out.push('o'),
            Self::Sig(_) => out.push('g'),
            Self::Bytes(_) => out.push_str("ay"),
            Self::Array { elem, .. } => {
                out.push('a');
                out.push_str(elem);
            }
            Self::Struct(fields) => {
                out.push('(');
                for field in fields {
                    field.write_signature(out);
                }
                out.push(')');
            }
            Self::Entry(key, value) => {
                out.push('{');
                key.write_signature(out);
                value.write_signature(out);
                out.push('}');
            }
            Self::Variant(_) => out.push('v'),
        }
    }
}

/// The signature of several values one after another (a message body).
pub fn signature_of(values: &[Value]) -> String {
    values.iter().map(Value::signature).collect()
}

/// The alignment of a type, from the first character of its signature.
fn alignment(code: u8) -> usize {
    match code {
        b'n' | b'q' => 2,
        b'b' | b'i' | b'u' | b's' | b'o' | b'a' => 4,
        b'x' | b't' | b'(' | b'{' => 8,
        _ => 1,
    }
}

fn is_basic(code: u8) -> bool {
    matches!(code, b'y' | b'b' | b'n' | b'q' | b'i' | b'u' | b'x' | b't' | b's' | b'o' | b'g')
}

/// Splits a signature into its complete types; refuses an invalid one.
pub(crate) fn split_signature(sig: &str) -> Result<Vec<&str>, DecodeError> {
    if sig.len() > 255 {
        return Err(DecodeError("signature too long"));
    }
    let bytes = sig.as_bytes();
    let mut types = Vec::new();
    let mut pos = 0;
    while pos < bytes.len() {
        let end = complete_type(bytes, pos, 0, 0)?;
        // Every character is ASCII once accepted, so these are char boundaries.
        types.push(&sig[pos..end]);
        pos = end;
    }
    Ok(types)
}

/// The end of the complete type starting at `pos`.
fn complete_type(sig: &[u8], pos: usize, arrays: u32, structs: u32) -> Result<usize, DecodeError> {
    match sig.get(pos) {
        None => Err(DecodeError("signature ends inside a type")),
        Some(b'v') => Ok(pos + 1),
        Some(&code) if is_basic(code) => Ok(pos + 1),
        Some(b'a') => {
            if arrays >= 32 {
                return Err(DecodeError("arrays nested too deep"));
            }
            if sig.get(pos + 1) != Some(&b'{') {
                return complete_type(sig, pos + 1, arrays + 1, structs);
            }
            if structs >= 32 {
                return Err(DecodeError("structs nested too deep"));
            }
            match sig.get(pos + 2) {
                Some(&key) if is_basic(key) => {}
                _ => return Err(DecodeError("dict key is not a basic type")),
            }
            let end = complete_type(sig, pos + 3, arrays + 1, structs + 1)?;
            if sig.get(end) == Some(&b'}') {
                Ok(end + 1)
            } else {
                Err(DecodeError("dict entry needs exactly a key and a value"))
            }
        }
        Some(b'(') => {
            if structs >= 32 {
                return Err(DecodeError("structs nested too deep"));
            }
            let mut end = pos + 1;
            if sig.get(end) == Some(&b')') {
                return Err(DecodeError("empty struct"));
            }
            while sig.get(end) != Some(&b')') {
                end = complete_type(sig, end, arrays, structs + 1)?;
            }
            Ok(end + 1)
        }
        Some(_) => Err(DecodeError("unknown or misplaced type code")),
    }
}

/// Writes values in the wire form. Offsets count from the start of the
/// buffer, which must sit at an 8-aligned place of the message (the header
/// and the body both do).
#[derive(Debug, Default)]
pub(crate) struct Encoder {
    pub buf: Vec<u8>,
}

impl Encoder {
    pub fn pad(&mut self, align: usize) {
        while !self.buf.len().is_multiple_of(align) {
            self.buf.push(0);
        }
    }

    fn u32_at(&mut self, at: usize, n: u32) {
        self.buf[at..at + 4].copy_from_slice(&n.to_le_bytes());
    }

    fn u32(&mut self, n: u32) {
        self.pad(4);
        self.buf.extend_from_slice(&n.to_le_bytes());
    }

    fn string(&mut self, text: &str) {
        self.u32(text.len() as u32);
        self.buf.extend_from_slice(text.as_bytes());
        self.buf.push(0);
    }

    pub fn put(&mut self, value: &Value) {
        match value {
            Value::Byte(n) => self.buf.push(*n),
            Value::Bool(b) => self.u32(u32::from(*b)),
            Value::I16(n) => {
                self.pad(2);
                self.buf.extend_from_slice(&n.to_le_bytes());
            }
            Value::U16(n) => {
                self.pad(2);
                self.buf.extend_from_slice(&n.to_le_bytes());
            }
            Value::I32(n) => {
                self.pad(4);
                self.buf.extend_from_slice(&n.to_le_bytes());
            }
            Value::U32(n) => self.u32(*n),
            Value::I64(n) => {
                self.pad(8);
                self.buf.extend_from_slice(&n.to_le_bytes());
            }
            Value::U64(n) => {
                self.pad(8);
                self.buf.extend_from_slice(&n.to_le_bytes());
            }
            Value::Str(text) | Value::Path(text) => self.string(text),
            Value::Sig(text) => {
                self.buf.push(text.len() as u8);
                self.buf.extend_from_slice(text.as_bytes());
                self.buf.push(0);
            }
            Value::Bytes(bytes) => {
                self.u32(bytes.len() as u32);
                self.buf.extend_from_slice(bytes);
            }
            Value::Array { elem, items } => {
                self.u32(0);
                let length_at = self.buf.len() - 4;
                // The padding before the first element is not part of the
                // length, and is there even when the array is empty.
                self.pad(alignment(elem.as_bytes().first().copied().unwrap_or(b'y')));
                let start = self.buf.len();
                for item in items {
                    self.put(item);
                }
                let length = (self.buf.len() - start) as u32;
                self.u32_at(length_at, length);
            }
            Value::Struct(fields) => {
                self.pad(8);
                for field in fields {
                    self.put(field);
                }
            }
            Value::Entry(key, value) => {
                self.pad(8);
                self.put(key);
                self.put(value);
            }
            Value::Variant(inner) => {
                self.put(&Value::Sig(inner.signature()));
                self.put(inner);
            }
        }
    }
}

/// Writes a message body.
pub(crate) fn encode_body(values: &[Value]) -> Vec<u8> {
    let mut encoder = Encoder::default();
    for value in values {
        encoder.put(value);
    }
    encoder.buf
}

/// Reads values from bytes; every read is bounds checked.
#[derive(Debug)]
pub(crate) struct Decoder<'a> {
    data: &'a [u8],
    pub pos: usize,
    big_endian: bool,
    depth: u32,
}

impl<'a> Decoder<'a> {
    pub fn new(data: &'a [u8], big_endian: bool) -> Self {
        Self { data, pos: 0, big_endian, depth: 0 }
    }

    pub fn align(&mut self, align: usize) -> Result<(), DecodeError> {
        let next = self.pos.div_ceil(align) * align;
        if next > self.data.len() {
            return Err(DecodeError("padding runs past the end"));
        }
        self.pos = next;
        Ok(())
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8], DecodeError> {
        let end = self.pos.checked_add(n).filter(|end| *end <= self.data.len()).ok_or(DecodeError("value runs past the end"))?;
        let bytes = &self.data[self.pos..end];
        self.pos = end;
        Ok(bytes)
    }

    fn fixed<const N: usize>(&mut self) -> Result<[u8; N], DecodeError> {
        self.align(N)?;
        let mut out = [0; N];
        out.copy_from_slice(self.take(N)?);
        if self.big_endian {
            out.reverse();
        }
        // Now little-endian whatever the wire order was.
        Ok(out)
    }

    pub fn u32(&mut self) -> Result<u32, DecodeError> {
        Ok(u32::from_le_bytes(self.fixed()?))
    }

    fn text(&mut self, length: usize) -> Result<String, DecodeError> {
        let bytes = self.take(length)?;
        if self.take(1)? != [0] {
            return Err(DecodeError("string not nul terminated"));
        }
        if bytes.contains(&0) {
            return Err(DecodeError("nul inside a string"));
        }
        String::from_utf8(bytes.to_vec()).map_err(|_| DecodeError("string is not UTF-8"))
    }

    fn signature_value(&mut self) -> Result<String, DecodeError> {
        let length = usize::from(self.take(1)?[0]);
        let sig = self.text(length)?;
        split_signature(&sig)?;
        Ok(sig)
    }

    /// Reads one value of `sig`, a single complete type already validated
    /// by [`split_signature`].
    pub fn value(&mut self, sig: &str) -> Result<Value, DecodeError> {
        let code = *sig.as_bytes().first().ok_or(DecodeError("empty type"))?;
        Ok(match code {
            b'y' => Value::Byte(self.take(1)?[0]),
            b'b' => match self.u32()? {
                0 => Value::Bool(false),
                1 => Value::Bool(true),
                _ => return Err(DecodeError("boolean is neither 0 nor 1")),
            },
            b'n' => Value::I16(i16::from_le_bytes(self.fixed()?)),
            b'q' => Value::U16(u16::from_le_bytes(self.fixed()?)),
            b'i' => Value::I32(i32::from_le_bytes(self.fixed()?)),
            b'u' => Value::U32(self.u32()?),
            b'x' => Value::I64(i64::from_le_bytes(self.fixed()?)),
            b't' => Value::U64(u64::from_le_bytes(self.fixed()?)),
            b's' => {
                let length = self.u32()? as usize;
                Value::Str(self.text(length)?)
            }
            b'o' => {
                let length = self.u32()? as usize;
                Value::Path(self.text(length)?)
            }
            b'g' => Value::Sig(self.signature_value()?),
            b'a' => self.nested(|this| this.array(&sig[1..]))?,
            b'(' => self.nested(|this| {
                this.align(8)?;
                let inner = sig.get(1..sig.len() - 1).ok_or(DecodeError("bad struct type"))?;
                let fields = split_signature(inner)?.into_iter().map(|field| this.value(field)).collect::<Result<_, _>>()?;
                Ok(Value::Struct(fields))
            })?,
            b'{' => self.nested(|this| {
                this.align(8)?;
                let inner = sig.get(1..sig.len() - 1).ok_or(DecodeError("bad dict entry type"))?;
                let (key, value) = match split_signature(inner)?.as_slice() {
                    [key, value] => (*key, *value),
                    _ => return Err(DecodeError("bad dict entry type")),
                };
                Ok(Value::Entry(Box::new(this.value(key)?), Box::new(this.value(value)?)))
            })?,
            b'v' => self.nested(|this| {
                let inner = this.signature_value()?;
                match split_signature(&inner)?.as_slice() {
                    [one] => Ok(Value::variant(this.value(one)?)),
                    _ => Err(DecodeError("variant must hold exactly one type")),
                }
            })?,
            _ => return Err(DecodeError("unsupported type")),
        })
    }

    fn nested(&mut self, read: impl FnOnce(&mut Self) -> Result<Value, DecodeError>) -> Result<Value, DecodeError> {
        if self.depth >= MAX_DEPTH {
            return Err(DecodeError("values nested too deep"));
        }
        self.depth += 1;
        let value = read(self);
        self.depth -= 1;
        value
    }

    fn array(&mut self, elem: &str) -> Result<Value, DecodeError> {
        let length = self.u32()? as usize;
        if length > MAX_ARRAY {
            return Err(DecodeError("array too long"));
        }
        if elem == "y" {
            return Ok(Value::Bytes(self.take(length)?.to_vec()));
        }
        self.align(alignment(elem.as_bytes().first().copied().unwrap_or(b'y')))?;
        let end = self.pos.checked_add(length).filter(|end| *end <= self.data.len()).ok_or(DecodeError("array runs past the end"))?;
        let mut items = Vec::new();
        while self.pos < end {
            items.push(self.value(elem)?);
        }
        if self.pos != end {
            return Err(DecodeError("array elements overrun its length"));
        }
        Ok(Value::array(elem, items))
    }
}

/// Reads a whole message body of signature `sig`; every byte must be used.
pub(crate) fn decode_body(data: &[u8], big_endian: bool, sig: &str) -> Result<Vec<Value>, DecodeError> {
    let mut decoder = Decoder::new(data, big_endian);
    let values = split_signature(sig)?.into_iter().map(|one| decoder.value(one)).collect::<Result<Vec<_>, _>>()?;
    if decoder.pos != data.len() {
        return Err(DecodeError("bytes left after the body"));
    }
    Ok(values)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn round_trip(values: Vec<Value>) -> Vec<u8> {
        let bytes = encode_body(&values);
        let sig = signature_of(&values);
        assert_eq!(decode_body(&bytes, false, &sig).as_ref(), Ok(&values), "signature {sig}");
        bytes
    }

    #[test]
    fn basic_types_round_trip() {
        round_trip(vec![
            Value::Byte(7),
            Value::Bool(true),
            Value::I16(-3),
            Value::U16(65535),
            Value::I32(-100_000),
            Value::U32(4_000_000_000),
            Value::I64(i64::MIN),
            Value::U64(u64::MAX),
            Value::str("héllo"),
            Value::Path("/a/b".into()),
            Value::Sig("a{sv}".into()),
            Value::Bytes(vec![1, 2, 3]),
        ]);
    }

    #[test]
    fn containers_round_trip() {
        let pixmaps = Value::array(
            "(iiay)",
            vec![
                Value::Struct(vec![Value::I32(1), Value::I32(1), Value::Bytes(vec![9, 9, 9, 9])]),
                Value::Struct(vec![Value::I32(2), Value::I32(0), Value::Bytes(vec![])]),
            ],
        );
        let nested = Value::array("a(is)", vec![Value::array("(is)", vec![Value::Struct(vec![Value::I32(1), Value::str("x")])]), Value::array("(is)", vec![])]);
        let layout = Value::Struct(vec![
            Value::I32(0),
            Value::dict_sv(vec![("children-display", Value::str("submenu"))]),
            Value::array("v", vec![Value::variant(Value::Struct(vec![Value::I32(1), Value::dict_sv(vec![]), Value::array("v", vec![])]))]),
        ]);
        round_trip(vec![pixmaps, nested, layout, Value::variant(Value::variant(Value::U64(5)))]);
    }

    #[test]
    fn alignment_follows_the_spec() {
        // x after y: seven bytes of padding.
        assert_eq!(round_trip(vec![Value::Byte(1), Value::I64(2)]), [1, 0, 0, 0, 0, 0, 0, 0, 2, 0, 0, 0, 0, 0, 0, 0]);
        // An empty array of structs still pads to 8 after its length.
        assert_eq!(round_trip(vec![Value::array("(ii)", vec![])]), [0, 0, 0, 0, 0, 0, 0, 0]);
        // ...and the padding is not counted in the length.
        let bytes = round_trip(vec![Value::array("(y)", vec![Value::Struct(vec![Value::Byte(5)])])]);
        assert_eq!(bytes, [1, 0, 0, 0, 0, 0, 0, 0, 5]);
        let bytes = round_trip(vec![Value::Byte(1), Value::array("{sv}", vec![])]);
        assert_eq!(bytes, [1, 0, 0, 0, 0, 0, 0, 0]);
        // A variant: signature, then the value aligned.
        assert_eq!(round_trip(vec![Value::variant(Value::U32(3))]), [1, b'u', 0, 0, 3, 0, 0, 0]);
    }

    #[test]
    fn big_endian_is_read() {
        let bytes = [0, 0, 0, 5, 0, 0, 0, 1, b'a', 0];
        assert_eq!(decode_body(&bytes, true, "us"), Ok(vec![Value::U32(5), Value::str("a")]));
    }

    #[test]
    fn signatures_are_validated() {
        assert_eq!(split_signature("ua{sv}(iiay)v"), Ok(vec!["u", "a{sv}", "(iiay)", "v"]));
        for bad in ["a", "(", "()", "(i", "{sv}", "a{vs}", "a{s}", "a{sii}", "h", "d", "i)", "z"] {
            assert!(split_signature(bad).is_err(), "{bad} accepted");
        }
        assert!(split_signature(&format!("{}i", "a".repeat(33))).is_err());
        assert!(split_signature(&format!("{}i{}", "(".repeat(33), ")".repeat(33))).is_err());
        assert!(split_signature(&"y".repeat(256)).is_err());
    }

    #[test]
    fn malformed_input_is_refused() {
        // Truncated values.
        assert!(decode_body(&[1, 0], false, "u").is_err());
        assert!(decode_body(&[5, 0, 0, 0, b'a'], false, "s").is_err());
        // A string without its nul, with a nul inside, not UTF-8.
        assert!(decode_body(&[1, 0, 0, 0, b'a', b'b'], false, "s").is_err());
        assert!(decode_body(&[1, 0, 0, 0, 0, 0], false, "s").is_err());
        assert!(decode_body(&[1, 0, 0, 0, 0xff, 0], false, "s").is_err());
        // Booleans are 0 or 1.
        assert!(decode_body(&[2, 0, 0, 0], false, "b").is_err());
        // Array length beyond the data, too long, or not a whole number of elements.
        assert!(decode_body(&[100, 0, 0, 0, 1], false, "ai").is_err());
        assert!(decode_body(&[0, 0, 0, 0x10, 1], false, "ai").is_err());
        assert!(decode_body(&[3, 0, 0, 0, 1, 0, 0, 0], false, "ai").is_err());
        // A variant with a bad or multiple-type signature.
        assert!(decode_body(&[1, b'z', 0], false, "v").is_err());
        assert!(decode_body(&[2, b'y', b'y', 0, 1, 1], false, "v").is_err());
        // Bytes left over.
        assert!(decode_body(&[1, 0, 0, 0, 9], false, "u").is_err());
        // Variants nested beyond the limit.
        let mut deep = Vec::new();
        for _ in 0..100 {
            deep.extend_from_slice(&[1, b'v', 0]);
        }
        assert!(decode_body(&deep, false, "v").is_err());
        // Never panics on noise.
        let mut seed = 0x1234_5678u32;
        for _ in 0..2000 {
            let bytes: Vec<u8> = (0..24)
                .map(|_| {
                    seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
                    (seed >> 16) as u8
                })
                .collect();
            for sig in ["a{sv}", "v", "(iiay)", "aav", "sog"] {
                let _ = decode_body(&bytes, false, sig);
            }
        }
    }
}
