//! The user's own profiles.

use crate::ProfileId;

/// One of the user's profiles on this device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Profile {
    pub id: ProfileId,
    pub display_name: String,
    pub full_name: String,
    /// The profile whose chats are shown now.
    pub active: bool,
    /// Hidden profiles appear only after their password is entered.
    pub hidden: bool,
    /// A muted profile raises no notifications while it is not active.
    pub notifications: bool,
    /// The profile's picture, as a `data:image/...` URI.
    pub image: Option<String>,
}

impl Profile {
    /// The name to show: display name, with the full name when it adds something.
    pub fn title(&self) -> String {
        if self.full_name.is_empty() || self.full_name == self.display_name {
            self.display_name.clone()
        } else {
            format!("{} ({})", self.display_name, self.full_name)
        }
    }
}
