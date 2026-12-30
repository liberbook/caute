//! The application layer: what the program can do, independent of how it is
//! shown and of how the chat core is reached.
//!
//! * [`ports`] - the interfaces this layer needs from the outside world.
//!   Infrastructure crates implement them; tests use small fakes.
//! * [`events`] - what the outside world reports back.
//! * [`state`] - the application state, changed only by [`state::AppState::apply`]
//!   over [`events::DomainEvent`]s, and the [`state::Store`] that lets views observe it.
//! * [`usecases`] - one type per action (or a small cohesive set of methods):
//!   everything that changes the core or the state.
//! * [`queries`] - the read-only questions views may ask; nothing in it changes anything.
//! * [`scripts`] - running the user's own scripts on the text being written.
//! * [`spelling`] - checking the words of a message being written, on threads of its own.
//! * [`App`] - the use cases wired to a set of ports, plus the worker that
//!   runs them off the user-interface thread.

pub mod error;
pub mod events;
pub mod notifications;
pub mod ports;
pub mod queries;
pub mod scripts;
pub mod spelling;
pub mod state;
#[cfg(feature = "testing")]
pub mod testing;
pub mod usecases;

mod app;
mod worker;

pub use app::{App, Ports};
pub use error::{AppError, Result};
pub use worker::Worker;
