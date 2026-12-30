//! Sending and changing messages.

use std::path::{Path, PathBuf};

use caute_application::ports::{Attachment, AttachmentKind, Messaging, Outgoing};
use caute_application::{AppError, Result};
use caute_domain::{ChatRef, DeleteMode, GroupId, Message, MessageId, Reaction};
use caute_wire::commands::{self, ComposedMessage, FileKey, FileSource, ItemDeleteMode, NewContent};
use caute_wire::model as wire;
use caute_wire::responses::{self, Response};

use crate::errors;
use crate::gateway::{conversation, CoreGateway};
use crate::map;
use crate::media::{self, FrameSource};
use crate::picture::{self, Picture, PictureError};
use crate::session::unexpected;

fn ids(messages: &[MessageId]) -> Vec<i64> {
    messages.iter().map(|id| id.0).collect()
}

fn mapped(items: &[wire::AChatItem]) -> Vec<Message> {
    items
        .iter()
        .filter(|item| map::message::is_shown(&item.chat_item))
        .map(|item| map::message::message(&item.chat_item, &map::chat::peer_name(&item.chat_info)))
        .collect()
}

fn one(item: &wire::AChatItem) -> Message {
    map::message::message(&item.chat_item, &map::chat::peer_name(&item.chat_info))
}

/// The messages that stay visible after a deletion, now marked as deleted.
fn kept(deletions: &[wire::ChatItemDeletion]) -> Vec<Message> {
    deletions.iter().filter_map(|deletion| deletion.to_chat_item.as_ref()).map(one).collect()
}

/// A name in `folder` that no file has yet: `name`, `name_1.ext`, `name_2.ext`, ...
pub(crate) fn free_name(folder: &Path, name: &str) -> String {
    let name = if name.is_empty() { "file" } else { name };
    if !folder.join(name).exists() {
        return name.to_owned();
    }
    let (stem, extension) = match name.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() => (stem, format!(".{extension}")),
        _ => (name, String::new()),
    };
    (1..)
        .map(|n| format!("{stem}_{n}{extension}"))
        .find(|candidate| !folder.join(candidate).exists())
        .unwrap_or_else(|| name.to_owned())
}

/// The content a message is sent with.
/// What was found out about an attachment that makes it more than a file.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Media {
    /// A picture, with its preview.
    Picture(String),
    /// A film, with a preview picture and its length in seconds.
    Video(String, u32),
    /// A voice message of this many seconds.
    Voice(u32),
    /// Nothing more than a file (or no attachment at all).
    Plain,
}

fn content(text: &str, has_attachment: bool, media: Media) -> NewContent {
    let text = text.to_owned();
    match media {
        Media::Picture(image) => NewContent::Image { text, image },
        Media::Video(image, duration) => NewContent::Video { text, image, duration },
        Media::Voice(duration) => NewContent::Voice { text, duration },
        // A film without a frame or a length, a sound that is no voice message: a file.
        Media::Plain if has_attachment => NewContent::File { text },
        Media::Plain => NewContent::Text { text },
    }
}

/// Why messages are not forwarded, from the core's `forwardPlan` for them.
///
/// A file that can still be downloaded is asked for first. When a file is
/// gone for good, what is left of its message (a text, a picture's preview)
/// is forwarded, unless nothing is.
fn forward_problem(plan: &serde_json::Value, asked: usize) -> Option<&'static str> {
    match plan["forwardConfirmation"]["type"].as_str()? {
        "filesNotAccepted" => Some("The file is not downloaded yet. Download it first, then forward the message."),
        "filesInProgress" => Some("The file is still being downloaded. Forward the message when it is complete."),
        _ if plan["chatItemIds"].as_array().is_some_and(|ids| ids.len() < asked) => {
            Some("The file is not on this device, so there is nothing to forward.")
        }
        _ => None,
    }
}

