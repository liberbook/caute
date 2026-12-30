//! Network settings, servers, operators and their conditions, statistics.

use std::time::Duration;

use caute_domain::{ProfileId, Timestamp};

use crate::Result;

/// Which addresses of a server are used.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HostMode {
    /// Onion addresses when a SOCKS proxy is set, public ones otherwise.
    OnionViaSocks,
    /// Onion addresses always.
    Onion,
    /// Public addresses always.
    Public,
}

/// How many connections to a server are made (transport isolation).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SessionMode {
    User,
    Session,
    Server,
    Entity,
}

/// When messages are sent through a relay that hides the user's address
/// from the recipient's server (private message routing).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PrivateRouting {
    Always,
    /// To servers the user does not use.
    Unknown,
    /// To unknown servers, when the address is not protected by a proxy.
    Unprotected,
    Never,
}

/// What happens when the relay or the destination does not support private routing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RoutingFallback {
    /// Send directly.
    Allow,
    /// Send directly only when the address is protected.
    AllowProtected,
    /// Do not send.
    Prohibit,
}

/// For which servers the web port (443) is used instead of 5223.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WebPort {
    All,
    Preset,
    Off,
}

/// TCP keep-alive probing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeepAliveSettings {
    pub idle: Duration,
    pub interval: Duration,
    pub count: u32,
}

/// The network settings of the "Network & servers" screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetworkSettings {
    /// `[user:password@]host:port` of a SOCKS proxy; `None` connects directly.
    pub socks_proxy: Option<String>,
    pub host_mode: HostMode,
    /// Refuse servers without the kind of address `host_mode` asks for.
    pub required_host_mode: bool,
    pub session_mode: SessionMode,
    pub private_routing: PrivateRouting,
    pub routing_fallback: RoutingFallback,
    pub web_port: WebPort,
    /// Time to connect, for what the user started and for background work.
    pub connect_timeout: (Duration, Duration),
    /// Time for an answer, likewise.
    pub response_timeout: (Duration, Duration),
    /// Extra time per kilobyte sent.
    pub timeout_per_kb: Duration,
    pub ping_interval: Duration,
    pub ping_count: u32,
    pub keep_alive: Option<KeepAliveSettings>,
}

impl NetworkSettings {
    /// Why these settings cannot be used, if they cannot.
    pub fn problem(&self) -> Option<String> {
        if let Some(proxy) = &self.socks_proxy {
            // `[user:password@][host][:port]`; the port defaults to 9050.
            let place = proxy.rsplit_once('@').map_or(proxy.as_str(), |(_, place)| place);
            let port = if place.ends_with(']') { None } else { place.rsplit_once(':').map(|(_, port)| port) };
            let bad_port = port.is_some_and(|port| !port.parse::<u16>().is_ok_and(|port| port > 0));
            if place.is_empty() || bad_port || place.contains(char::is_whitespace) {
                return Some("The SOCKS proxy is written as host:port, as in 127.0.0.1:9050.".to_owned());
            }
        }
        if self.host_mode == HostMode::Onion && self.socks_proxy.is_none() {
            return Some("Onion addresses can be reached only through a SOCKS proxy (Tor).".to_owned());
        }
        let short = Duration::from_secs(1);
        if self.connect_timeout.0 < short || self.connect_timeout.1 < short || self.response_timeout.0 < short || self.response_timeout.1 < short {
            return Some("Timeouts shorter than a second would break every connection.".to_owned());
        }
        if self.ping_count == 0 {
            return Some("The ping count must be at least 1.".to_owned());
        }
        None
    }
}

/// What a kind of server is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ServerKind {
    /// Messages (SMP).
    Messages,
    /// Files (XFTP).
    Files,
}

/// A server the profile uses or could use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserServer {
    /// Absent for a server not saved yet.
    pub id: Option<i64>,
    pub kind: ServerKind,
    /// `smp://fingerprint@host[,onion host]` or `xftp://...`, as the core
    /// takes it. [`UserServer::address_parts`] gives the hosts apart.
    pub address: String,
    /// Comes with the program; cannot be removed, only switched off.
    pub preset: bool,
    pub enabled: bool,
    /// Result of the last test: `None` when not tested.
    pub tested: Option<bool>,
    /// The operator it belongs to, when it is an operator's server.
    pub operator: Option<i64>,
}

/// Whether an operator's conditions of use are accepted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConditionsAcceptance {
    Accepted { at: Option<Timestamp> },
    /// To be accepted, by `deadline` when there is one.
    Required { deadline: Option<Timestamp> },
}

/// A company that runs preset servers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Operator {
    pub id: i64,
    pub name: String,
    pub legal_name: String,
    pub domains: Vec<String>,
    pub enabled: bool,
    pub conditions: ConditionsAcceptance,
    /// What its servers are used for: receiving messages, private routing,
    /// storing files, relaying file transfers.
    pub smp_storage: bool,
    pub smp_proxy: bool,
    pub xftp_storage: bool,
    pub xftp_proxy: bool,
}

/// The current conditions of use.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct UsageConditions {
    pub id: i64,
    /// The text (markdown), when the core has it.
    pub text: String,
    /// The conditions the user accepted earlier, when different from `id`.
    pub accepted_id: Option<i64>,
}

/// Counters of one server since `NetworkStatistics::since`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerStatistics {
    pub kind: ServerKind,
    pub address: String,
    /// In use now, as opposed to used earlier in this run.
    pub current: bool,
    pub connected: u32,
    pub connecting: u32,
    pub errors: u32,
    /// Messages sent and received, or bytes uploaded and downloaded.
    pub sent: u64,
    pub received: u64,
    pub subscriptions_active: u32,
    pub subscriptions_pending: u32,
}

/// What the "servers info" screen shows.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct NetworkStatistics {
    pub since: Timestamp,
    pub subscriptions_active: u32,
    pub subscriptions_pending: u32,
    pub servers: Vec<ServerStatistics>,
}

/// The network settings as the core runs with them.
pub trait NetworkControl: Send + Sync {
    fn settings(&self) -> Result<NetworkSettings>;
    /// Applies the settings at once and keeps them for the next start.
    fn apply(&self, settings: &NetworkSettings) -> Result<()>;
    /// Drops every connection and connects again.
    fn reconnect(&self) -> Result<()>;
    fn statistics(&self, profile: ProfileId) -> Result<NetworkStatistics>;
    fn reset_statistics(&self) -> Result<()>;
}

/// Servers, their operators and the conditions of use.
pub trait Servers: Send + Sync {
    fn operators(&self) -> Result<Vec<Operator>>;
    /// Switches operators on or off and sets what their servers are used for.
    fn set_operators(&self, operators: &[Operator]) -> Result<Vec<Operator>>;
    fn conditions(&self) -> Result<UsageConditions>;
    fn accept_conditions(&self, conditions: i64, operators: &[i64]) -> Result<Vec<Operator>>;
    fn servers(&self, profile: ProfileId) -> Result<Vec<UserServer>>;
    /// Saves the list: servers left out are removed (preset ones cannot be).
    fn set_servers(&self, profile: ProfileId, servers: &[UserServer]) -> Result<Vec<UserServer>>;
    /// Problems the list would cause (no server for messages, ...), as texts.
    fn validate(&self, profile: ProfileId, servers: &[UserServer]) -> Result<Vec<String>>;
    /// Tries a server; `Ok(Some(text))` says at which step it failed.
    fn test(&self, profile: ProfileId, address: &str) -> Result<Option<String>>;
}
