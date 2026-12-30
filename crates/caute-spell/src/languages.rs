//! The languages this session is set up for: the locale's, and those of the
//! keyboard layouts.

use caute_application::ports::SystemLanguages;
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{AtomEnum, ConnectionExt as _};

/// Keyboard layouts (XKB names) and the language typed with them. Layouts
/// that say nothing about the language are left out.
const LAYOUTS: &[(&str, &str)] = &[
    ("us", "en_US"), ("gb", "en_GB"), ("uk", "en_GB"), ("au", "en_AU"), ("nz", "en_NZ"), ("ru", "ru_RU"), ("ua", "uk_UA"),
    ("by", "be_BY"), ("bg", "bg_BG"), ("rs", "sr_RS"), ("mk", "mk_MK"), ("kz", "kk_KZ"), ("mn", "mn_MN"), ("it", "it_IT"),
    ("de", "de_DE"), ("at", "de_AT"), ("fr", "fr_FR"), ("es", "es_ES"), ("latam", "es_MX"), ("pt", "pt_PT"), ("br", "pt_BR"),
    ("nl", "nl_NL"), ("pl", "pl_PL"), ("cz", "cs_CZ"), ("sk", "sk_SK"), ("si", "sl_SI"), ("hr", "hr_HR"), ("ba", "bs_BA"),
    ("hu", "hu_HU"), ("ro", "ro_RO"), ("gr", "el_GR"), ("tr", "tr_TR"), ("dk", "da_DK"), ("se", "sv_SE"), ("no", "nb_NO"),
    ("fi", "fi_FI"), ("is", "is_IS"), ("ee", "et_EE"), ("lv", "lv_LV"), ("lt", "lt_LT"), ("al", "sq_AL"), ("il", "he_IL"),
    ("ara", "ar"), ("ir", "fa_IR"), ("am", "hy_AM"), ("ge", "ka_GE"), ("kr", "ko_KR"), ("vn", "vi_VN"), ("epo", "eo"),
];

/// Looks up an environment variable.
type Env = dyn Fn(&str) -> Option<String> + Send + Sync;

/// The languages of the locale and, on an X display, of the keyboard.
/// Wayland has no way to ask for the layouts without a window, so there the
/// locale alone decides.
pub struct SessionLanguages {
    env: Box<Env>,
}

impl std::fmt::Debug for SessionLanguages {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SessionLanguages").finish_non_exhaustive()
    }
}

impl SessionLanguages {
    /// Reads the environment through `env`, so tests need no real one.
    pub fn new(env: impl Fn(&str) -> Option<String> + Send + Sync + 'static) -> Self {
        Self { env: Box::new(env) }
    }

    fn set(&self, name: &str) -> Option<String> {
        (self.env)(name).filter(|value| !value.is_empty())
    }

    /// The language of messages, by the order the C library uses.
    fn locale(&self) -> Option<String> {
        let value = ["LC_ALL", "LC_MESSAGES", "LANG"].iter().find_map(|name| self.set(name))?;
        let tag = value.split(['.', '@']).next().unwrap_or_default().to_owned();
        (!matches!(tag.as_str(), "" | "C" | "POSIX")).then_some(tag)
    }
}

impl SystemLanguages for SessionLanguages {
    fn tags(&self) -> Vec<String> {
        let mut tags: Vec<String> = self.locale().into_iter().collect();
        if self.set("WAYLAND_DISPLAY").is_none() {
            let names = self.set("DISPLAY").and_then(|display| keyboard_rules(&display));
            for tag in names.iter().flat_map(|names| layout_languages(names)) {
                if !tags.iter().any(|known| known == tag) {
                    tags.push(tag.to_owned());
                }
            }
        }
        tags
    }
}

/// The property in which `setxkbmap` and the display server keep the names
/// of the keyboard's rules. One short question over a connection of its own.
fn keyboard_rules(display: &str) -> Option<Vec<u8>> {
    let (conn, screen) = x11rb::connect(Some(display)).ok()?;
    let root = conn.setup().roots.get(screen)?.root;
    let atom = conn.intern_atom(true, b"_XKB_RULES_NAMES").ok()?.reply().ok()?.atom;
    let property = conn.get_property(false, root, atom, AtomEnum::STRING, 0, 1024).ok()?.reply().ok()?;
    Some(property.value)
}

/// The languages in that property: five texts ending in a zero byte, the
/// rules, the model, the layouts (`us,ru`), their variants, the options.
fn layout_languages(names: &[u8]) -> Vec<&'static str> {
    let layouts = names.split(|byte| *byte == 0).nth(2).unwrap_or_default();
    let layouts = String::from_utf8_lossy(layouts);
    let language = |layout: &str| {
        let name = layout.split('(').next().unwrap_or_default().trim();
        LAYOUTS.iter().find(|(known, _)| *known == name).map(|(_, tag)| *tag)
    };
    layouts.split(',').filter_map(language).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tags(env: &'static [(&'static str, &'static str)]) -> Vec<String> {
        SessionLanguages::new(|name| env.iter().find(|(known, _)| *known == name).map(|(_, value)| (*value).to_owned())).tags()
    }

    #[test]
    fn the_locale_by_the_usual_order() {
        assert_eq!(tags(&[("LANG", "en_US.utf8")]), ["en_US"]);
        assert_eq!(tags(&[("LANG", "en_US.utf8"), ("LC_MESSAGES", "it_IT@euro")]), ["it_IT"]);
        assert_eq!(tags(&[("LANG", "en_US"), ("LC_ALL", "ru_RU.UTF-8"), ("LC_MESSAGES", "it_IT")]), ["ru_RU"]);
        assert_eq!(tags(&[("LANG", "en_US"), ("LC_ALL", "")]), ["en_US"], "an empty one counts as not set");
        assert!(tags(&[("LANG", "C.UTF-8")]).is_empty() && tags(&[]).is_empty());
    }

    #[test]
    fn the_keyboards_layouts() {
        assert_eq!(layout_languages(b"evdev\0pc105\0us,ru\0,\0grp:alt_shift_toggle\0"), ["en_US", "ru_RU"]);
        assert_eq!(layout_languages(b"evdev\0pc105\0it(nodeadkeys), xx\0\0\0"), ["it_IT"]);
        assert!(layout_languages(b"").is_empty() && layout_languages(b"evdev\0pc105").is_empty());
    }

    #[test]
    fn a_display_that_is_not_there_is_no_problem() {
        assert_eq!(tags(&[("LANG", "it_IT"), ("DISPLAY", ":4999")]), ["it_IT"]);
        assert_eq!(tags(&[("LANG", "it_IT"), ("DISPLAY", "nonsense")]), ["it_IT"]);
    }
}
