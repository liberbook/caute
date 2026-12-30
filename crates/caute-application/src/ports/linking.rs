//! Connecting in two steps: first see who a link leads to, then connect.

use caute_domain::{ChatRef, ProfileId};

use super::LinkPlan;

use crate::Result;

/// What a link says about its owner, read from the link itself before
/// anything is sent to them.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LinkPreview {
    pub name: String,
    pub full_name: String,
    /// The person's short description, or the group's.
    pub description: String,
    /// The picture, as a data URI.
    pub image: Option<String>,
    /// A message the owner set to greet people with.
    pub welcome: Option<String>,
    pub group: bool,
    pub business: bool,
    /// Members of the group, when the link says.
    pub members: Option<u32>,
}

/// A link looked at before use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedLink {
    pub plan: LinkPlan,
    /// Present when the link carries its owner's profile (short links of
    /// current versions). Such a link can be prepared.
    pub preview: Option<LinkPreview>,
}

/// The prepare / connect-prepared flow of current versions of the core: a
/// chat is made for a link whose [`super::Connections::plan`] has a preview,
/// and connected later. Links without a preview go through
/// [`super::Connections::connect`].
pub trait PreparedConnections: Send + Sync {
    /// Makes the chat for a link without contacting its owner. The chat
    /// appears in the list marked as prepared.
    fn prepare(&self, profile: ProfileId, link: &str) -> Result<ChatRef>;
    /// Connects a prepared chat, optionally with a first message.
    fn connect_prepared(&self, chat: ChatRef, incognito: bool, message: Option<&str>) -> Result<ChatRef>;
}
