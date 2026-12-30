//! A file attached to a message and the state of its transfer.

use crate::FileId;

/// Which way the file travels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TransferDirection {
    Sending,
    Receiving,
}

/// Where a transfer stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TransferState {
    /// Offered by the sender; the user has not asked for it yet.
    Offered,
    /// Accepted or queued, no bytes moved yet.
    Waiting,
    /// In progress: bytes done out of the total.
    Running { done: u64, total: u64 },
    Complete,
    Cancelled,
    /// Failed; the text explains why. A temporary failure may be retried.
    Failed { reason: String, temporary: bool },
}

/// A file attached to a message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileTransfer {
    pub id: FileId,
    pub name: String,
    pub size: u64,
    pub direction: TransferDirection,
    pub state: TransferState,
    /// Path of the local copy, relative to the files folder, once there is one.
    pub local_path: Option<String>,
    /// Key and nonce when the local copy is stored encrypted.
    pub encryption: Option<(String, String)>,
}

impl FileTransfer {
    /// The user may ask for this file to be downloaded.
    pub fn can_receive(&self) -> bool {
        self.direction == TransferDirection::Receiving
            && matches!(self.state, TransferState::Offered | TransferState::Failed { temporary: true, .. })
    }

    /// The transfer may still be stopped.
    pub fn can_cancel(&self) -> bool {
        matches!(self.state, TransferState::Waiting | TransferState::Running { .. })
            || (self.direction == TransferDirection::Sending && self.state == TransferState::Offered)
    }

    /// The whole file is on this device and can be opened.
    pub fn is_available(&self) -> bool {
        self.local_path.is_some()
            && (self.direction == TransferDirection::Sending || self.state == TransferState::Complete)
    }

    /// Progress from 0 to 100, when the transfer is running.
    pub fn percent(&self) -> Option<u8> {
        match self.state {
            TransferState::Running { done, total } if total > 0 => Some((done.min(total) * 100 / total) as u8),
            TransferState::Complete => Some(100),
            _ => None,
        }
    }

    /// The transfer after `done` bytes out of `total` were moved.
    /// Finished and cancelled transfers do not go back to running.
    pub fn progressed(mut self, done: u64, total: u64) -> Self {
        if !matches!(self.state, TransferState::Complete | TransferState::Cancelled) {
            self.state = TransferState::Running { done, total };
        }
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn incoming(state: TransferState) -> FileTransfer {
        FileTransfer {
            id: FileId(1),
            name: "a.pdf".into(),
            size: 1000,
            direction: TransferDirection::Receiving,
            state,
            local_path: None,
            encryption: None,
        }
    }

    #[test]
    fn an_offered_file_can_be_received_not_opened() {
        let file = incoming(TransferState::Offered);
        assert!(file.can_receive() && !file.is_available() && !file.can_cancel());
    }

    #[test]
    fn a_running_transfer_reports_progress_and_can_be_cancelled() {
        let file = incoming(TransferState::Waiting).progressed(250, 1000);
        assert_eq!(file.percent(), Some(25));
        assert!(file.can_cancel() && !file.can_receive());
    }

    #[test]
    fn a_finished_transfer_stays_finished() {
        let file = incoming(TransferState::Complete).progressed(1, 1000);
        assert_eq!(file.state, TransferState::Complete);
        assert_eq!(file.percent(), Some(100));
    }

    #[test]
    fn only_temporary_failures_can_be_retried() {
        assert!(incoming(TransferState::Failed { reason: "relay".into(), temporary: true }).can_receive());
        assert!(!incoming(TransferState::Failed { reason: "gone".into(), temporary: false }).can_receive());
    }
}
