//! Where this program's settings come from at start, and where the ones the
//! user changes here are kept.
//!
//! The classic app keeps its network and privacy settings in its
//! `settings.properties`, which this program reads and never writes. What
//! the user changes in this program is saved in this program's own
//! preferences file, and at the next start the order is, key by key:
//!
//! 1. this program's saved value, when there is one;
//! 2. otherwise the classic app's value;
//! 3. otherwise the classic app's default.
//!
//! So a setting changed here does not change the classic app's behaviour,
//! and a setting changed in the classic app is followed here until the same
//! setting is changed here.

use std::sync::Arc;

use sx_application::ports::{settings_keys, NetworkControl, NetworkSettings, NetworkStatistics, Preferences};
use sx_application::Result;
use sx_domain::ProfileId;
use sx_gateway::{network_keys, CoreGateway, NetworkConfig};

/// Looks a classic key up in the own preferences first, then in the classic settings.
pub(crate) fn layered<'a>(
    own: &'a dyn Preferences,
    prefix: &'a str,
    classic: &'a dyn Fn(&str) -> Option<String>,
) -> impl Fn(&str) -> Option<String> + 'a {
    move |key| own.get(&format!("{prefix}{key}")).or_else(|| classic(key))
}

/// The network configuration to start with.
pub(crate) fn network_at_start(own: &dyn Preferences, classic: &dyn Fn(&str) -> Option<String>) -> NetworkConfig {
    let lookup = layered(own, settings_keys::NETWORK_PREFIX, classic);
    // The classic app always sends its network settings, and its defaults
    // (private message routing on) differ from the bare core's. Without
    // saved settings the same defaults are used, so nobody loses protection
    // by switching clients.
    NetworkConfig::from_settings(&lookup).unwrap_or_else(NetworkConfig::classic_defaults)
}

/// A switch the classic app keeps as `true`/`false`, with the same order of precedence.
pub(crate) fn flag_at_start(own: &dyn Preferences, own_key: &str, classic: Option<String>, default: bool) -> bool {
    own.get(own_key).or(classic).map_or(default, |value| value.trim().eq_ignore_ascii_case("true"))
}

/// The classic app's key of its notification preview (`NotificationPreviewMode`).
pub(crate) const CLASSIC_NOTIFICATION_PREVIEW: &str = "NotificationPreviewMode";

/// This program's preferences, with the classic app's values under the
/// listed keys when nothing is saved here (the same order as at start, for
/// settings the application reads while it runs). Writes go here only.
pub(crate) struct LayeredPreferences {
    own: Arc<dyn Preferences>,
    classic: Vec<(&'static str, Option<String>)>,
}

impl LayeredPreferences {
    pub(crate) fn new(own: Arc<dyn Preferences>, classic: Vec<(&'static str, Option<String>)>) -> Self {
        Self { own, classic }
    }
}

impl Preferences for LayeredPreferences {
    fn get(&self, key: &str) -> Option<String> {
        self.own.get(key).or_else(|| self.classic.iter().find(|(name, _)| *name == key).and_then(|(_, value)| value.clone()))
    }

