//! The network settings the classic app keeps in `settings.properties` and
//! pushes to the core at every start (`getNetCfg()` in its `SimpleXAPI.kt`).
//!
//! The core does not remember them: a client that does not send them runs
//! with the core's defaults, which means without the user's SOCKS proxy.

use serde_json::{json, Value};

/// Timeouts in microseconds, for background and for user-started operations.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Timeout {
    pub background: i64,
    pub interactive: i64,
}

/// TCP keep-alive, in seconds and probes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeepAlive {
    pub idle: i64,
    pub interval: i64,
    pub count: i64,
}

/// The `NetCfg` of the official app.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetworkConfig {
    /// `[user:password@][host]:port` of the SOCKS proxy; `None` connects directly.
    pub socks_proxy: Option<String>,
    /// `always` or `onion`.
    pub socks_mode: String,
    /// `onionViaSocks`, `onion` or `public`.
    pub host_mode: String,
    pub required_host_mode: bool,
    /// `user`, `session`, `server` or `entity`.
    pub session_mode: String,
    /// Private message routing: `always`, `unknown`, `unprotected` or `never`.
    pub smp_proxy_mode: String,
    /// `allow`, `allowProtected` or `prohibit`.
    pub smp_proxy_fallback: String,
    /// `all`, `preset` or `off`.
    pub smp_web_port_servers: String,
    pub tcp_connect_timeout: Timeout,
    pub tcp_timeout: Timeout,
    pub tcp_timeout_per_kb: i64,
    pub rcv_concurrency: i64,
    pub tcp_keep_alive: Option<KeepAlive>,
    pub smp_ping_interval: i64,
    pub smp_ping_count: i64,
}

/// Keys of the classic app's `settings.properties` that hold network settings
/// (`SHARED_PREFS_NETWORK_*` in its `AppPreferences`).
pub mod keys {
    pub const USE_SOCKS_PROXY: &str = "NetworkUseSocksProxy";
    pub const PROXY: &str = "NetworkProxyHostPort";
    pub const SESSION_MODE: &str = "NetworkSessionMode";
    pub const SMP_PROXY_MODE: &str = "NetworkSMPProxyMode";
    pub const SMP_PROXY_FALLBACK: &str = "NetworkSMPProxyFallback";
    pub const HOST_MODE: &str = "NetworkHostMode";
    pub const REQUIRED_HOST_MODE: &str = "NetworkRequiredHostMode";
    pub const SMP_WEB_PORT_SERVERS: &str = "NetworkSMPWebPortServers";
    pub const TCP_CONNECT_TIMEOUT_BACKGROUND: &str = "NetworkTCPConnectTimeoutBackground";
    pub const TCP_CONNECT_TIMEOUT_INTERACTIVE: &str = "NetworkTCPConnectTimeoutInteractive";
    pub const TCP_TIMEOUT_BACKGROUND: &str = "NetworkTCPTimeoutBackground";
    pub const TCP_TIMEOUT_INTERACTIVE: &str = "NetworkTCPTimeoutInteractive";
    pub const TCP_TIMEOUT_PER_KB: &str = "networkTCPTimeoutPerKb";
    pub const RCV_CONCURRENCY: &str = "networkRcvConcurrency";
    pub const SMP_PING_INTERVAL: &str = "NetworkSMPPingInterval";
    pub const SMP_PING_COUNT: &str = "NetworkSMPPingCount";
    pub const ENABLE_KEEP_ALIVE: &str = "NetworkEnableKeepAlive";
    pub const TCP_KEEP_IDLE: &str = "NetworkTCPKeepIdle";
    pub const TCP_KEEP_INTVL: &str = "NetworkTCPKeepIntvl";
    pub const TCP_KEEP_CNT: &str = "NetworkTCPKeepCnt";

