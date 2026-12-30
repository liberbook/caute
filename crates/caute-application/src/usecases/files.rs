//! Attached files: receiving, cancelling, opening, saving.

use std::path::Path;

use caute_domain::{ChatRef, FileTransfer, MessageId, TransferState};

use super::message;
use crate::events::DomainEvent;
use crate::ports::{FileTransfers, LocalFiles, Opener};
use crate::state::Store;
use crate::{AppError, Result};

fn file_of(store: &Store, chat: ChatRef, id: MessageId) -> Result<FileTransfer> {
    message(store, chat, id)?.file.ok_or_else(|| AppError::NotFound("The file".into()))
}

fn available(store: &Store, chat: ChatRef, id: MessageId) -> Result<FileTransfer> {
    let file = file_of(store, chat, id)?;
    if file.is_available() {
        Ok(file)
    } else {
        Err(AppError::NotAllowed("The file has not been received yet.".into()))
    }
}

/// Starts downloading the file of a message.
#[allow(missing_debug_implementations)]
#[derive(Clone, Copy)]
pub struct ReceiveFile<'a> {
    pub transfers: &'a dyn FileTransfers,
    pub store: &'a Store,
}

impl ReceiveFile<'_> {
    pub fn execute(&self, chat: ChatRef, id: MessageId) -> Result<()> {
        let file = file_of(self.store, chat, id)?;
        if !file.can_receive() {
            return Err(AppError::NotAllowed("This file cannot be received.".into()));
        }
        self.transfers.receive(file.id)?;
        self.store.dispatch(&DomainEvent::FileProgress { chat, message: id, file: file.id, state: TransferState::Waiting });
        Ok(())
    }
}

/// Stops a transfer that is waiting or running.
#[allow(missing_debug_implementations)]
#[derive(Clone, Copy)]
pub struct CancelFile<'a> {
    pub transfers: &'a dyn FileTransfers,
    pub store: &'a Store,
}

impl CancelFile<'_> {
    pub fn execute(&self, chat: ChatRef, id: MessageId) -> Result<()> {
        let file = file_of(self.store, chat, id)?;
        if !file.can_cancel() {
            return Err(AppError::NotAllowed("This transfer cannot be cancelled.".into()));
        }
        self.transfers.cancel(file.id)?;
        self.store.dispatch(&DomainEvent::FileProgress { chat, message: id, file: file.id, state: TransferState::Cancelled });
        Ok(())
    }
}

/// Opens a received file in the system's program for it.
#[allow(missing_debug_implementations)]
#[derive(Clone, Copy)]
pub struct OpenFile<'a> {
    pub local: &'a dyn LocalFiles,
    pub opener: &'a dyn Opener,
    pub store: &'a Store,
}

impl OpenFile<'_> {
    pub fn execute(&self, chat: ChatRef, id: MessageId) -> Result<()> {
        let file = available(self.store, chat, id)?;
        let path = self.local.readable(&file)?;
        self.opener.open(&path.to_string_lossy())
    }
}

/// A picture pasted from the clipboard, made into a file to attach.
#[allow(missing_debug_implementations)]
#[derive(Clone, Copy)]
pub struct StagePicture<'a> {
    pub local: &'a dyn LocalFiles,
}

impl StagePicture<'_> {
    /// Larger pictures are refused: the classic app sends at most a few
    /// megabytes as a picture too.
    pub const MAX: usize = 20 * 1024 * 1024;

    /// Turns the bytes of a pasted picture into a file to attach. Only PNG
    /// and JPEG, recognised by their first bytes, are taken.
    pub fn execute(&self, bytes: &[u8]) -> Result<std::path::PathBuf> {
        let extension = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
            "png"
        } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
            "jpg"
        } else {
            return Err(crate::AppError::NotAllowed("Only PNG and JPEG pictures can be pasted.".into()));
        };
        if bytes.len() > Self::MAX {
            return Err(crate::AppError::NotAllowed("The picture is too large to send.".into()));
        }
        self.local.stage(&format!("pasted.{extension}"), bytes)
    }
}

/// Saves a copy of a received file where the user chose.
#[allow(missing_debug_implementations)]
#[derive(Clone, Copy)]
pub struct SaveFile<'a> {
    pub local: &'a dyn LocalFiles,
    pub store: &'a Store,
}

impl SaveFile<'_> {
    pub fn execute(&self, chat: ChatRef, id: MessageId, destination: &Path) -> Result<()> {
        let file = available(self.store, chat, id)?;
        let destination = if destination.is_dir() { destination.join(&file.name) } else { destination.to_owned() };
        self.local.export(&file, &destination)
    }
}
