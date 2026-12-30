//! Events the composition root may want from the adapters built here.

use std::sync::Arc;

/// A callback with nothing to say but that something happened. It runs on
/// an adapter's own thread: it should only post an event to the front end.
pub type Hook = Arc<dyn Fn() + Send + Sync>;

/// What the front end wants to hear about; all optional.
#[derive(Clone, Default)]
pub struct Hooks {
    /// The user clicked one of this program's notifications. With `None`
    /// (the terminal front end) notifications offer nothing to click.
    pub notification_clicked: Option<Hook>,
    /// The official SimpleX app was started on this data and asked the
    /// running copy (this program) to show its window.
    pub show_requested: Option<Hook>,
}

impl std::fmt::Debug for Hooks {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Hooks")
            .field("notification_clicked", &self.notification_clicked.is_some())
            .field("show_requested", &self.show_requested.is_some())
            .finish()
    }
}
