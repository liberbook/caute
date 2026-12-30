//! The bus daemon's side of a socket pair, for tests of D-Bus clients.

use std::io::Write;
use std::os::unix::net::UnixStream;

use crate::{Kind, Message, MessageReader, Value, BUS_NAME};

/// Plays the bus (and any service on it) for one client connection.
/// Every method panics on anything unexpected: it is for tests only.
#[derive(Debug)]
pub struct FakeBus {
    stream: UnixStream,
    reader: MessageReader<UnixStream>,
    serial: u32,
    /// Messages read while waiting for something else.
    pub held: Vec<Message>,
}

impl FakeBus {
    pub fn new(stream: UnixStream) -> Self {
        let reader = MessageReader::new(stream.try_clone().expect("clone"));
        Self { stream, reader, serial: 100, held: Vec::new() }
    }

    /// SASL EXTERNAL then Hello, answered with `unique_name`.
    pub fn accept(&mut self, unique_name: &str) {
        assert!(self.reader.read_line().expect("auth").starts_with("\0AUTH EXTERNAL "));
        self.stream.write_all(b"OK 0123456789abcdef\r\n").expect("write");
        assert_eq!(self.reader.read_line().expect("begin"), "BEGIN");
        let hello = self.expect_call("Hello");
        self.reply(&hello, vec![Value::str(unique_name)]);
    }

    /// Sends a message as the bus would forward it (sender filled in).
    pub fn send(&mut self, mut message: Message) -> u32 {
        message.sender.get_or_insert_with(|| BUS_NAME.to_owned());
        self.serial += 1;
        self.stream.write_all(&message.encode(self.serial)).expect("write");
        self.serial
    }

    /// The next message (held ones first).
    pub fn read(&mut self) -> std::io::Result<Message> {
        if !self.held.is_empty() {
            return Ok(self.held.remove(0));
        }
        self.reader.read()
    }

    /// The next message must be a call of `member`.
    pub fn expect_call(&mut self, member: &str) -> Message {
        let message = self.read().expect("read");
        assert_eq!((message.kind, message.member()), (Kind::Call, member), "unexpected {message:?}");
        message
    }

    pub fn reply(&mut self, call: &Message, body: Vec<Value>) {
        self.send(Message::method_return(call, body));
    }

    pub fn reply_error(&mut self, call: &Message, name: &str) {
        self.send(Message::error(call, name, "fake"));
    }

    /// Cuts the connection, as a dying bus would.
    pub fn close(self) {
        let _ = self.stream.shutdown(std::net::Shutdown::Both);
    }
}
