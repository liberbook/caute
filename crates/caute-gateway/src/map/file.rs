//! Files attached to messages.

use caute_domain::{FileId, FileTransfer, TransferDirection, TransferState};
use caute_wire::model as wire;

/// A file as the domain sees it. `sent` is the direction of the message, used
/// when the file's own status does not say which way it travels.
pub fn transfer(file: &wire::CIFile, sent: bool) -> FileTransfer {
    use wire::CIFileStatus as S;
    let direction = match &file.file_status {
        S::SndStored | S::SndTransfer { .. } | S::SndCancelled | S::SndComplete | S::SndError { .. } | S::SndWarning { .. } => {
            TransferDirection::Sending
        }
        S::RcvInvitation
        | S::RcvAccepted
        | S::RcvTransfer { .. }
        | S::RcvAborted
        | S::RcvComplete
        | S::RcvCancelled
        | S::RcvError { .. }
        | S::RcvWarning { .. } => TransferDirection::Receiving,
        S::Invalid { .. } | S::Unknown(_) if sent => TransferDirection::Sending,
        S::Invalid { .. } | S::Unknown(_) => TransferDirection::Receiving,
    };
    FileTransfer {
        id: FileId(file.file_id),
        name: caute_domain::sanitize::file_name(&file.file_name),
        size: size(file.file_size),
        direction,
        state: state(&file.file_status),
        local_path: file.file_source.as_ref().map(|source| source.file_path.clone()),
        encryption: file
            .file_source
            .as_ref()
            .and_then(|source| source.crypto_args.as_ref())
            .map(|args| (args.file_key.clone(), args.file_nonce.clone())),
    }
}

pub fn state(status: &wire::CIFileStatus) -> TransferState {
    use wire::CIFileStatus as S;
    match status {
        S::RcvInvitation => TransferState::Offered,
        S::SndStored | S::RcvAccepted => TransferState::Waiting,
        S::SndTransfer { snd_progress, snd_total } => TransferState::Running { done: size(*snd_progress), total: size(*snd_total) },
        S::RcvTransfer { rcv_progress, rcv_total } => TransferState::Running { done: size(*rcv_progress), total: size(*rcv_total) },
        S::SndComplete | S::RcvComplete => TransferState::Complete,
        S::SndCancelled | S::RcvCancelled => TransferState::Cancelled,
        S::SndError { snd_file_error } => TransferState::Failed { reason: reason(snd_file_error), temporary: false },
        S::RcvError { rcv_file_error } => TransferState::Failed { reason: reason(rcv_file_error), temporary: false },
        // A warning is a failure the core keeps retrying, or the user can.
        S::SndWarning { snd_file_error } => TransferState::Failed { reason: reason(snd_file_error), temporary: true },
        S::RcvWarning { rcv_file_error } => TransferState::Failed { reason: reason(rcv_file_error), temporary: true },
        // Stopped half way (the program was closed): may be asked for again.
        S::RcvAborted => TransferState::Failed { reason: "The download was interrupted.".to_owned(), temporary: true },
        S::Invalid { text } => TransferState::Failed { reason: text.clone(), temporary: false },
        S::Unknown(unknown) => TransferState::Failed { reason: format!("Unknown file state `{}`.", unknown.tag), temporary: false },
    }
}

fn reason(error: &wire::FileError) -> String {
    match error {
        wire::FileError::Auth => "The file was deleted from the server or the link is wrong.".to_owned(),
        wire::FileError::Blocked { server } => format!("The file was blocked by the server {server}."),
        wire::FileError::NoFile => "The file was not found; it was probably deleted or cancelled.".to_owned(),
        wire::FileError::Relay { srv_error } => format!("File server error: {}.", srv_error.tag),
        wire::FileError::Other { file_error } => file_error.clone(),
        wire::FileError::Unknown(unknown) => format!("File error: {}.", unknown.tag),
    }
}

fn size(value: i64) -> u64 {
    u64::try_from(value).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::fixtures::{fixture, response};
    use caute_wire::responses::Response;

    fn file_of(response: Response) -> wire::CIFile {
        let item = match response {
            Response::RcvFileComplete { chat_item } | Response::SndFileCompleteXftp { chat_item } => chat_item,
            Response::NewChatItems { mut chat_items } => Box::new(chat_items.remove(0)),
            Response::RcvFileProgressXftp { chat_item, .. } => chat_item.unwrap(),
            other => panic!("no file in {other:?}"),
        };
        item.chat_item.file.unwrap()
    }

    #[test]
    fn an_offered_file_then_a_received_encrypted_one() {
        let offered = transfer(&file_of(response(fixture!("event_new_chat_items_file"))), false);
        assert_eq!((offered.name.as_str(), offered.size, offered.direction), ("small.bin", 5000, TransferDirection::Receiving));
        assert!(offered.state == TransferState::Offered && offered.can_receive() && offered.local_path.is_none());

        let running = transfer(&file_of(response(fixture!("event_rcv_file_progress_xftp"))), false);
        assert_eq!(running.state, TransferState::Running { done: 65536, total: 65536 });

        let received = transfer(&file_of(response(fixture!("event_rcv_file_complete"))), false);
        assert!(received.is_available());
        assert_eq!(received.local_path.as_deref(), Some("small.bin"));
        assert!(received.encryption.is_some_and(|(key, nonce)| !key.is_empty() && !nonce.is_empty()));
    }

    #[test]
    fn names_from_others_cannot_spoof() {
        let mut file = file_of(response(fixture!("event_rcv_file_complete")));
        file.file_name = "invoice\u{202E}fdp.exe".into();
        assert_eq!(transfer(&file, false).name, "invoicefdp.exe");
        file.file_name = "../x".into();
        assert_eq!(transfer(&file, false).name, ".._x");
    }

    #[test]
    fn a_sent_file() {
        let sent = transfer(&file_of(response(fixture!("event_snd_file_complete_xftp"))), true);
        assert_eq!((sent.direction, &sent.state), (TransferDirection::Sending, &TransferState::Complete));
        assert!(sent.encryption.is_none() && sent.is_available());
    }

    #[test]
    fn failures_say_whether_a_retry_makes_sense() {
        let status = |json: &str| state(&serde_json::from_str(json).unwrap());
        assert!(matches!(status(r#"{"type":"rcvError","rcvFileError":{"type":"auth"}}"#), TransferState::Failed { temporary: false, .. }));
        assert!(matches!(
            status(r#"{"type":"rcvWarning","rcvFileError":{"type":"relay","srvError":{"type":"host"}}}"#),
            TransferState::Failed { temporary: true, reason } if reason == "File server error: host."
        ));
        assert!(matches!(status(r#"{"type":"rcvAborted"}"#), TransferState::Failed { temporary: true, .. }));
        assert_eq!(status(r#"{"type":"sndCancelled"}"#), TransferState::Cancelled);
        assert!(matches!(status(r#"{"type":"rcvTeleported"}"#), TransferState::Failed { temporary: false, .. }));
    }
}
