//! D-Bus messages: the header, and cutting whole messages out of a stream.

use std::io::{self, Read};

use crate::value::{decode_body, encode_body, signature_of, split_signature, DecodeError, Decoder, Encoder, Value};

/// The largest message the bus allows.
const MAX_MESSAGE: usize = 1 << 27;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Call,
    Return,
    Error,
    Signal,
}

/// Header flag: the caller does not want an answer.
pub const NO_REPLY_EXPECTED: u8 = 1;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    pub kind: Kind,
    pub flags: u8,
    /// Set when the message is read; a message to send gets its serial then.
    pub serial: u32,
    pub path: Option<String>,
    pub interface: Option<String>,
    pub member: Option<String>,
    pub error_name: Option<String>,
    pub reply_serial: Option<u32>,
    pub destination: Option<String>,
    pub sender: Option<String>,
    pub body: Vec<Value>,
}

impl Message {
    fn new(kind: Kind) -> Self {
        Self {
            kind,
            flags: 0,
            serial: 0,
            path: None,
            interface: None,
            member: None,
            error_name: None,
            reply_serial: None,
            destination: None,
            sender: None,
            body: Vec::new(),
        }
    }

    pub fn call(destination: &str, path: &str, interface: &str, member: &str, body: Vec<Value>) -> Self {
        Self {
            path: Some(path.to_owned()),
            interface: Some(interface.to_owned()),
            member: Some(member.to_owned()),
            destination: Some(destination.to_owned()),
            body,
            ..Self::new(Kind::Call)
        }
    }

    pub fn signal(path: &str, interface: &str, member: &str, body: Vec<Value>) -> Self {
        Self {
            path: Some(path.to_owned()),
            interface: Some(interface.to_owned()),
            member: Some(member.to_owned()),
            body,
            ..Self::new(Kind::Signal)
        }
    }

    pub fn method_return(call: &Message, body: Vec<Value>) -> Self {
        Self { reply_serial: Some(call.serial), destination: call.sender.clone(), body, ..Self::new(Kind::Return) }
    }

    pub fn error(call: &Message, name: &str, text: &str) -> Self {
        Self {
            error_name: Some(name.to_owned()),
            reply_serial: Some(call.serial),
            destination: call.sender.clone(),
            body: vec![Value::str(text)],
            ..Self::new(Kind::Error)
        }
    }

    pub fn member(&self) -> &str {
        self.member.as_deref().unwrap_or("")
    }

    pub fn signature(&self) -> String {
        signature_of(&self.body)
    }

    pub fn wants_reply(&self) -> bool {
        self.kind == Kind::Call && self.flags & NO_REPLY_EXPECTED == 0
    }

    /// The wire form, little-endian, with this serial.
    pub fn encode(&self, serial: u32) -> Vec<u8> {
        let body = encode_body(&self.body);
        let mut fields = Vec::new();
        let mut field = |code: u8, value: Value| fields.push(Value::Struct(vec![Value::Byte(code), Value::variant(value)]));
        if let Some(path) = &self.path {
            field(1, Value::Path(path.clone()));
        }
        for (code, text) in [(2, &self.interface), (3, &self.member), (4, &self.error_name)] {
            if let Some(text) = text {
                field(code, Value::str(text.as_str()));
            }
        }
        if let Some(reply) = self.reply_serial {
            field(5, Value::U32(reply));
        }
        for (code, text) in [(6, &self.destination), (7, &self.sender)] {
            if let Some(text) = text {
                field(code, Value::str(text.as_str()));
            }
        }
        if !self.body.is_empty() {
            field(8, Value::Sig(self.signature()));
        }
        let kind = match self.kind {
            Kind::Call => 1,
            Kind::Return => 2,
            Kind::Error => 3,
            Kind::Signal => 4,
        };
        let mut encoder = Encoder::default();
        for value in [
            Value::Byte(b'l'),
            Value::Byte(kind),
            Value::Byte(self.flags),
            Value::Byte(1),
            Value::U32(body.len() as u32),
            Value::U32(serial),
            Value::array("(yv)", fields),
        ] {
            encoder.put(&value);
        }
        encoder.pad(8);
        encoder.buf.extend_from_slice(&body);
        encoder.buf
    }

