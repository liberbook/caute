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

/// Parses text from the core.
///
/// The core passes message content of a kind it does not know on as the
/// sender wrote it, and JSON allows numbers and nesting that the parser
/// refuses. What cannot be read becomes `null`, so that one such message does
/// not take the whole chat list with it.
pub fn parse(json: &str) -> serde_json::Result<Value> {
    serde_json::from_str(json).or_else(|_| serde_json::from_str(&readable(json)))
}

/// The JSON with `null` in place of numbers the parser refuses and of
/// everything nested deeper than the parser goes.
fn readable(json: &str) -> String {
    /// `serde_json` refuses the 128th level.
    const DEEPEST: usize = 127;
    let bytes = json.as_bytes();
    let mut out = String::with_capacity(json.len());
    let (mut at, mut depth) = (0, 0);
    while at < bytes.len() {
        let start = at;
        at += 1;
        // Tokens are told apart by ASCII characters only, so the slices below
        // never cut a character.
        let token = match bytes[start] {
            b'"' => {
                while at < bytes.len() && bytes[at] != b'"' {
                    at += if bytes[at] == b'\\' { 2 } else { 1 };
                }
                at += 1;
                json.get(start..at).unwrap_or(&json[start..])
            }
            b'-' | b'0'..=b'9' => {
                while at < bytes.len() && matches!(bytes[at], b'0'..=b'9' | b'.' | b'e' | b'E' | b'+' | b'-') {
                    at += 1;
                }
                let number = &json[start..at];
                // The parser that refuses a number decides: its limit is not
                // exactly the one of `str::parse::<f64>`.
                if serde_json::from_str::<Value>(number).is_ok() { number } else { "null" }
            }
            b'{' | b'[' => {
                depth += 1;
                if depth == DEEPEST + 1 {
                    out.push_str("null");
                    continue;
                }
                &json[start..at]
            }
            b'}' | b']' => {
                depth = depth.saturating_sub(1);
                if depth == DEEPEST {
                    continue;
                }
                &json[start..at]
            }
            _ => {
                while at < bytes.len() && !matches!(bytes[at], b'"' | b'-' | b'0'..=b'9' | b'{' | b'[' | b'}' | b']') {
                    at += 1;
                }
                &json[start..at]
            }
        };
        if depth <= DEEPEST {
            out.push_str(token);
        }
    }
    out
}

/// Decodes one string returned by `chat_send_cmd` or `chat_recv_msg_wait`.
///
/// Fails only when the text is not JSON or has neither `result` nor `error`;
/// a response of an unknown kind is `Response::Unknown`.
pub fn decode(json: &str) -> Result<Reply, DecodeError> {
    let mut envelope = parse(json).map_err(|error| DecodeError(error.to_string()))?;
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

    /// A recorded answer in which the content of the first message is
    /// replaced: the core passes content of a kind it does not know on as
    /// the sender wrote it.
    fn with_content(json: &str, content: &str) -> String {
        let at = json.find(r#""msgContent""#).expect("a message");
        let start = at + json[at..].find('{').expect("its content");
        let end = start + json[start..].find('}').expect("a flat object") + 1;
        format!("{}{content}{}", &json[..start], &json[end..])
    }

    // review F2
    #[test]
    fn content_that_no_number_or_stack_can_hold_does_not_hide_the_rest_of_the_answer() {
        let nested = |depth: usize| format!(r#"{{"type":"zzz","text":"hi [{{","x":{}1{}}}"#, "[".repeat(depth), "]".repeat(depth));
        let number = |digits: &str| format!(r#"{{"type":"zzz","text":"hi \"1.0e2000","x":{digits},"y":[{digits}],"z":2.5}}"#);
        let list = include_str!("../../../fixtures/core-7.1.6/get_chats_after.json");
        let event = include_str!("../../../fixtures/core-7.1.6/event_new_chat_items_text.json");
        for content in [number("1.0e2000"), number("-1e999999999999"), nested(120), nested(100_000)] {
            let Ok(Reply::Result { response, .. }) = decode(&with_content(list, &content)) else { panic!("{content:.60}") };
            let Response::ApiChats { chats } = *response else { panic!("{content:.60}") };
            assert_eq!(chats.len(), 3, "{content:.60}");
            assert_eq!(chats.iter().map(|chat| chat.chat_items.len()).sum::<usize>(), 1, "{content:.60}");

            let Ok(Reply::Result { response, .. }) = decode(&with_content(event, &content)) else { panic!("{content:.60}") };
            let Response::NewChatItems { chat_items } = *response else { panic!("{content:.60}") };
            let shown = chat_items[0].chat_item.content.msg_content().unwrap();
            assert!(shown.text().starts_with("hi "), "{content:.60}");
        }
        // Only what cannot be read is lost.
        assert_eq!(
            parse(&number("1.0e2000")).unwrap(),
            serde_json::json!({"type": "zzz", "text": "hi \"1.0e2000", "x": null, "y": [null], "z": 2.5})
        );
        assert!(parse("{\"a\":1e2000").is_err() && parse("[}").is_err(), "text that is not JSON stays an error");
    }

    // second review of F2: numbers that `f64` holds but the parser refuses
    #[test]
    fn a_number_just_past_the_parsers_limit_does_not_hide_the_chat_list() {
        let list = include_str!("../../../fixtures/core-7.1.6/get_chats_after.json");
        let long = format!("17976931348623158{}", "0".repeat(292));
        for number in ["1.7976931348623158e308", "-1.7976931348623158e308", &long, &format!("-{long}"), "1e309", "-"] {
            let at = list.find(r#""msgContent""#).unwrap();
            let start = at + list[at..].find('{').unwrap();
            let end = start + list[start..].find('}').unwrap() + 1;
            let json = format!(r#"{}{{"type":"zzz","text":"hi","x":{number}}}{}"#, &list[..start], &list[end..]);
            assert!(decode(&json).is_ok(), "{number:.30}");
        }
    }
}