impl CoreGateway {
    /// Puts a copy of the file into the chat's files folder, encrypted when
    /// local files are, and returns how the core should refer to it.
    ///
    /// The core treats the files it is given as its own (it deletes them with
    /// the message), so the user's original is never handed over.
    fn store_outgoing(&self, original: &Path) -> Result<(FileSource, PathBuf)> {
        let name = original.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
        if !original.is_file() {
            return Err(AppError::Io(format!("{} is not a file", original.display())));
        }
        let stored_name = free_name(&self.folders.files, &name);
        let stored = self.folders.files.join(&stored_name);
        let crypto_args = if self.encrypts_local_files() {
            let result = self.core()?.encrypt_file(original, &stored).map_err(|error| errors::ffi_error(&error))?;
            match serde_json::from_str::<wire::WriteFileResult>(&result) {
                Ok(wire::WriteFileResult::Result { crypto_args }) => {
                    Some(FileKey { file_key: crypto_args.file_key, file_nonce: crypto_args.file_nonce })
                }
                Ok(wire::WriteFileResult::Error { write_error }) => return Err(AppError::Io(write_error)),
                _ => return Err(AppError::Io("The file could not be encrypted.".to_owned())),
            }
        } else {
            std::fs::copy(original, &stored).map_err(|error| errors::io_error("The file could not be copied", &error))?;
            None
        };
        Ok((FileSource { file_path: stored_name, crypto_args }, stored))
    }

    /// Stores bytes made by this program (a re-encoded picture) as a file of
    /// the chat, encrypted when local files are.
    fn store_bytes(&self, name: &str, bytes: &[u8]) -> Result<(FileSource, PathBuf)> {
        let stored_name = free_name(&self.folders.files, name);
        let stored = self.folders.files.join(&stored_name);
        let crypto_args = if self.encrypts_local_files() {
            let result = self.core()?.write_file(&stored, bytes).map_err(|error| errors::ffi_error(&error))?;
            match serde_json::from_str::<wire::WriteFileResult>(&result) {
                Ok(wire::WriteFileResult::Result { crypto_args }) => {
                    Some(FileKey { file_key: crypto_args.file_key, file_nonce: crypto_args.file_nonce })
                }
                Ok(wire::WriteFileResult::Error { write_error }) => return Err(AppError::Io(write_error)),
                _ => return Err(AppError::Io("The picture could not be stored.".to_owned())),
            }
        } else {
            std::fs::write(&stored, bytes).map_err(|error| errors::io_error("The picture could not be stored", &error))?;
            None
        };
        Ok((FileSource { file_path: stored_name, crypto_args }, stored))
    }

    /// A picture as the classic app sends one: a preview inside the message
    /// and the picture re-encoded under a neutral name (`IMG_<time>.jpg`), so
    /// neither the camera's notes in the file nor its name leave the device.
    /// An animation is sent as it is. A picture this program cannot prepare
    /// is refused: as a plain file it would take all of that along.
    fn store_picture(&self, original: &Path) -> Result<(String, FileSource, PathBuf)> {
        let refused = |error: PictureError| AppError::Io(format!("{error}. Nothing was sent. An archive sends the file as it is."));
        let picture = Picture::open(original).map_err(refused)?;
        let preview = picture.preview(picture::MAX_PREVIEW_CHARS).map_err(refused)?;
        let (source, path) = if picture.is_animation_format() {
            self.store_outgoing(original)?
        } else {
            let encoded = picture.for_sending(picture::MAX_IMAGE_BYTES).map_err(refused)?;
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
            self.store_bytes(&format!("IMG_{}.{}", map::time::file_stamp(now), encoded.extension), &encoded.bytes)?
        };
        Ok((preview, source, path))
    }