    /// Every key that makes up the network configuration.
    pub const ALL: [&str; 20] = [
        USE_SOCKS_PROXY,
        PROXY,
        SESSION_MODE,
        SMP_PROXY_MODE,
        SMP_PROXY_FALLBACK,
        HOST_MODE,
        REQUIRED_HOST_MODE,
        SMP_WEB_PORT_SERVERS,
        TCP_CONNECT_TIMEOUT_BACKGROUND,
        TCP_CONNECT_TIMEOUT_INTERACTIVE,
        TCP_TIMEOUT_BACKGROUND,
        TCP_TIMEOUT_INTERACTIVE,
        TCP_TIMEOUT_PER_KB,
        RCV_CONCURRENCY,
        SMP_PING_INTERVAL,
        SMP_PING_COUNT,
        ENABLE_KEEP_ALIVE,
        TCP_KEEP_IDLE,
        TCP_KEEP_INTVL,
        TCP_KEEP_CNT,
    ];
}

impl NetworkConfig {
    /// What the classic app sends when the user never changed a network
    /// setting (`NetCfg.defaults` and the defaults of its preferences).
    ///
    /// Note that this is not what the core does when nothing is sent: the
    /// classic app turns private message routing on (`always`), the bare core
    /// leaves it off.
    pub fn classic_defaults() -> Self {
        Self {
            socks_proxy: None,
            socks_mode: "always".to_owned(),
            host_mode: "onionViaSocks".to_owned(),
            required_host_mode: false,
            session_mode: "session".to_owned(),
            smp_proxy_mode: "always".to_owned(),
            smp_proxy_fallback: "allowProtected".to_owned(),
            smp_web_port_servers: "preset".to_owned(),
            tcp_connect_timeout: Timeout { background: 45_000_000, interactive: 15_000_000 },
            tcp_timeout: Timeout { background: 30_000_000, interactive: 10_000_000 },
            tcp_timeout_per_kb: 10_000,
            rcv_concurrency: 12,
            tcp_keep_alive: Some(KeepAlive { idle: 30, interval: 15, count: 4 }),
            smp_ping_interval: 1_200_000_000,
            smp_ping_count: 3,
        }
    }

    /// The classic app's defaults for a connection through a SOCKS proxy
    /// (`NetCfg.proxyDefaults`): the same, with longer timeouts.
    fn classic_proxy_defaults() -> Self {
        Self {
            tcp_connect_timeout: Timeout { background: 60_000_000, interactive: 30_000_000 },
            tcp_timeout: Timeout { background: 40_000_000, interactive: 20_000_000 },
            tcp_timeout_per_kb: 15_000,
            ..Self::classic_defaults()
        }
    }

