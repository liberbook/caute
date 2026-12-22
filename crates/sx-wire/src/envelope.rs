//! The wrapper around everything the core returns: `{"result": {...}}` for a
//! response or an event, `{"error": {...}}` for a failure.

use std::fmt;

use serde_json::Value;

use crate::responses::Response;

/// A decoded answer or event.
#[derive(Debug, Clone, PartialEq)]
pub enum Reply {
    Result {
        /// The profile the response is about, when it names one.
        user_id: Option<i64>,
        response: Box<Response>,
    },
    Error(ChatError),
}

/// A failure reported by the core.
///
/// The core's errors are deeply nested unions that differ between versions;
/// only their tags are read here: the outer `type` and the tags nested in it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ChatError {
    /// `error`, `errorAgent`, `errorStore`, `errorDatabase`, ...
    pub category: String,
    /// The nested `type` tags, outermost first: `["CONN", "NOT_FOUND"]`.
    pub tags: Vec<String>,
    /// A message for people, when the error carries one.
    pub message: Option<String>,
    pub raw: Value,
}

impl ChatError {
    pub fn from_raw(raw: Value) -> Self {
        let category = raw.get("type").and_then(Value::as_str).unwrap_or_default().to_owned();
        let mut tags = Vec::new();
        let mut message = None;
        if let Some(fields) = raw.as_object() {
            for (name, value) in fields.iter().filter(|(name, _)| name.as_str() != "type") {
                collect(name, value, &mut tags, &mut message);
            }
        }
        Self { category, tags, message, raw }
    }

    /// The innermost tag, which names the actual problem.
    pub fn reason(&self) -> &str {
        self.tags.last().map_or(self.category.as_str(), String::as_str)
    }

    pub fn has_tag(&self, tag: &str) -> bool {
        self.tags.iter().any(|t| t == tag)
    }
}

/// Walks the error's fields in depth, noting tags and the first message text.
fn collect(name: &str, value: &Value, tags: &mut Vec<String>, message: &mut Option<String>) {
    match value {
        Value::Object(fields) => {
            if let Some(tag) = fields.get("type").and_then(Value::as_str) {
                tags.push(tag.to_owned());
            }
            for (name, value) in fields.iter().filter(|(name, _)| name.as_str() != "type") {
                collect(name, value, tags, message);
            }
        }
        Value::String(text) if message.is_none() && is_message_field(name) && !text.is_empty() => {
            *message = Some(text.clone());
        }
        _ => {}
    }
}

fn is_message_field(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    name.contains("message") || name.contains("error") || name == "text" || name == "errcontext"
}

/// The text was not an envelope at all.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodeError(pub String);

impl fmt::Display for DecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "unreadable answer from the chat core: {}", self.0)
    }
}

impl std::error::Error for DecodeError {}

/// Decodes one string returned by `chat_send_cmd` or `chat_recv_msg_wait`.
///
/// Fails only when the text is not JSON or has neither `result` nor `error`;
/// a response of an unknown kind is `Response::Unknown`.
pub fn decode(json: &str) -> Result<Reply, DecodeError> {
    let mut envelope: Value = serde_json::from_str(json).map_err(|error| DecodeError(error.to_string()))?;
    if let Some(result) = envelope.get_mut("result").map(Value::take) {
        let user_id = result.get("user").and_then(|user| user.get("userId")).and_then(Value::as_i64);
        let response =
            serde_json::from_value::<Response>(result).map_err(|error| DecodeError(error.to_string()))?;
        return Ok(Reply::Result { user_id, response: Box::new(response) });
    }
    if let Some(error) = envelope.get_mut("error").map(Value::take) {
        return Ok(Reply::Error(ChatError::from_raw(error)));
    }
    let shown: String = json.chars().take(80).collect();
    Err(DecodeError(format!("neither a result nor an error: {shown}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn error(json: &str) -> ChatError {
        match decode(json) {
            Ok(Reply::Error(error)) => error,
            other => panic!("expected an error, got {other:?}"),
        }
    }

    #[test]
    fn errors_expose_their_tags() {
        let none = error(r#"{"error":{"type":"error","errorType":{"type":"noActiveUser"}}}"#);
        assert_eq!((none.category.as_str(), none.reason()), ("error", "noActiveUser"));

        let store = error(r#"{"error":{"type":"errorStore","storeError":{"type":"contactNotFound","contactId":99}}}"#);
        assert_eq!((store.category.as_str(), store.reason()), ("errorStore", "contactNotFound"));

        let agent = error(
            r#"{"error":{"type":"errorAgent","agentError":{"type":"CONN","connErr":{"type":"NOT_FOUND"},"errContext":""},"agentConnId":""}}"#,
        );
        assert_eq!(agent.tags, ["CONN", "NOT_FOUND"]);
        assert!(agent.has_tag("CONN") && agent.message.is_none());

        let command = error(r#"{"error":{"type":"error","errorType":{"type":"commandError","message":"Failed reading: empty"}}}"#);
        assert_eq!(command.message.as_deref(), Some("Failed reading: empty"));
    }

    #[test]
    fn an_unknown_result_is_not_an_error() {
        let Ok(Reply::Result { user_id, response }) = decode(r#"{"result":{"type":"fromTheFuture","user":{"userId":3},"x":1}}"#)
        else {
            panic!("expected a result")
        };
        assert_eq!(user_id, Some(3));
        assert_eq!(response.unknown_tag(), Some("fromTheFuture"));
    }

    #[test]
    fn text_that_is_no_envelope_is_reported() {
        assert!(decode("").is_err());
        assert!(decode("{}").is_err());
        assert!(decode("[1]").is_err());
    }
}