    /// The preview picture and the length of a film, when both can be
    /// found out: the length from the file, the picture with the help of
    /// the optional video tool.
    fn film(&self, video: &Path, frames: Option<&dyn FrameSource>) -> Option<(String, u32)> {
        let seconds = media::whole_seconds(media::mp4_seconds(video)?);
        let frames = frames?;
        std::fs::create_dir_all(&self.folders.temp).ok()?;
        let frame = self.folders.temp.join(format!("frame-{}-{seconds}.jpg", std::process::id()));
        let preview = frames
            .write_frame(video, &frame)
            .then(|| Picture::open(&frame).ok()?.preview(picture::MAX_PREVIEW_CHARS).ok())
            .flatten();
        let _ = std::fs::remove_file(&frame);
        Some((preview?, seconds))
    }

    fn video_frames(&self) -> Option<media::Ffmpeg> {
        self.config.video_tool.clone().map(|program| media::Ffmpeg { program })
    }

    fn new_items(&self, command: &str) -> Result<Vec<Message>> {
        match self.request(command)? {
            Response::NewChatItems { chat_items } => Ok(mapped(&chat_items)),
            other => Err(unexpected(command, &other)),
        }
    }

    fn deleted(&self, command: &str) -> Result<Vec<Message>> {
        match self.request(command)? {
            Response::ChatItemsDeleted { chat_item_deletions, .. } => Ok(kept(&chat_item_deletions)),
            other => Err(unexpected(command, &other)),
        }
    }
}

impl Messaging for CoreGateway {
    fn send(&self, chat: ChatRef, message: Outgoing) -> Result<Vec<Message>> {
        let target = conversation(chat)?;
        let attachment = message.attachment.as_ref();
        let picture = match attachment {
            Some(Attachment { path, kind: AttachmentKind::Image }) if path.is_file() => Some(self.store_picture(path)?),
            _ => None,
        };
        let (media, stored) = match (picture, attachment) {
            (Some((preview, source, path)), _) => (Media::Picture(preview), Some((source, path))),
            (None, Some(attachment)) => {
                let frames = self.video_frames();
                let media = match attachment.kind {
                    AttachmentKind::Voice => media::voice_seconds(&attachment.path).map_or(Media::Plain, Media::Voice),
                    AttachmentKind::Video => self
                        .film(&attachment.path, frames.as_ref().map(|frames| frames as &dyn FrameSource))
                        .map_or(Media::Plain, |(preview, seconds)| Media::Video(preview, seconds)),
                    AttachmentKind::Image | AttachmentKind::File => Media::Plain,
                };
                (media, Some(self.store_outgoing(&attachment.path)?))
            }
            (None, None) => (Media::Plain, None),
        };
        let command_for = |media: Media| {
            let composed = ComposedMessage {
                file_source: stored.as_ref().map(|(source, _)| source.clone()),
                quoted_item_id: message.reply_to.map(|id| id.0),
                msg_content: content(&message.text, attachment.is_some(), media),
                mentions: message.mentions.iter().map(|(name, member)| (name.clone(), member.0)).collect(),
            };
            match chat {
                // Notes are stored, not sent.
                ChatRef::Notes(folder) => commands::create_chat_items(folder, &[composed]),
                _ => commands::send_messages(target, false, message.disappears_after.map(i64::from), &[composed]),
            }
        };
        let mut sent = self.new_items(&command_for(media.clone()));
        if sent.is_err() && matches!(media, Media::Voice(_)) {
            // A chat that does not allow voice messages still takes the
            // sound as a file, which is what the user attached.
            sent = self.new_items(&command_for(Media::Plain));
        }
        if let (Err(_), Some((_, copy))) = (&sent, &stored) {
            // The message was not made, so nothing refers to the copy.
            let _ = std::fs::remove_file(copy);
        }
        sent
    }

