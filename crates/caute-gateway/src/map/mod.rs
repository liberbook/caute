//! Mapping between the core's JSON types and the domain.
//!
//! Everything here is a pure function: wire types in, domain types out. This
//! is the only place that knows both vocabularies, so a change in the core's
//! API stops here (anti-corruption layer).

pub mod chat;
pub mod event;
pub mod event_text;
pub mod file;
pub mod group;
pub mod message;
pub mod people;
pub mod profile;
pub mod text;
pub mod time;

#[cfg(test)]
pub(crate) mod fixtures {
    use caute_wire::responses::Response;
    use caute_wire::{decode, Reply};

    macro_rules! fixture {
        ($name:literal) => {
            include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures/core-7.1.6/", $name, ".json"))
        };
    }
    pub(crate) use fixture;

    /// The response in a recorded envelope.
    pub(crate) fn response(json: &str) -> Response {
        match decode(json) {
            Ok(Reply::Result { response, .. }) => *response,
            other => panic!("expected a result: {other:?}"),
        }
    }
}
