//! A passphrase or password held in memory: never printed, and overwritten
//! when dropped.

/// A secret text (a database passphrase, a profile password).
///
/// `Debug` shows no content and there is no `Display`. When dropped, the
/// bytes are overwritten with zeros before the memory is given back, so the
/// text does not linger in freed memory. Copies made with [`Secret::expose`]
/// (`to_owned`, `format!`) are not covered: keep them short-lived or wipe
/// them with [`wipe`].
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Secret(String);

impl Secret {
    pub fn new(text: impl Into<String>) -> Self {
        Self(text.into())
    }

    /// The text, for the one call that needs it.
    pub fn expose(&self) -> &str {
        &self.0
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl From<String> for Secret {
    fn from(text: String) -> Self {
        Self(text)
    }
}

impl From<&str> for Secret {
    fn from(text: &str) -> Self {
        Self(text.to_owned())
    }
}

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Secret(***)")
    }
}

impl Drop for Secret {
    fn drop(&mut self) {
        wipe(&mut self.0);
    }
}

/// Overwrites a string's bytes (its whole buffer) with zeros and empties it.
/// Done through safe code; `black_box` keeps the compiler from dropping the
/// writes as dead stores.
pub fn wipe(text: &mut String) {
    let mut bytes = std::mem::take(text).into_bytes();
    let capacity = bytes.capacity();
    bytes.clear();
    bytes.resize(capacity, 0);
    std::hint::black_box(&mut bytes);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_secret_is_never_shown() {
        let secret = Secret::from("correct horse");
        assert_eq!(format!("{secret:?}"), "Secret(***)");
        assert_eq!(format!("{:?}", Some(secret.clone())), "Some(Secret(***))");
        assert_eq!(secret.expose(), "correct horse");
    }

    #[test]
    fn wiping_empties_the_text() {
        let mut text = String::from("correct horse");
        wipe(&mut text);
        assert!(text.is_empty());
    }
}
