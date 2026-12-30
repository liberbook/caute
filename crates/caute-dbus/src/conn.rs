//! Reaching the session bus: its address, the socket, SASL EXTERNAL, Hello.

use std::io::{self, Write};
use std::os::unix::fs::MetadataExt;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::message::{Kind, Message, MessageReader};
use crate::value::Value;

pub const BUS_NAME: &str = "org.freedesktop.DBus";
pub const BUS_PATH: &str = "/org/freedesktop/DBus";

/// A write that cannot finish in this time means a stuck peer; the caller
/// (often the program's UI thread) must not wait longer.
const WRITE_TIMEOUT: Duration = Duration::from_secs(1);
/// How long the bus may take to answer the authentication and Hello.
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(30);

/// Where a bus listens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    Path(PathBuf),
    /// A Linux abstract socket name (without the leading nul).
    Abstract(Vec<u8>),
}

/// The session bus address, when the environment has one.
pub fn session_address() -> Option<String> {
    std::env::var("DBUS_SESSION_BUS_ADDRESS").ok().filter(|address| !address.is_empty())
}

/// The unix sockets of an address list (`;` separated, `key=value` pairs
/// after the transport, values `%`-escaped). Other transports and keys
/// (`guid=`, `tcp:` ...) are skipped.
pub fn parse_address(address: &str) -> Vec<Target> {
    let mut targets = Vec::new();
    for entry in address.split(';') {
        let Some(pairs) = entry.strip_prefix("unix:") else { continue };
        for pair in pairs.split(',') {
            let Some((key, value)) = pair.split_once('=') else { continue };
            let Some(value) = unescape(value) else { continue };
            match key {
                "path" => {
                    use std::os::unix::ffi::OsStringExt;
                    targets.push(Target::Path(PathBuf::from(std::ffi::OsString::from_vec(value))));
                }
                "abstract" => targets.push(Target::Abstract(value)),
                _ => {}
            }
        }
    }
    targets
}

fn unescape(value: &str) -> Option<Vec<u8>> {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = std::str::from_utf8(bytes.get(i + 1..i + 3)?).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    Some(out)
}

fn connect_target(target: &Target) -> io::Result<UnixStream> {
    match target {
        Target::Path(path) => UnixStream::connect(path),
        #[cfg(target_os = "linux")]
        Target::Abstract(name) => {
            use std::os::linux::net::SocketAddrExt;
            UnixStream::connect_addr(&std::os::unix::net::SocketAddr::from_abstract_name(name)?)
        }
        #[cfg(not(target_os = "linux"))]
        Target::Abstract(_) => Err(io::ErrorKind::Unsupported.into()),
    }
}

/// Connects to the first socket of the address that answers.
pub fn connect(address: &str) -> io::Result<UnixStream> {
    let mut last = io::Error::new(io::ErrorKind::NotFound, "no unix socket in the bus address");
    for target in parse_address(address) {
        match connect_target(&target) {
            Ok(stream) => return Ok(stream),
            Err(e) => last = e,
        }
    }
    Err(last)
}

/// The writing half of a connection, shared by the reading thread and the
/// threads that send signals. Each message is written whole under the lock.
#[derive(Debug)]
pub struct Sender {
    stream: Mutex<UnixStream>,
    /// Outside the lock, so a stop can cut the connection while a write waits.
    control: UnixStream,
    serial: AtomicU32,
}

impl Sender {
    pub fn new(stream: &UnixStream) -> io::Result<Self> {
        stream.set_write_timeout(Some(WRITE_TIMEOUT))?;
        Ok(Self { stream: Mutex::new(stream.try_clone()?), control: stream.try_clone()?, serial: AtomicU32::new(1) })
    }

    pub fn write_raw(&self, bytes: &[u8]) -> io::Result<()> {
        let mut stream = self.stream.lock().unwrap_or_else(|p| p.into_inner());
        let result = stream.write_all(bytes);
        if result.is_err() {
            // Half a message may be out: the stream is useless from here.
            self.shutdown();
        }
        result
    }

    /// Sends a message and gives the serial it got.
    pub fn send(&self, message: &Message) -> io::Result<u32> {
        let mut serial = self.serial.fetch_add(1, Ordering::Relaxed);
        if serial == 0 {
            serial = self.serial.fetch_add(1, Ordering::Relaxed);
        }
        self.write_raw(&message.encode(serial))?;
        Ok(serial)
    }

    /// Ends the connection; the reading thread then sees an error.
    pub fn shutdown(&self) {
        let _ = self.control.shutdown(std::net::Shutdown::Both);
    }
}

/// The user id the EXTERNAL mechanism proves, read without libc.
fn current_uid() -> io::Result<u32> {
    Ok(std::fs::metadata("/proc/self")?.uid())
}