    /// Builds the configuration the classic app would send, from its saved
    /// settings. `lookup` returns the value of one key of `settings.properties`.
    ///
    /// Returns `None` when no network key is set at all, which leaves the
    /// core's defaults in place. As soon as one is set, every other value is
    /// the classic app's default, exactly as in `getNetCfg()`.
    pub fn from_settings(lookup: &dyn Fn(&str) -> Option<String>) -> Option<Self> {
        if keys::ALL.iter().all(|key| lookup(key).is_none()) {
            return None;
        }
        let flag = |key: &str, default: bool| lookup(key).map_or(default, |value| value.trim() == "true");
        let number = |key: &str, default: i64| lookup(key).and_then(|value| value.trim().parse().ok()).unwrap_or(default);
        let choice = |key: &str, known: &[(&str, &str)], default: &str| {
            let saved = lookup(key).unwrap_or_default();
            // The classic app saves the name of the Kotlin enum constant.
            known.iter().find(|(name, _)| *name == saved.trim()).map_or(default, |(_, wire)| wire).to_owned()
        };

        let use_proxy = flag(keys::USE_SOCKS_PROXY, false);
        // Timeouts that were never saved depend on whether a proxy is used.
        let base = if use_proxy { Self::classic_proxy_defaults() } else { Self::classic_defaults() };
        let socks_proxy = use_proxy.then(|| proxy_address(lookup(keys::PROXY).as_deref()));
        let tcp_keep_alive = flag(keys::ENABLE_KEEP_ALIVE, true).then(|| KeepAlive {
            idle: number(keys::TCP_KEEP_IDLE, 30),
            interval: number(keys::TCP_KEEP_INTVL, 15),
            count: number(keys::TCP_KEEP_CNT, 4),
        });
        Some(Self {
            socks_proxy,
            socks_mode: base.socks_mode,
            host_mode: choice(
                keys::HOST_MODE,
                &[("OnionViaSocks", "onionViaSocks"), ("Onion", "onion"), ("Public", "public")],
                &base.host_mode,
            ),
            required_host_mode: flag(keys::REQUIRED_HOST_MODE, false),
            session_mode: choice(
                keys::SESSION_MODE,
                &[("User", "user"), ("Session", "session"), ("Server", "server"), ("Entity", "entity")],
                &base.session_mode,
            ),
            smp_proxy_mode: choice(
                keys::SMP_PROXY_MODE,
                &[("Always", "always"), ("Unknown", "unknown"), ("Unprotected", "unprotected"), ("Never", "never")],
                &base.smp_proxy_mode,
            ),
            smp_proxy_fallback: choice(
                keys::SMP_PROXY_FALLBACK,
                &[("Allow", "allow"), ("AllowProtected", "allowProtected"), ("Prohibit", "prohibit")],
                &base.smp_proxy_fallback,
            ),
            smp_web_port_servers: choice(
                keys::SMP_WEB_PORT_SERVERS,
                &[("All", "all"), ("Preset", "preset"), ("Off", "off")],
                &base.smp_web_port_servers,
            ),
            tcp_connect_timeout: Timeout {
                background: number(keys::TCP_CONNECT_TIMEOUT_BACKGROUND, base.tcp_connect_timeout.background),
                interactive: number(keys::TCP_CONNECT_TIMEOUT_INTERACTIVE, base.tcp_connect_timeout.interactive),
            },
            tcp_timeout: Timeout {
                background: number(keys::TCP_TIMEOUT_BACKGROUND, base.tcp_timeout.background),
                interactive: number(keys::TCP_TIMEOUT_INTERACTIVE, base.tcp_timeout.interactive),
            },
            tcp_timeout_per_kb: number(keys::TCP_TIMEOUT_PER_KB, base.tcp_timeout_per_kb),
            rcv_concurrency: number(keys::RCV_CONCURRENCY, base.rcv_concurrency),
            tcp_keep_alive,
            smp_ping_interval: number(keys::SMP_PING_INTERVAL, base.smp_ping_interval),
            smp_ping_count: number(keys::SMP_PING_COUNT, base.smp_ping_count),
        })
    }

    /// The JSON argument of `/_network`.
    pub fn to_json(&self) -> Value {
        let mut config = json!({
            "socksMode": self.socks_mode,
            "hostMode": self.host_mode,
            "requiredHostMode": self.required_host_mode,
            "sessionMode": self.session_mode,
            "smpProxyMode": self.smp_proxy_mode,
            "smpProxyFallback": self.smp_proxy_fallback,
            "smpWebPortServers": self.smp_web_port_servers,
            "tcpConnectTimeout": timeout_json(self.tcp_connect_timeout),
            "tcpTimeout": timeout_json(self.tcp_timeout),
            "tcpTimeoutPerKb": self.tcp_timeout_per_kb,
            "rcvConcurrency": self.rcv_concurrency,
            "smpPingInterval": self.smp_ping_interval,
            "smpPingCount": self.smp_ping_count,
            "logTLSErrors": false,
        });
        // Absent values are left out, as the official app does.
        if let Some(proxy) = &self.socks_proxy {
            config["socksProxy"] = Value::from(proxy.as_str());
        }
        if let Some(keep) = self.tcp_keep_alive {
            config["tcpKeepAlive"] = json!({"keepIdle": keep.idle, "keepIntvl": keep.interval, "keepCnt": keep.count});
        }
        config
    }
}

fn timeout_json(timeout: Timeout) -> Value {
    json!({"backgroundTimeout": timeout.background, "interactiveTimeout": timeout.interactive})
}