    /// Reads one whole message, as cut by [`frame_length`].
    pub fn decode(frame: &[u8]) -> Result<Self, DecodeError> {
        let total = frame_length(frame)?;
        if total != frame.len() {
            return Err(DecodeError("frame length does not match the header"));
        }
        let big_endian = frame[0] == b'B';
        let kind = match frame[1] {
            1 => Kind::Call,
            2 => Kind::Return,
            3 => Kind::Error,
            4 => Kind::Signal,
            _ => return Err(DecodeError("unknown message type")),
        };
        let mut decoder = Decoder::new(frame, big_endian);
        decoder.pos = 4;
        let body_length = decoder.u32()? as usize;
        let serial = decoder.u32()?;
        if serial == 0 {
            return Err(DecodeError("serial is zero"));
        }
        let mut message = Self { flags: frame[2], serial, ..Self::new(kind) };
        let mut signature = String::new();
        let fields = decoder.value("a(yv)")?;
        for field in fields.items().unwrap_or_default() {
            let (code, value) = match field {
                Value::Struct(parts) => match parts.as_slice() {
                    [Value::Byte(code), Value::Variant(value)] => (*code, value.as_ref()),
                    _ => return Err(DecodeError("bad header field")),
                },
                _ => return Err(DecodeError("bad header field")),
            };
            let text = || match (code, value) {
                (1, Value::Path(text)) | (2..=4 | 6 | 7, Value::Str(text)) | (8, Value::Sig(text)) => Ok(Some(text.clone())),
                _ => Err(DecodeError("header field of the wrong type")),
            };
            match code {
                1 => message.path = text()?,
                2 => message.interface = text()?,
                3 => message.member = text()?,
                4 => message.error_name = text()?,
                5 => message.reply_serial = Some(value.as_u32().ok_or(DecodeError("reply serial is not u"))?),
                6 => message.destination = text()?,
                7 => message.sender = text()?,
                8 => signature = text()?.unwrap_or_default(),
                // Unknown fields must be ignored (unix fds among them).
                _ => {}
            }
        }
        decoder.align(8)?;
        let body = &frame[decoder.pos..];
        if body.len() != body_length {
            return Err(DecodeError("body length does not match"));
        }
        split_signature(&signature)?;
        message.body = decode_body(body, big_endian, &signature)?;
        let complete = match kind {
            Kind::Call => message.path.is_some() && message.member.is_some(),
            Kind::Signal => message.path.is_some() && message.interface.is_some() && message.member.is_some(),
            Kind::Error => message.error_name.is_some() && message.reply_serial.is_some(),
            Kind::Return => message.reply_serial.is_some(),
        };
        if !complete {
            return Err(DecodeError("a required header field is missing"));
        }
        Ok(message)
    }
}

/// The length of the whole message that starts with these bytes (at least
/// the 16 fixed ones).
pub(crate) fn frame_length(head: &[u8]) -> Result<usize, DecodeError> {
    if head.len() < 16 {
        return Err(DecodeError("message shorter than its fixed header"));
    }
    let big_endian = match head[0] {
        b'l' => false,
        b'B' => true,
        _ => return Err(DecodeError("unknown byte order")),
    };
    if head[3] != 1 {
        return Err(DecodeError("unknown protocol version"));
    }
    let word = |at: usize| {
        let bytes = [head[at], head[at + 1], head[at + 2], head[at + 3]];
        (if big_endian { u32::from_be_bytes(bytes) } else { u32::from_le_bytes(bytes) }) as usize
    };
    let body = word(4);
    let fields = word(12);
    if body > MAX_MESSAGE || fields > MAX_MESSAGE {
        return Err(DecodeError("message too long"));
    }
    let header = (16 + fields).div_ceil(8) * 8;
    let total = header + body;
    if total > MAX_MESSAGE {
        return Err(DecodeError("message too long"));
    }
    Ok(total)
}