    fn set(&self, key: &str, value: &str) -> Result<()> {
        self.own.set(key, value)
    }
}

/// Saves the settings that are different in `applied`. The others are left
/// out: a saved value wins over the classic app's, so saving "no proxy" with
/// every change would switch off a proxy turned on there later.
fn save_network(own: &dyn Preferences, before: &NetworkConfig, applied: &NetworkConfig) -> Result<()> {
    use network_keys as keys;
    // One setting here, several keys there. The timeouts go with the proxy
    // because their defaults depend on it.
    const PROXY: [&str; 7] = [
        keys::USE_SOCKS_PROXY,
        keys::PROXY,
        keys::TCP_CONNECT_TIMEOUT_BACKGROUND,
        keys::TCP_CONNECT_TIMEOUT_INTERACTIVE,
        keys::TCP_TIMEOUT_BACKGROUND,
        keys::TCP_TIMEOUT_INTERACTIVE,
        keys::TCP_TIMEOUT_PER_KB,
    ];
    const KEEP_ALIVE: [&str; 4] = [keys::ENABLE_KEEP_ALIVE, keys::TCP_KEEP_IDLE, keys::TCP_KEEP_INTVL, keys::TCP_KEEP_CNT];

    let (old, new) = (before.to_settings(), applied.to_settings());
    // Keys without a value now (no proxy address, no keep-alive times)
    // must not keep an old one: an empty value reads as "not set".
    fn value<'a>(settings: &'a [(&'static str, String)], key: &str) -> &'a str {
        settings.iter().find(|(name, _)| *name == key).map_or("", |(_, value)| value.as_str())
    }
    let changed = |key: &str| value(&old, key) != value(&new, key);
    let proxy = PROXY[..2].iter().any(|key| changed(key));
    let keep_alive = KEEP_ALIVE.iter().any(|key| changed(key));
    for key in keys::ALL {
        if changed(key) || (proxy && PROXY.contains(&key)) || (keep_alive && KEEP_ALIVE.contains(&key)) {
            own.set(&format!("{}{key}", settings_keys::NETWORK_PREFIX), value(&new, key))?;
        }
    }
    Ok(())
}

/// The gateway's network control, with every applied change written to this
/// program's preferences (under the classic app's key names, prefixed).
pub(crate) struct SavedNetwork {
    pub(crate) gateway: Arc<CoreGateway>,
    pub(crate) preferences: Arc<dyn Preferences>,
}

impl NetworkControl for SavedNetwork {
    fn settings(&self) -> Result<NetworkSettings> {
        NetworkControl::settings(&*self.gateway)
    }

    fn apply(&self, settings: &NetworkSettings) -> Result<()> {
        let before = self.gateway.network_config().unwrap_or_else(NetworkConfig::classic_defaults);
        NetworkControl::apply(&*self.gateway, settings)?;
        match self.gateway.network_config() {
            Some(applied) => save_network(&*self.preferences, &before, &applied),
            None => Ok(()),
        }
    }

    fn reconnect(&self) -> Result<()> {
        self.gateway.reconnect()
    }

    fn statistics(&self, profile: ProfileId) -> Result<NetworkStatistics> {
        self.gateway.statistics(profile)
    }

    fn reset_statistics(&self) -> Result<()> {
        self.gateway.reset_statistics()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::sync::Mutex;

    #[derive(Default)]
    struct Own(Mutex<HashMap<String, String>>);

    impl Preferences for Own {
        fn get(&self, key: &str) -> Option<String> {
            self.0.lock().unwrap().get(key).cloned()
        }

        fn set(&self, key: &str, value: &str) -> Result<()> {
            self.0.lock().unwrap().insert(key.to_owned(), value.to_owned());
            Ok(())
        }
    }

    fn classic(pairs: &'static [(&'static str, &'static str)]) -> impl Fn(&str) -> Option<String> {
        move |key| pairs.iter().find(|(name, _)| *name == key).map(|(_, value)| (*value).to_owned())
    }

    #[test]
    fn without_any_saved_setting_the_classic_defaults_apply() {
        let config = network_at_start(&Own::default(), &classic(&[]));
        assert_eq!(config, NetworkConfig::classic_defaults());
        assert_eq!(config.smp_proxy_mode, "always");
    }

    #[test]
    fn the_classic_apps_settings_are_followed_until_changed_here() {
        let saved_by_classic = classic(&[
            (network_keys::USE_SOCKS_PROXY, "true"),
            (network_keys::PROXY, "127.0.0.1:9050"),
            (network_keys::SMP_PROXY_MODE, "Unprotected"),
        ]);
        let own = Own::default();
        let config = network_at_start(&own, &saved_by_classic);
        // As the classic app writes it for the core: the default port is left out.
        assert_eq!(config.socks_proxy.as_deref(), Some("127.0.0.1"));
        assert_eq!(config.smp_proxy_mode, "unprotected");

        // The user turns private routing off here: this one key is taken
        // from here from now on, the proxy still from the classic app.
        own.set(&format!("{}{}", settings_keys::NETWORK_PREFIX, network_keys::SMP_PROXY_MODE), "Never").unwrap();
        let config = network_at_start(&own, &saved_by_classic);
        assert_eq!(config.smp_proxy_mode, "never");
        assert_eq!(config.socks_proxy.as_deref(), Some("127.0.0.1"));

        // And turns the proxy off here, whatever the classic app has.
        own.set(&format!("{}{}", settings_keys::NETWORK_PREFIX, network_keys::USE_SOCKS_PROXY), "false").unwrap();
        assert_eq!(network_at_start(&own, &saved_by_classic).socks_proxy, None);
    }

    #[test]
    fn what_is_saved_here_reads_back_as_it_was_applied() {
        let own = Own::default();
        let applied = NetworkConfig {
            socks_proxy: Some("user:secret@tor.example:1080".into()),
            host_mode: "onion".into(),
            tcp_keep_alive: None,
            ..NetworkConfig::classic_defaults()
        };
        save_network(&own, &NetworkConfig::classic_defaults(), &applied).unwrap();
        // The classic app says something else about everything.
        let other = classic(&[(network_keys::USE_SOCKS_PROXY, "false"), (network_keys::HOST_MODE, "Public"), (network_keys::ENABLE_KEEP_ALIVE, "true")]);
        assert_eq!(network_at_start(&own, &other), applied);
    }

    // review F4
    #[test]
    fn a_change_here_leaves_the_other_settings_to_the_classic_app() {
        let own = Own::default();
        let before = network_at_start(&own, &classic(&[]));
        let applied = NetworkConfig { smp_proxy_mode: "never".into(), ..before.clone() };
        save_network(&own, &before, &applied).unwrap();

        // Later a proxy is turned on in the classic app.
        let proxied = classic(&[(network_keys::USE_SOCKS_PROXY, "true"), (network_keys::PROXY, "127.0.0.1:9150")]);
        let config = network_at_start(&own, &proxied);
        assert_eq!(config.socks_proxy.as_deref(), Some("127.0.0.1:9150"));
        assert_eq!(config.smp_proxy_mode, "never", "what was changed here stays");

        // A proxy is its switch and its address: changing the address here
        // keeps the proxy on, whatever the classic app does with its own.
        let moved = NetworkConfig { socks_proxy: Some("10.0.0.1:1080".into()), ..config.clone() };
        save_network(&own, &config, &moved).unwrap();
        assert_eq!(network_at_start(&own, &classic(&[])).socks_proxy.as_deref(), Some("10.0.0.1:1080"));
        // And one turned off here stays off.
        save_network(&own, &moved, &NetworkConfig { socks_proxy: None, ..moved.clone() }).unwrap();
        assert_eq!(network_at_start(&own, &proxied).socks_proxy, None);
    }

    #[test]
    fn the_notification_preview_follows_the_same_order() {
        use sx_application::notifications::NotificationPreview;
        let own: Arc<dyn Preferences> = Arc::new(Own::default());
        let read = |classic: Option<&str>| {
            let layered = LayeredPreferences::new(Arc::clone(&own), vec![(settings_keys::NOTIFICATION_PREVIEW, classic.map(str::to_owned))]);
            layered.get(settings_keys::NOTIFICATION_PREVIEW).and_then(|value| NotificationPreview::from_key(&value))
        };
        assert_eq!(read(None), None, "nothing anywhere: the application's default");
        assert_eq!(read(Some("CONTACT")), Some(NotificationPreview::Contact));
        LayeredPreferences::new(Arc::clone(&own), Vec::new()).set(settings_keys::NOTIFICATION_PREVIEW, "MESSAGE").unwrap();
        assert_eq!(read(Some("CONTACT")), Some(NotificationPreview::Message));
    }

    #[test]
    fn switches_follow_the_same_order() {
        let own = Own::default();
        assert!(flag_at_start(&own, settings_keys::ENCRYPT_LOCAL_FILES, None, true));
        assert!(!flag_at_start(&own, settings_keys::ENCRYPT_LOCAL_FILES, Some("false".into()), true));
        own.set(settings_keys::ENCRYPT_LOCAL_FILES, "true").unwrap();
        assert!(flag_at_start(&own, settings_keys::ENCRYPT_LOCAL_FILES, Some("false".into()), true));
        assert!(!flag_at_start(&own, settings_keys::RECORD_CONSOLE, None, false));
    }
}
