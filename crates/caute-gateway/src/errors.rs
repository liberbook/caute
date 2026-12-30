//! Turning the core's errors into errors the user can read.

use caute_application::AppError;
use caute_ffi::FfiError;
use caute_wire::{ChatError, DecodeError};

/// A short text for an error of the core.
pub fn describe(error: &ChatError) -> String {
    let reason = error.reason();
    if let Some(text) = known(error) {
        return text.to_owned();
    }
    let mut text = words(reason);
    if let Some(message) = error.message.as_deref().filter(|message| !message.is_empty()) {
        text = format!("{text}: {message}");
    }
    match error.category.as_str() {
        "errorAgent" => format!("Connection error ({})", error.tags.join(" ")),
        "errorDatabase" => format!("Database error: {text}"),
        _ => capitalised(&text),
    }
}

/// Texts for the errors people actually meet.
fn known(error: &ChatError) -> Option<&'static str> {
    let has = |tag: &str| error.has_tag(tag);
    Some(match error.reason() {
        "noActiveUser" => "There is no active profile.",
        "chatNotStarted" => "The chat is not running.",
        "chatNotStopped" => "The chat must be stopped first.",
        "invalidConnReq" => "This is not a valid SimpleX link.",
        "unsupportedConnReq" => "This link needs a newer version of the app.",
        "invalidChatMessage" => "The message could not be read.",
        "contactNotReady" | "contactNotActive" => "The contact is not connected yet.",
        "contactDisabled" => "The connection with this contact is disabled.",
        "groupUserRole" => "Your role in the group does not allow this.",
        "groupMemberNotActive" => "You are not an active member of this group.",
        "groupMemberUserRemoved" => "You were removed from this group.",
        "groupNotJoined" => "You have not joined this group yet.",
        "groupDuplicateMember" => "This contact is already a member of the group.",
        "userExists" => "A profile with this name already exists.",
        "invalidDisplayName" => "This name cannot be used.",
        "cantDeleteActiveUser" => "The active profile cannot be deleted; switch to another one first.",
        "cantDeleteLastUser" => "The only profile cannot be deleted.",
        "cantHideLastUser" => "The only visible profile cannot be hidden.",
        "userUnknown" => "Wrong profile or password.",
        "fileNotApproved" => {
            "The file is on servers you do not use. Receiving it would show your IP address to them."
        }
        "fileAlreadyReceiving" => "The file is already being received.",
        "fileCancelled" => "The file transfer was cancelled.",
        "fileNotReceived" => "The file was not received.",
        "fileSize" | "fileLargeSentInline" => "The file is too large.",
        "userContactLinkNotFound" => "You have no address.",
        "duplicateContactLink" => "You already have an address.",
        "groupLinkNotFound" => "The group has no link.",
        "duplicateGroupLink" => "The group already has a link.",
        "invalidQuote" => "The message replied to cannot be quoted.",
        "invalidChatItemUpdate" => "This message can no longer be edited.",
        "invalidChatItemDelete" => "This message can no longer be deleted for everyone.",
        "TIMEOUT" => "The server did not answer in time.",
        "NETWORK" | "HOST" | "TRANSPORT" => "The server cannot be reached. Check the network connection.",
        "AUTH" if has("SMP") => "The link or connection no longer exists on the server.",
        "QUOTA" => "The recipient's queue is full; the message will be delivered later.",
        "DUPLICATE" if has("CONN") => "You are already connected through this link.",
        _ => return None,
    })
}

/// `contactNotFound` -> `contact not found`, `NOT_FOUND` -> `not found`.
fn words(tag: &str) -> String {
    let mut out = String::new();
    let mut previous_lower = false;
    for c in tag.chars() {
        if c == '_' || c == '-' {
            out.push(' ');
            previous_lower = false;
            continue;
        }
        if c.is_uppercase() && previous_lower {
            out.push(' ');
        }
        previous_lower = c.is_lowercase() || c.is_ascii_digit();
        out.extend(c.to_lowercase());
    }
    out
}