/// The proxy as the core wants it, from the saved setting: either the JSON of
/// the app's `NetworkProxy` or, from older versions, plain `host:port`.
/// Mirrors `NetworkProxy.toProxyString()`.
fn proxy_address(saved: Option<&str>) -> String {
    let (mut username, mut password, mut by_username) = (String::new(), String::new(), false);
    let (mut host, mut port) = ("localhost".to_owned(), 9050_i64);
    match saved.map(str::trim) {
        Some(text) if text.starts_with('{') => {
            if let Ok(proxy) = serde_json::from_str::<Value>(text) {
                let field = |name: &str| proxy.get(name).and_then(Value::as_str).map(str::to_owned);
                username = field("username").unwrap_or_default();
                password = field("password").unwrap_or_default();
                by_username = field("auth").as_deref() == Some("username");
                host = field("host").unwrap_or(host);
                port = proxy.get("port").and_then(Value::as_i64).unwrap_or(port);
            }
        }
        Some(text) if !text.is_empty() => {
            let (saved_host, saved_port) = text.split_once(':').unwrap_or((text, ""));
            if !saved_host.trim().is_empty() {
                host = saved_host.trim().to_owned();
            }
            port = saved_port.trim().parse().unwrap_or(port);
        }
        _ => {}
    }
    let mut address = String::new();
    if by_username && (!username.trim().is_empty() || !password.trim().is_empty()) {
        address = format!("{}:{}@", username.trim(), password.trim());
    } else if by_username {
        address.push('@');
    }
    if host != "localhost" {
        if host.contains(':') {
            address.push_str(&format!("[{}]", host.trim_matches([' ', '[', ']'])));
        } else {
            address.push_str(host.trim());
        }
    }
    if port != 9050 || address.is_empty() {
        address.push_str(&format!(":{port}"));
    }
    address
}

impl NetworkConfig {
    /// The configuration as the classic app would save it: its key names and
    /// its spelling of the values, so that [`NetworkConfig::from_settings`]
    /// reads it back. This program saves them in its own preferences.
    pub fn to_settings(&self) -> Vec<(&'static str, String)> {
        let enum_name = |wire: &str, known: &[(&str, &str)]| {
            known.iter().find(|(_, name)| *name == wire).map_or_else(|| wire.to_owned(), |(saved, _)| (*saved).to_owned())
        };
        let mut saved = vec![
            (keys::USE_SOCKS_PROXY, self.socks_proxy.is_some().to_string()),
            (keys::HOST_MODE, enum_name(&self.host_mode, &[("OnionViaSocks", "onionViaSocks"), ("Onion", "onion"), ("Public", "public")])),
            (keys::REQUIRED_HOST_MODE, self.required_host_mode.to_string()),
            (keys::SESSION_MODE, enum_name(&self.session_mode, &[("User", "user"), ("Session", "session"), ("Server", "server"), ("Entity", "entity")])),
            (
                keys::SMP_PROXY_MODE,
                enum_name(&self.smp_proxy_mode, &[("Always", "always"), ("Unknown", "unknown"), ("Unprotected", "unprotected"), ("Never", "never")]),
            ),
            (
                keys::SMP_PROXY_FALLBACK,
                enum_name(&self.smp_proxy_fallback, &[("Allow", "allow"), ("AllowProtected", "allowProtected"), ("Prohibit", "prohibit")]),
            ),
            (keys::SMP_WEB_PORT_SERVERS, enum_name(&self.smp_web_port_servers, &[("All", "all"), ("Preset", "preset"), ("Off", "off")])),
            (keys::TCP_CONNECT_TIMEOUT_BACKGROUND, self.tcp_connect_timeout.background.to_string()),
            (keys::TCP_CONNECT_TIMEOUT_INTERACTIVE, self.tcp_connect_timeout.interactive.to_string()),
            (keys::TCP_TIMEOUT_BACKGROUND, self.tcp_timeout.background.to_string()),
            (keys::TCP_TIMEOUT_INTERACTIVE, self.tcp_timeout.interactive.to_string()),
            (keys::TCP_TIMEOUT_PER_KB, self.tcp_timeout_per_kb.to_string()),
            (keys::RCV_CONCURRENCY, self.rcv_concurrency.to_string()),
            (keys::SMP_PING_INTERVAL, self.smp_ping_interval.to_string()),
            (keys::SMP_PING_COUNT, self.smp_ping_count.to_string()),
            (keys::ENABLE_KEEP_ALIVE, self.tcp_keep_alive.is_some().to_string()),
        ];
        if let Some(proxy) = &self.socks_proxy {
            saved.push((keys::PROXY, saved_proxy(proxy)));
        }
        if let Some(keep) = self.tcp_keep_alive {
            saved.push((keys::TCP_KEEP_IDLE, keep.idle.to_string()));
            saved.push((keys::TCP_KEEP_INTVL, keep.interval.to_string()));
            saved.push((keys::TCP_KEEP_CNT, keep.count.to_string()));
        }
        saved
    }

