//! Starting over: deleting everything the chat keeps on this device.

use crate::Result;

pub trait DataReset: Send + Sync {
    /// Deletes the chat databases and every file of the chat ("delete
    /// database" of the classic app). The chat must be stopped
    /// ([`super::CoreControl::stop_chat`]). Afterwards nothing is open and
    /// [`super::Database::exists`] is false: the next opening creates a new,
    /// empty database. Nothing is told to the contacts or the servers.
    fn delete_all(&self) -> Result<()>;
}