fn capitalised(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => "The chat core reported an error".to_owned(),
    }
}

/// The application error for an error of the core.
pub fn chat_error(error: &ChatError) -> AppError {
    let reason = error.reason();
    match reason.strip_suffix("NotFound") {
        // "The contact was not found", "The chat item was not found", ...
        Some(what) if error.category == "errorStore" && known(error).is_none() && !what.is_empty() => {
            AppError::NotFound(format!("The {}", words(what)))
        }
        _ => AppError::Core(describe(error)),
    }
}

pub fn ffi_error(error: &FfiError) -> AppError {
    match error {
        FfiError::File(_) => AppError::Io(error.to_string()),
        FfiError::Unsupported(name) => AppError::Unsupported(format!("`{name}` of the chat core")),
        _ => AppError::Core(error.to_string()),
    }
}

pub fn decode_error(error: &DecodeError) -> AppError {
    AppError::Core(error.to_string())
}

/// The core answered with something the caller cannot use.
pub fn unexpected(command: &str, tag: &str) -> AppError {
    let name = command.split(' ').next().unwrap_or(command);
    AppError::Core(format!("Unexpected answer `{tag}` to `{name}` from the chat core"))
}

pub fn io_error(what: &str, error: &std::io::Error) -> AppError {
    AppError::Io(format!("{what}: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use caute_wire::{decode, Reply};

    fn error(json: &str) -> ChatError {
        match decode(json) {
            Ok(Reply::Error(error)) => error,
            other => panic!("expected an error: {other:?}"),
        }
    }

    #[test]
    fn recorded_errors_read_well() {
        let none = error(include_str!("../../../fixtures/core-7.1.6/active_user_none.json"));
        assert_eq!(chat_error(&none), AppError::Core("There is no active profile.".into()));
        let link = error(include_str!("../../../fixtures/core-7.1.6/error_invalid_link.json"));
        assert_eq!(describe(&link), "This is not a valid SimpleX link.");
        let address = error(include_str!("../../../fixtures/core-7.1.6/show_address.json"));
        assert_eq!(describe(&address), "You have no address.");
        let missing = error(include_str!("../../../fixtures/core-7.1.6/error_contact_not_found.json"));
        assert_eq!(chat_error(&missing).to_string(), "The contact was not found");
        let stopped = error(include_str!("../../../fixtures/core-7.1.6/error_chat_not_started.json"));
        assert_eq!(describe(&stopped), "The chat is not running.");
        let agent = error(include_str!("../../../fixtures/core-7.1.6/event_error_agent.json"));
        assert_eq!(describe(&agent), "Connection error (CONN NOT_FOUND)");
        let store = error(include_str!("../../../fixtures/core-7.1.6/event_error_store.json"));
        assert_eq!(chat_error(&store).to_string(), "The connection was not found");
    }

    #[test]
    fn unknown_errors_are_spelled_out() {
        let command = error(r#"{"error":{"type":"error","errorType":{"type":"commandError","message":"Failed reading: empty"}}}"#);
        assert_eq!(describe(&command), "Command error: Failed reading: empty");
        let new = error(r#"{"error":{"type":"errorFuture","futureError":{"type":"warpDriveOffline"}}}"#);
        assert_eq!(describe(&new), "Warp drive offline");
        assert_eq!(describe(&error(r#"{"error":{}}"#)), "The chat core reported an error");
        let timeout = error(r#"{"error":{"type":"errorAgent","agentError":{"type":"BROKER","brokerErr":{"type":"TIMEOUT"}}}}"#);
        assert_eq!(describe(&timeout), "The server did not answer in time.");
    }

    #[test]
    fn unexpected_answers_name_the_command_only() {
        assert_eq!(
            unexpected("/_send @1 live=off json [...]", "cmdOk").to_string(),
            "Unexpected answer `cmdOk` to `/_send` from the chat core"
        );
    }
}