/// SASL EXTERNAL: the bus checks our uid from the socket's credentials.
pub fn authenticate(sender: &Sender, reader: &mut MessageReader<UnixStream>, uid: u32) -> io::Result<()> {
    let hex: String = uid.to_string().bytes().map(|b| format!("{b:02x}")).collect();
    sender.write_raw(format!("\0AUTH EXTERNAL {hex}\r\n").as_bytes())?;
    let answer = reader.read_line()?;
    if !answer.starts_with("OK ") {
        let _ = sender.write_raw(b"CANCEL\r\n");
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, format!("bus refused authentication: {answer}")));
    }
    sender.write_raw(b"BEGIN\r\n")
}

/// Hello: required before anything else; gives our unique name.
pub fn hello(sender: &Sender, reader: &mut MessageReader<UnixStream>) -> io::Result<String> {
    let serial = sender.send(&Message::call(BUS_NAME, BUS_PATH, BUS_NAME, "Hello", Vec::new()))?;
    loop {
        let message = reader.read()?;
        if message.reply_serial != Some(serial) {
            continue;
        }
        return match (message.kind, message.body.first().and_then(Value::as_str)) {
            (Kind::Return, Some(name)) => Ok(name.to_owned()),
            _ => Err(io::Error::new(io::ErrorKind::InvalidData, "Hello failed")),
        };
    }
}

/// A connection after Hello.
#[derive(Debug)]
pub struct Connection {
    pub reader: MessageReader<UnixStream>,
    pub unique_name: String,
}

/// Authenticates and says Hello on a connected socket. `sender` is made by
/// the caller beforehand so it can cut the connection while this waits.
pub fn handshake(stream: UnixStream, sender: Arc<Sender>) -> io::Result<Connection> {
    stream.set_read_timeout(Some(HANDSHAKE_TIMEOUT))?;
    let mut reader = MessageReader::new(stream.try_clone()?);
    authenticate(&sender, &mut reader, current_uid()?)?;
    let unique_name = hello(&sender, &mut reader)?;
    // From here the reading thread sleeps until something arrives.
    stream.set_read_timeout(None)?;
    Ok(Connection { reader, unique_name })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_are_parsed() {
        assert_eq!(parse_address("unix:path=/run/user/1000/bus"), [Target::Path("/run/user/1000/bus".into())]);
        assert_eq!(
            parse_address("unix:abstract=/tmp/dbus-X%2cY,guid=0123;tcp:host=x,port=1;unix:path=/a%20b"),
            [Target::Abstract(b"/tmp/dbus-X,Y".to_vec()), Target::Path("/a b".into())]
        );
        assert!(parse_address("unix:path=%zz").is_empty());
        assert!(parse_address("unix:path=%4").is_empty());
        assert!(parse_address("tcp:host=localhost").is_empty());
        assert!(parse_address("").is_empty());
    }

    #[test]
    fn connect_reaches_a_listening_socket() {
        let dir = std::env::temp_dir().join(format!("caute-dbus-conn-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("bus");
        let _ = std::fs::remove_file(&path);
        let listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
        let stream = connect(&format!("unix:path=/nonexistent/x;unix:path={}", path.display()));
        assert!(stream.is_ok());
        assert!(listener.accept().is_ok());
        assert!(connect("unix:path=/nonexistent/x").is_err());
        assert!(connect("tcp:host=x").is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sasl_external_and_hello() {
        let (ours, theirs) = UnixStream::pair().unwrap();
        let bus = std::thread::spawn(move || {
            let mut reader = MessageReader::new(theirs.try_clone().unwrap());
            let auth = reader.read_line().unwrap();
            assert_eq!(auth, "\0AUTH EXTERNAL 31303030");
            let mut writer = theirs;
            writer.write_all(b"OK 1234deadbeef\r\n").unwrap();
            assert_eq!(reader.read_line().unwrap(), "BEGIN");
            let hello = reader.read().unwrap();
            assert_eq!((hello.member(), hello.destination.as_deref()), ("Hello", Some(BUS_NAME)));
            let mut reply = Message::method_return(&hello, vec![Value::str(":1.42")]);
            reply.sender = Some(BUS_NAME.into());
            // A signal first: Hello must wait for its own reply.
            writer.write_all(&Message::signal(BUS_PATH, BUS_NAME, "NameAcquired", vec![Value::str(":1.42")]).encode(1)).unwrap();
            writer.write_all(&reply.encode(2)).unwrap();
        });
        let sender = Sender::new(&ours).unwrap();
        let mut reader = MessageReader::new(ours.try_clone().unwrap());
        authenticate(&sender, &mut reader, 1000).unwrap();
        assert_eq!(hello(&sender, &mut reader).unwrap(), ":1.42");
        bus.join().unwrap();
    }

    #[test]
    fn a_refusal_is_an_error() {
        let (ours, mut theirs) = UnixStream::pair().unwrap();
        theirs.write_all(b"REJECTED EXTERNAL\r\n").unwrap();
        let sender = Sender::new(&ours).unwrap();
        let mut reader = MessageReader::new(ours.try_clone().unwrap());
        assert_eq!(authenticate(&sender, &mut reader, 5).unwrap_err().kind(), io::ErrorKind::PermissionDenied);
    }
}
