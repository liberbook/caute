//! Which link targets from a message may be handed to the system.
//!
//! A link in a received message is chosen by its sender. Only web pages and
//! mail addresses go to the system's default program; SimpleX links are
//! connected to in this program; everything else (`file:`, `smb:`,
//! `javascript:`, custom URL handlers, bare words) is refused, because the
//! system would hand it to whatever program claims it.

use std::fmt;

/// What a link target is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkKind {
    /// An `http://` or `https://` address with a host.
    Web,
    /// A `mailto:` address.
    Mail,
    /// A SimpleX contact, invitation or group link: connected to in this program.
    Simplex,
}

/// Why a link target is not opened; the text is meant for the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkRefusal(pub String);

impl fmt::Display for LinkRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Path segments of SimpleX links: full links (`contact`, `invitation`) and
/// short links (`a` contact, `i` invitation, `g` group, `c` channel, `r` relay).
const SIMPLEX_PATHS: [&str; 7] = ["contact", "invitation", "a", "i", "g", "c", "r"];
const SHORT_PATHS: [&str; 5] = ["a", "i", "g", "c", "r"];

/// Classifies a link target, or says why it must not be opened.
pub fn classify_link(target: &str) -> Result<LinkKind, LinkRefusal> {
    let shown = shorten(target);
    if target.is_empty() {
        return Err(LinkRefusal("There is no link to open.".to_owned()));
    }
    if target.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(LinkRefusal(format!("The link \"{shown}\" contains spaces or control characters.")));
    }
    let Some((scheme, rest)) = target.split_once(':') else {
        return Err(LinkRefusal(format!("\"{shown}\" is not a web link.")));
    };
    match scheme.to_ascii_lowercase().as_str() {
        "simplex" if rest.starts_with('/') => Ok(LinkKind::Simplex),
        "mailto" if rest.contains('@') && !rest.starts_with('-') => Ok(LinkKind::Mail),
        "http" | "https" => web(rest, &shown),
        _ => Err(LinkRefusal(format!(
            "Links like \"{shown}\" are not opened: only web (http, https) and mail links are."
        ))),
    }
}

fn web(rest: &str, shown: &str) -> Result<LinkKind, LinkRefusal> {
    let no_host = || LinkRefusal(format!("The web link \"{shown}\" has no host."));
    let rest = rest.strip_prefix("//").ok_or_else(no_host)?;
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, path) = rest.split_at(end);
    let host_port = authority.rsplit_once('@').map_or(authority, |(_, host)| host);
    let host = if host_port.starts_with('[') {
        host_port.split_once(']').map_or("", |(host, _)| host).trim_start_matches('[')
    } else {
        host_port.split_once(':').map_or(host_port, |(host, _)| host)
    };
    if host.is_empty() || !host.chars().all(|c| c.is_alphanumeric() || matches!(c, '.' | '-' | '_' | ':')) {
        return Err(no_host());
    }
    let host = host.to_lowercase();
    let segment = path.trim_start_matches('/').split(['/', '?', '#']).next().unwrap_or("");
    let short_host = host
        .strip_prefix("smp")
        .and_then(|tail| tail.strip_suffix(".simplex.im"))
        .is_some_and(|digits| digits.chars().all(|c| c.is_ascii_digit()));
    let simplex = (host == "simplex.chat" && SIMPLEX_PATHS.contains(&segment))
        || (short_host && SHORT_PATHS.contains(&segment));
    Ok(if simplex { LinkKind::Simplex } else { LinkKind::Web })
}

/// Whether the visible text of a link names something else than its target,
/// so the user should see the real target before it is opened.
///
/// The rule of the chat core's markdown (`[text](target)`): the text may
/// differ from the target only by a leading `https://`.
pub fn link_text_differs(target: &str, shown: &str) -> bool {
    let shown = shown.trim();
    !(shown.is_empty() || shown == target || format!("https://{shown}") == target)
}

fn shorten(text: &str) -> String {
    let clean: String = text.chars().map(|c| if c.is_control() { '?' } else { c }).collect();
    if clean.chars().count() > 80 {
        clean.chars().take(79).chain(['…']).collect()
    } else {
        clean
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn web_and_mail_links_are_opened() {
        for target in ["https://example.com", "HTTP://Example.com:8080/a?b#c", "https://[::1]/x", "mailto:bob@example.com"] {
            assert!(matches!(classify_link(target), Ok(LinkKind::Web | LinkKind::Mail)), "{target}");
        }
    }

    #[test]
    fn simplex_links_are_connected_in_the_app() {
        for target in [
            "simplex:/contact#/?v=1",
            "https://simplex.chat/contact#/?v=1&smp=x",
            "https://SimpleX.chat/invitation#/?v=2",
            "https://smp6.simplex.im/a#abc",
            "https://smp12.simplex.im/g#abc",
        ] {
            assert_eq!(classify_link(target), Ok(LinkKind::Simplex), "{target}");
        }
        assert_eq!(classify_link("https://simplex.chat/blog"), Ok(LinkKind::Web));
        assert_eq!(classify_link("https://evil.simplex.im/a#x"), Ok(LinkKind::Web));
    }

    #[test]
    fn everything_else_is_refused() {
        for target in [
            "file:///etc/passwd",
            "smb://host/share",
            "javascript:alert(1)",
            "steam://run/1",
            "example.com",
            "/home/me/file",
            "https://",
            "https:///path",
            "http:example.com",
            "https://exa mple.com",
            "https://example.com/\nx",
            "mailto:",
            "mailto:-x@y",
            "",
        ] {
            assert!(classify_link(target).is_err(), "{target:?}");
        }
        assert!(classify_link("file:///x").unwrap_err().to_string().contains("only web"));
    }

    #[test]
    fn shown_text_must_name_the_target() {
        assert!(!link_text_differs("https://example.com", "https://example.com"));
        assert!(!link_text_differs("https://example.com", "example.com"));
        assert!(!link_text_differs("https://example.com", ""));
        assert!(link_text_differs("https://evil.com", "https://bank.com"));
        assert!(link_text_differs("https://evil.com", "click here"));
    }
}
