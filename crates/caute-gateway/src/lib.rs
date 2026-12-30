//! The application's ports implemented on the SimpleX chat core.
//!
//! This crate is the adapter between two vocabularies: the application's
//! (`caute-application` ports, `caute-domain` types) and the core's (command
//! strings and JSON, `caute-wire`). Nothing of the second leaves this crate.
//!
//! * [`CoreGateway`] is the one object that implements the ports: `Session`,
//!   `EventStream`, `Profiles`, `ChatRepository`, `Messaging`,
//!   `FileTransfers`, `LocalFiles`, `Markdown`, `Connections`, `Contacts`,
//!   `Groups`, and those added later: `ChatPreferences`, `MessageLifetimes`,
//!   `GroupMembers`, `ReactionDetails`, `GroupLinks`, `TagEditor`,
//!   `PreparedConnections`, `NetworkControl`, `Servers`, `Database`,
//!   `CoreControl`, `Privacy`, `ProfileEditor` and `Console`. It is built from a [`GatewayConfig`] at the composition
//!   root and shared as an `Arc`; [`CoreGateway::ports`] gives it as each port.
//! * [`NetworkConfig`] carries the classic app's saved network settings to
//!   the core, so a configured proxy is used from the first connection.
//! * `map` holds the pure functions from JSON types to domain types, tested
//!   on responses recorded from the real core.
//!
//! Calls block until the core answers; the application runs them on its
//! worker thread and reads events on another.

mod chats;
mod config;
mod console;
mod database;
mod errors;
mod files;
mod gateway;
mod groups;
mod linking;
mod map;
mod media;
mod members;
mod messaging;
mod network;
mod people;
mod picture;
mod preferences;
mod profiles;
mod reports;
mod session;
mod settings;

pub use config::{Folders, GatewayConfig};
pub use gateway::{CoreGateway, CorePorts};
pub use media::{Ffmpeg, FrameSource};
pub use network::{keys as network_keys, KeepAlive, NetworkConfig, Timeout};
pub use caute_ffi::RtsOptions;