    /// The configuration the core reports (`/network`). What the report
    /// leaves out is taken from `base`.
    pub fn from_json(config: &Value, base: &Self) -> Self {
        let text = |name: &str, default: &str| config.get(name).and_then(Value::as_str).unwrap_or(default).to_owned();
        let number = |name: &str, default: i64| config.get(name).and_then(Value::as_i64).unwrap_or(default);
        let timeout = |name: &str, default: Timeout| Timeout {
            background: config.get(name).and_then(|t| t.get("backgroundTimeout")).and_then(Value::as_i64).unwrap_or(default.background),
            interactive: config.get(name).and_then(|t| t.get("interactiveTimeout")).and_then(Value::as_i64).unwrap_or(default.interactive),
        };
        let keep = config.get("tcpKeepAlive").filter(|keep| keep.is_object());
        Self {
            socks_proxy: config.get("socksProxy").and_then(Value::as_str).map(str::to_owned),
            socks_mode: text("socksMode", &base.socks_mode),
            host_mode: text("hostMode", &base.host_mode),
            required_host_mode: config.get("requiredHostMode").and_then(Value::as_bool).unwrap_or(base.required_host_mode),
            session_mode: text("sessionMode", &base.session_mode),
            smp_proxy_mode: text("smpProxyMode", &base.smp_proxy_mode),
            smp_proxy_fallback: text("smpProxyFallback", &base.smp_proxy_fallback),
            smp_web_port_servers: text("smpWebPortServers", &base.smp_web_port_servers),
            tcp_connect_timeout: timeout("tcpConnectTimeout", base.tcp_connect_timeout),
            tcp_timeout: timeout("tcpTimeout", base.tcp_timeout),
            tcp_timeout_per_kb: number("tcpTimeoutPerKb", base.tcp_timeout_per_kb),
            rcv_concurrency: number("rcvConcurrency", base.rcv_concurrency),
            tcp_keep_alive: keep.map(|keep| {
                let part = |name: &str, default: i64| keep.get(name).and_then(Value::as_i64).unwrap_or(default);
                KeepAlive { idle: part("keepIdle", 30), interval: part("keepIntvl", 15), count: part("keepCnt", 4) }
            }),
            smp_ping_interval: number("smpPingInterval", base.smp_ping_interval),
            smp_ping_count: number("smpPingCount", base.smp_ping_count),
        }
    }
}