    fn edit(&self, chat: ChatRef, message: MessageId, text: &str) -> Result<Message> {
        let target = conversation(chat)?;
        // The content is sent back as it is stored with only the text
        // changed, so pictures, link previews and mentions survive the edit.
        let stored = self.send_raw(&commands::get_chat_item_info(target, message.0))?;
        let stored: serde_json::Value =
            caute_wire::parse(&stored).map_err(|error| AppError::Core(format!("unreadable answer from the chat core: {error}")))?;
        let markdown = self.runtime()?.parse_markdown(text).map_err(|error| errors::ffi_error(&error))?;
        let markdown = serde_json::from_str(&markdown).unwrap_or_default();
        let Some(edited) = responses::edited_message(&stored, text, &markdown) else {
            // Not a message, or an error: let the core say which.
            self.request(&commands::get_chat_item_info(target, message.0))?;
            return Err(AppError::NotAllowed("This message cannot be edited.".to_owned()));
        };
        let command = commands::update_chat_item(target, message.0, false, &edited);
        match self.request(&command)? {
            Response::ChatItemUpdated { chat_item } | Response::ChatItemNotChanged { chat_item } => Ok(one(&chat_item)),
            other => Err(unexpected(&command, &other)),
        }
    }

    fn delete(&self, chat: ChatRef, messages: &[MessageId], mode: DeleteMode) -> Result<Vec<Message>> {
        let mode = match mode {
            DeleteMode::ForMe => ItemDeleteMode::Internal,
            DeleteMode::ForEveryone => ItemDeleteMode::Broadcast,
        };
        self.deleted(&commands::delete_chat_items(conversation(chat)?, &ids(messages), mode))
    }

    fn moderate(&self, group: GroupId, messages: &[MessageId]) -> Result<Vec<Message>> {
        self.deleted(&commands::delete_member_chat_items(group.0, &ids(messages)))
    }

    fn react(&self, chat: ChatRef, message: MessageId, reaction: &Reaction, add: bool) -> Result<Message> {
        let command = commands::chat_item_reaction(conversation(chat)?, message.0, add, &reaction.0);
        match self.request(&command)? {
            Response::ChatItemReaction { reaction, .. } => {
                Ok(map::message::message(&reaction.chat_reaction.chat_item, &map::chat::peer_name(&reaction.chat_info)))
            }
            other => Err(unexpected(&command, &other)),
        }
    }

    fn forward(&self, from: ChatRef, messages: &[MessageId], to: ChatRef) -> Result<Vec<Message>> {
        let (to, from, messages) = (conversation(to)?, conversation(from)?, ids(messages));
        // Asked first: the core leaves a file that is not there out, and a
        // message of nothing else with it, without a word.
        let plan = self.value(&commands::plan_forward_chat_items(from, &messages))?;
        if let Some(problem) = forward_problem(&plan, messages.len()) {
            return Err(AppError::NotAllowed(problem.to_owned()));
        }
        self.new_items(&commands::forward_chat_items(to, from, &messages, None))
    }

