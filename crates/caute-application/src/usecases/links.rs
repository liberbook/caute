//! Opening a link from a message: only what the domain rule allows reaches
//! the system's opener.

use caute_domain::{classify_link, link_text_differs, LinkKind};

use crate::ports::Opener;
use crate::{AppError, Result};

/// What became of a link the user chose.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkOutcome {
    /// Handed to the system's default program.
    Opened,
    /// A SimpleX link: the front end offers to connect with it in this program.
    ConnectInApp(String),
    /// The visible text names something else than the target: show the user
    /// both and call [`OpenLink::confirmed`] with `target` if they agree.
    ConfirmFirst { target: String, shown: String },
}

/// Opens a link from a message after checking it.
#[allow(missing_debug_implementations)]
#[derive(Clone, Copy)]
pub struct OpenLink<'a> {
    pub opener: &'a dyn Opener,
}

impl OpenLink<'_> {
    /// `shown` is the link's visible text when it has one (`[text](target)`).
    /// Refused targets are `Err(AppError::NotAllowed(..))` with a text for the user.
    pub fn execute(&self, target: &str, shown: Option<&str>) -> Result<LinkOutcome> {
        match check(target)? {
            LinkKind::Simplex => Ok(LinkOutcome::ConnectInApp(target.to_owned())),
            LinkKind::Web | LinkKind::Mail => match shown {
                Some(shown) if link_text_differs(target, shown) => {
                    Ok(LinkOutcome::ConfirmFirst { target: target.to_owned(), shown: shown.to_owned() })
                }
                _ => self.confirmed(target),
            },
        }
    }

    /// Opens a target the user confirmed; the domain rule still applies.
    pub fn confirmed(&self, target: &str) -> Result<LinkOutcome> {
        match check(target)? {
            LinkKind::Simplex => Ok(LinkOutcome::ConnectInApp(target.to_owned())),
            LinkKind::Web | LinkKind::Mail => {
                self.opener.open(target)?;
                Ok(LinkOutcome::Opened)
            }
        }
    }
}

fn check(target: &str) -> Result<LinkKind> {
    classify_link(target).map_err(|refusal| AppError::NotAllowed(refusal.0))
}
