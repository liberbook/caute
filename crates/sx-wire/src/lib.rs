//! The JSON API of the SimpleX chat core as Rust types.
//!
//! * [`commands`] builds the command strings the core parses, the same ones
//!   the official app sends.
//! * [`envelope`] opens the `{"result": ...}` / `{"error": ...}` wrapper.
//! * [`responses`] and [`model`] are what the core answers and reports.
//!
//! Nothing here knows the chat domain; the gateway maps these types to it.
//!
//! Decoding is tolerant on purpose, because the core is newer than the
//! sources these types were written from: unknown fields are ignored, missing
//! ones take a default, and every tagged union has an `Unknown` variant that
//! keeps the tag and the JSON. An unknown response or event is never an error.

#[macro_use]
mod tolerant;

pub mod commands;
pub mod envelope;
pub mod model;
pub mod responses;

pub use envelope::{decode, parse, ChatError, DecodeError, Reply};
pub use tolerant::Unknown;