    fn report(&self, group: GroupId, message: MessageId, reason: &str, text: &str) -> Result<()> {
        self.perform(&commands::report_message(group.0, message.0, reason, text))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::fixtures::{fixture, response};

    #[test]
    fn an_attachment_is_as_much_as_was_found_out_about_it() {
        let plain = |has| content("hi", has, Media::Plain);
        assert_eq!(plain(false), NewContent::Text { text: "hi".into() });
        assert_eq!(plain(true), NewContent::File { text: "hi".into() });
        assert_eq!(content("", true, Media::Voice(7)), NewContent::Voice { text: String::new(), duration: 7 });
        assert_eq!(
            content("look", true, Media::Video("data:image/jpg;base64,AA".into(), 12)),
            NewContent::Video { text: "look".into(), image: "data:image/jpg;base64,AA".into(), duration: 12 }
        );
        assert_eq!(content("", true, Media::Picture("data:".into())), NewContent::Image { text: String::new(), image: "data:".into() });
    }

    #[test]
    fn free_names_do_not_overwrite() {
        let folder = std::env::temp_dir().join(format!("caute-gateway-names-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        assert_eq!(free_name(&folder, "a.txt"), "a.txt");
        std::fs::write(folder.join("a.txt"), b"1").unwrap();
        assert_eq!(free_name(&folder, "a.txt"), "a_1.txt");
        std::fs::write(folder.join("a_1.txt"), b"1").unwrap();
        assert_eq!(free_name(&folder, "a.txt"), "a_2.txt");
        std::fs::write(folder.join("noext"), b"1").unwrap();
        assert_eq!(free_name(&folder, "noext"), "noext_1");
        std::fs::write(folder.join(".hidden"), b"1").unwrap();
        assert_eq!(free_name(&folder, ".hidden"), ".hidden_1");
        assert_eq!(free_name(&folder, ""), "file");
        std::fs::remove_dir_all(&folder).unwrap();
    }

    // review F12
    #[test]
    fn a_picture_that_cannot_be_prepared_is_not_sent_as_it_is() {
        let folder = std::env::temp_dir().join(format!("caute-gateway-unsent-{}", std::process::id()));
        let mut config = crate::GatewayConfig::new(folder.join("data"));
        config.encrypt_local_files = false;
        let gateway = CoreGateway::new(config);
        std::fs::create_dir_all(&gateway.folders.files).unwrap();
        let path = folder.join("IMG at home.jpg");
        std::fs::write(&path, b"\xff\xd8\xff\xe1 GPS and no picture").unwrap();
        let attach = |kind| Outgoing { attachment: Some(Attachment { path: path.clone(), kind }), ..Outgoing::default() };
        let send = |kind| gateway.send(ChatRef::Direct(caute_domain::ContactId(1)), attach(kind)).unwrap_err().to_string();
        let error = send(AttachmentKind::Image);
        assert!(error.contains("IMG at home.jpg is not a picture this program can read") && error.contains("Nothing was sent"), "{error}");
        // The same file attached as a file gets as far as the (closed) core.
        assert!(send(AttachmentKind::File).contains("not open"));
        std::fs::remove_dir_all(&folder).unwrap();
    }

    // review: messaging.rs:277
    #[test]
    fn a_message_whose_file_would_be_left_out_is_not_forwarded() {
        // `CRForwardPlan` of core 7.0.4; not recorded from 7.1.6.
        let plan = |ids: &[i64], confirmation: serde_json::Value| {
            serde_json::json!({"type": "forwardPlan", "itemsCount": 1, "chatItemIds": ids, "forwardConfirmation": confirmation})
        };
        let because = |kind: &str| serde_json::json!({"type": kind, "filesCount": 1});
        let refused = |plan: serde_json::Value| forward_problem(&plan, 1);
        let waiting = serde_json::json!({"type": "filesNotAccepted", "fileIds": [7]});
        // With or without a text beside the file: it can be downloaded first.
        assert!(refused(plan(&[], waiting.clone())).unwrap().contains("not downloaded yet"));
        assert!(refused(plan(&[5], waiting)).unwrap().contains("not downloaded yet"));
        assert!(refused(plan(&[], because("filesInProgress"))).unwrap().contains("still being downloaded"));
        // A file that is gone cannot be waited for: its text goes alone.
        assert!(refused(plan(&[], because("filesMissing"))).unwrap().contains("not on this device"));
        assert!(refused(plan(&[], because("filesFailed"))).unwrap().contains("not on this device"));
        assert_eq!(refused(plan(&[5], because("filesMissing"))), None);
        assert_eq!(refused(serde_json::json!({"type": "forwardPlan", "itemsCount": 1, "chatItemIds": [5]})), None);
    }

    #[test]
    fn a_deletion_returns_what_stays_visible() {
        let Response::ChatItemsDeleted { chat_item_deletions, .. } = response(fixture!("response_chat_items_deleted_moderated"))
        else {
            panic!()
        };
        let marked = kept(&chat_item_deletions);
        assert_eq!(marked.len(), 1);
        assert!(marked[0].deletion.is_some());
        let mut gone = chat_item_deletions;
        gone[0].to_chat_item = None;
        assert!(kept(&gone).is_empty());
    }
}