/// A proxy address (`[user:password@][host]:port`) as the classic app saves
/// one: the JSON of its `NetworkProxy`, which [`proxy_address`] reads.
fn saved_proxy(address: &str) -> String {
    let (credentials, place) = match address.rsplit_once('@') {
        Some((credentials, place)) => (Some(credentials), place),
        None => (None, address),
    };
    let (host, port) = match place.rsplit_once(':') {
        Some((host, port)) if port.parse::<u16>().is_ok() => (host, port.parse::<i64>().unwrap_or(9050)),
        _ => (place, 9050),
    };
    let host = host.trim_matches(['[', ']']);
    let (username, password) = credentials.and_then(|c| c.split_once(':')).unwrap_or(("", ""));
    json!({
        "username": username,
        "password": password,
        "auth": if credentials.is_some() { "username" } else { "isolate" },
        "host": if host.is_empty() { "localhost" } else { host },
        "port": port,
    })
    .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn settings(pairs: &[(&str, &str)]) -> Option<NetworkConfig> {
        let map: HashMap<String, String> = pairs.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect();
        NetworkConfig::from_settings(&|key| map.get(key).cloned())
    }

    #[test]
    fn untouched_settings_leave_the_core_alone() {
        assert_eq!(settings(&[]), None);
        assert_eq!(settings(&[("SomethingElse", "1")]), None);
    }

    #[test]
    fn one_saved_setting_brings_the_classic_defaults_for_the_rest() {
        let config = settings(&[(keys::SMP_PROXY_MODE, "Unknown")]).unwrap();
        assert_eq!(config, NetworkConfig { smp_proxy_mode: "unknown".into(), ..NetworkConfig::classic_defaults() });
        // A value this program does not know falls back to the default, as in the app.
        let config = settings(&[(keys::SESSION_MODE, "Galaxy")]).unwrap();
        assert_eq!(config.session_mode, "session");
    }

    #[test]
    fn a_configured_proxy_is_never_dropped() {
        let config = settings(&[(keys::USE_SOCKS_PROXY, "true")]).unwrap();
        assert_eq!(config.socks_proxy.as_deref(), Some(":9050"));
        // Proxy defaults apply to the timeouts the user never saved.
        assert_eq!(config.tcp_connect_timeout, Timeout { background: 60_000_000, interactive: 30_000_000 });
        assert_eq!(config.tcp_timeout_per_kb, 15_000);
        assert_eq!(config.to_json()["socksProxy"], ":9050");

        let saved = r#"{"username":"","password":"","auth":"isolate","host":"10.0.0.5","port":9150}"#;
        let config = settings(&[(keys::USE_SOCKS_PROXY, "true"), (keys::PROXY, saved), (keys::TCP_TIMEOUT_PER_KB, "20000")]).unwrap();
        assert_eq!(config.socks_proxy.as_deref(), Some("10.0.0.5:9150"));
        assert_eq!(config.tcp_timeout_per_kb, 20_000);

        // The proxy saved but switched off: connect directly.
        let config = settings(&[(keys::USE_SOCKS_PROXY, "false"), (keys::PROXY, saved)]).unwrap();
        assert_eq!(config.socks_proxy, None);
        assert!(config.to_json().get("socksProxy").is_none());
    }

    #[test]
    fn a_malformed_proxy_never_means_a_direct_connection() {
        for saved in ["{broken", "a:b:c", ":", "   ", "\u{0}", "host:-1", r#"{"host":5}"#] {
            let lookup = |key: &str| match key {
                keys::USE_SOCKS_PROXY => Some("true".to_owned()),
                keys::PROXY => Some(saved.to_owned()),
                _ => None,
            };
            let config = NetworkConfig::from_settings(&lookup).expect("settings were saved");
            assert!(config.socks_proxy.is_some(), "{saved:?} would connect directly");
            assert!(config.to_json()["socksProxy"].is_string(), "{saved:?}");
        }
    }

    #[test]
    fn proxy_addresses_match_the_official_app() {
        assert_eq!(proxy_address(None), ":9050");
        assert_eq!(proxy_address(Some("localhost:9050")), ":9050");
        assert_eq!(proxy_address(Some("localhost:9150")), ":9150");
        assert_eq!(proxy_address(Some("proxy.lan:9050")), "proxy.lan");
        assert_eq!(proxy_address(Some(":1080")), ":1080");
        assert_eq!(proxy_address(Some(r#"{"auth":"username","username":"u","password":"p","host":"h","port":1}"#)), "u:p@h:1");
        assert_eq!(proxy_address(Some(r#"{"auth":"username","host":"localhost","port":9050}"#)), "@");
        assert_eq!(proxy_address(Some(r#"{"auth":"isolate","username":"u","password":"p","host":"::1","port":9050}"#)), "[::1]");
        assert_eq!(proxy_address(Some("{broken")), ":9050");
    }

    #[test]
    fn the_json_has_the_fields_of_the_official_net_cfg() {
        let json = NetworkConfig::classic_defaults().to_json();
        assert_eq!(
            json,
            json!({
                "socksMode": "always", "hostMode": "onionViaSocks", "requiredHostMode": false, "sessionMode": "session",
                "smpProxyMode": "always", "smpProxyFallback": "allowProtected", "smpWebPortServers": "preset",
                "tcpConnectTimeout": {"backgroundTimeout": 45000000, "interactiveTimeout": 15000000},
                "tcpTimeout": {"backgroundTimeout": 30000000, "interactiveTimeout": 10000000},
                "tcpTimeoutPerKb": 10000, "rcvConcurrency": 12,
                "tcpKeepAlive": {"keepIdle": 30, "keepIntvl": 15, "keepCnt": 4},
                "smpPingInterval": 1200000000, "smpPingCount": 3, "logTLSErrors": false
            })
        );
        // The same field names the core reports for its own configuration.
        let reported: Value = serde_json::from_str(include_str!("../../../fixtures/core-7.1.6/network.json")).unwrap();
        let reported = reported["result"]["networkConfig"].as_object().unwrap();
        for name in json.as_object().unwrap().keys() {
            assert!(reported.contains_key(name), "the core does not know `{name}`");
        }
        let without_keep_alive = settings(&[(keys::ENABLE_KEEP_ALIVE, "false")]).unwrap().to_json();
        assert!(without_keep_alive.get("tcpKeepAlive").is_none());
    }

    #[test]
    fn saved_settings_read_back_to_the_same_configuration() {
        let mut config = NetworkConfig::classic_defaults();
        for proxy in [None, Some("127.0.0.1:9150"), Some("user:secret@tor.example:1080"), Some(":9050"), Some("[::1]:9150")] {
            config.socks_proxy = proxy.map(str::to_owned);
            config.host_mode = "onion".into();
            config.smp_proxy_mode = "unprotected".into();
            config.smp_proxy_fallback = "prohibit".into();
            config.session_mode = "entity".into();
            config.smp_web_port_servers = "all".into();
            config.required_host_mode = true;
            config.tcp_timeout = Timeout { background: 41_000_000, interactive: 21_000_000 };
            config.tcp_connect_timeout = Timeout { background: 61_000_000, interactive: 31_000_000 };
            config.tcp_keep_alive = Some(KeepAlive { idle: 31, interval: 16, count: 5 });
            let saved = config.to_settings();
            let lookup = |key: &str| saved.iter().find(|(name, _)| *name == key).map(|(_, value)| value.clone());
            assert_eq!(NetworkConfig::from_settings(&lookup).as_ref(), Some(&config), "proxy {proxy:?}");
        }
        config.socks_proxy = None;
        config.tcp_keep_alive = None;
        let saved = config.to_settings();
        let lookup = |key: &str| saved.iter().find(|(name, _)| *name == key).map(|(_, value)| value.clone());
        assert_eq!(NetworkConfig::from_settings(&lookup), Some(config));
    }

    #[test]
    fn the_cores_report_is_read_back() {
        let recorded: Value = serde_json::from_str(include_str!("../../../fixtures/core-7.1.6/response_network_config.json")).unwrap();
        let base = NetworkConfig::classic_defaults();
        let config = NetworkConfig::from_json(&recorded["result"]["networkConfig"], &base);
        // The bare core's defaults, as recorded: no private routing, no proxy.
        assert_eq!((config.smp_proxy_mode.as_str(), config.smp_proxy_fallback.as_str()), ("never", "allow"));
        assert_eq!(config.socks_proxy, None);
        assert_eq!(config.tcp_keep_alive, Some(KeepAlive { idle: 30, interval: 15, count: 4 }));
        assert_eq!(config.tcp_timeout, Timeout { background: 30_000_000, interactive: 10_000_000 });
        // What is sent is what is read.
        assert_eq!(NetworkConfig::from_json(&base.to_json(), &config), base);
    }
}
