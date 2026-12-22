//! The subset of D-Bus this client needs, written here instead of taking a
//! D-Bus library: a unix socket to the session bus, SASL EXTERNAL, the
//! marshalling of the basic and container types (no doubles, no unix fds)
//! and the message header. Used by the tray (StatusNotifierItem) and the
//! desktop notifier; it knows nothing about either.
//!
//! Nothing here owns a thread: [`Sender`] writes whole messages under a
//! lock, [`MessageReader`] blocks until a whole message is in. A client
//! typically does:
//!
//! ```no_run
//! # fn main() -> std::io::Result<()> {
//! use std::sync::Arc;
//! let address = sx_dbus::session_address().expect("no session bus");
//! let stream = sx_dbus::connect(&address)?;
//! let sender = Arc::new(sx_dbus::Sender::new(&stream)?);
//! let mut connection = sx_dbus::handshake(stream, Arc::clone(&sender))?;
//! sender.send(&sx_dbus::Message::call(sx_dbus::BUS_NAME, sx_dbus::BUS_PATH, sx_dbus::BUS_NAME, "ListNames", vec![]))?;
//! let _reply = connection.reader.read()?;
//! # Ok(()) }
//! ```

mod conn;
mod message;
mod value;

#[cfg(any(test, feature = "testing"))]
pub mod testing;

pub use conn::{authenticate, connect, handshake, hello, parse_address, session_address, Connection, Sender, Target, BUS_NAME, BUS_PATH};
pub use message::{Kind, Message, MessageReader, NO_REPLY_EXPECTED};
pub use value::{signature_of, DecodeError, Value};