/// Cuts whole messages (and, before them, the authentication lines) out of
/// a byte stream that may deliver them in any pieces.
#[derive(Debug)]
pub struct MessageReader<R> {
    inner: R,
    buf: Vec<u8>,
}

impl<R: Read> MessageReader<R> {
    pub fn new(inner: R) -> Self {
        Self { inner, buf: Vec::new() }
    }

    /// Reads more bytes; an end of stream is an error, since the bus never
    /// ends a stream in the middle of a conversation for a good reason.
    fn fill(&mut self) -> io::Result<()> {
        let mut chunk = [0; 8192];
        let n = loop {
            match self.inner.read(&mut chunk) {
                Ok(n) => break n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) => return Err(e),
            }
        };
        if n == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        self.buf.extend_from_slice(&chunk[..n]);
        Ok(())
    }

    /// One `\r\n` ended line of the authentication exchange, without the ending.
    pub fn read_line(&mut self) -> io::Result<String> {
        loop {
            if let Some(end) = self.buf.windows(2).position(|pair| pair == b"\r\n") {
                let line: Vec<u8> = self.buf.drain(..end + 2).take(end).collect();
                return String::from_utf8(line).map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "auth line is not text"));
            }
            if self.buf.len() > 16 * 1024 {
                return Err(io::Error::new(io::ErrorKind::InvalidData, "auth line too long"));
            }
            self.fill()?;
        }
    }

    /// The bytes of the next whole message.
    pub fn read_frame(&mut self) -> io::Result<Vec<u8>> {
        while self.buf.len() < 16 {
            self.fill()?;
        }
        let total = frame_length(&self.buf).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        while self.buf.len() < total {
            self.fill()?;
        }
        Ok(self.buf.drain(..total).collect())
    }

    /// The next message that can be read. One that cannot is skipped: the
    /// framing is still right, and unknown message types must be ignored.
    pub fn read(&mut self) -> io::Result<Message> {
        loop {
            if let Ok(message) = Message::decode(&self.read_frame()?) {
                return Ok(message);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Message {
        let mut message = Message::call(
            "org.kde.StatusNotifierWatcher",
            "/StatusNotifierWatcher",
            "org.kde.StatusNotifierWatcher",
            "RegisterStatusNotifierItem",
            vec![Value::str("org.kde.StatusNotifierItem-1-1"), Value::dict_sv(vec![("a", Value::Byte(1))])],
        );
        message.sender = Some(":1.5".into());
        message.flags = NO_REPLY_EXPECTED;
        message
    }

    #[test]
    fn messages_round_trip() {
        let message = sample();
        let decoded = Message::decode(&message.encode(9)).unwrap();
        assert_eq!(decoded, Message { serial: 9, ..message.clone() });
        let reply = Message::method_return(&decoded, vec![]);
        let back = Message::decode(&reply.encode(10)).unwrap();
        assert_eq!((back.kind, back.reply_serial, back.destination.as_deref()), (Kind::Return, Some(9), Some(":1.5")));
        let error = Message::error(&decoded, "org.freedesktop.DBus.Error.UnknownMethod", "no");
        let back = Message::decode(&error.encode(11)).unwrap();
        assert_eq!(back.error_name.as_deref(), Some("org.freedesktop.DBus.Error.UnknownMethod"));
        assert_eq!(back.body, [Value::str("no")]);
        let signal = Message::signal("/MenuBar", "com.canonical.dbusmenu", "LayoutUpdated", vec![Value::U32(2), Value::I32(0)]);
        assert_eq!(Message::decode(&signal.encode(12)).unwrap(), Message { serial: 12, ..signal });
    }

    #[test]
    fn a_hand_built_hello_is_read() {
        // Hello with the fields in libdbus's order (path, destination, interface, member).
        let mut fields = Encoder { buf: vec![b'l', 1, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0] };
        fields.put(&Value::array(
            "(yv)",
            vec![
                Value::Struct(vec![Value::Byte(1), Value::variant(Value::Path("/org/freedesktop/DBus".into()))]),
                Value::Struct(vec![Value::Byte(6), Value::variant(Value::str("org.freedesktop.DBus"))]),
                Value::Struct(vec![Value::Byte(2), Value::variant(Value::str("org.freedesktop.DBus"))]),
                Value::Struct(vec![Value::Byte(3), Value::variant(Value::str("Hello"))]),
            ],
        ));
        fields.pad(8);
        let message = Message::decode(&fields.buf).unwrap();
        assert_eq!(message.member(), "Hello");
        assert_eq!(message.path.as_deref(), Some("/org/freedesktop/DBus"));
        assert!(message.wants_reply());
    }

    #[test]
    fn malformed_messages_are_refused() {
        let good = sample().encode(3);
        assert!(Message::decode(&good[..good.len() - 1]).is_err());
        let mut bad = good.clone();
        bad[0] = b'x';
        assert!(Message::decode(&bad).is_err());
        let mut bad = good.clone();
        bad[3] = 2;
        assert!(Message::decode(&bad).is_err());
        let mut bad = good.clone();
        bad[8..12].copy_from_slice(&[0; 4]);
        assert!(Message::decode(&bad).is_err(), "serial 0");
        let mut bad = good.clone();
        bad[1] = 9;
        assert!(Message::decode(&bad).is_err(), "unknown type");
        // A call without a member.
        let mut call = sample();
        call.member = None;
        assert!(Message::decode(&call.encode(1)).is_err());
        // A field with the wrong type: a reply serial given as a string.
        let mut fields = Encoder { buf: vec![b'l', 2, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0] };
        fields.put(&Value::array("(yv)", vec![Value::Struct(vec![Value::Byte(5), Value::variant(Value::str("x"))])]));
        fields.pad(8);
        assert!(Message::decode(&fields.buf).is_err());
        // Every truncation and every single-byte corruption is refused or read, never a panic.
        for cut in 0..good.len() {
            let _ = Message::decode(&good[..cut]);
        }
        for at in 0..good.len() {
            let mut bad = good.clone();
            bad[at] ^= 0xa5;
            let _ = Message::decode(&bad);
        }
    }

    /// Hands out its bytes a few at a time.
    struct Trickle(Vec<u8>, usize);

    impl Read for Trickle {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            let n = self.1.min(buf.len()).min(self.0.len());
            buf[..n].copy_from_slice(&self.0[..n]);
            self.0.drain(..n);
            Ok(n)
        }
    }

    #[test]
    fn messages_split_across_reads_are_framed() {
        let first = sample();
        let second = Message::signal("/a", "b.c", "D", vec![Value::Bytes(vec![7; 3000])]);
        let mut stream = b"OK 0123\r\n".to_vec();
        stream.extend(first.encode(1));
        stream.extend(second.encode(2));
        // A message of an unknown type, framed correctly, is skipped.
        let mut unknown = Message::signal("/a", "b.c", "E", vec![]).encode(3);
        unknown[1] = 7;
        stream.extend(unknown);
        stream.extend(Message::signal("/a", "b.c", "F", vec![]).encode(4));
        for step in [1, 3, 7, 4096] {
            let mut reader = MessageReader::new(Trickle(stream.clone(), step));
            assert_eq!(reader.read_line().unwrap(), "OK 0123");
            assert_eq!(reader.read().unwrap().member(), "RegisterStatusNotifierItem");
            assert_eq!(reader.read().unwrap().body, second.body);
            assert_eq!(reader.read().unwrap().member(), "F");
            assert_eq!(reader.read().unwrap_err().kind(), io::ErrorKind::UnexpectedEof);
        }
        let mut reader = MessageReader::new(Trickle(vec![b'z'; 32], 32));
        assert_eq!(reader.read().unwrap_err().kind(), io::ErrorKind::InvalidData);
    }
}
