//! Network settings, servers and operators, statistics, privacy switches
//! and the user's own profile.

use std::path::Path;
use std::time::Duration;

use serde_json::{json, Value};

use caute_application::ports::{
    Address, ConditionsAcceptance, HostMode, KeepAliveSettings, NetworkControl, NetworkSettings, NetworkStatistics,
    Operator, OwnProfile, Privacy, PrivacyChange, PrivacySettings, PrivateRouting, ProfileEditor, RoutingFallback,
    ServerKind, ServerStatistics, Servers, SessionMode, UsageConditions, UserServer, WebPort,
};
use caute_application::{AppError, Result};
use caute_domain::{ProfileId, Timestamp};
use caute_wire::commands;
use caute_wire::responses::Response;

use crate::errors;
use crate::gateway::CoreGateway;
use crate::map;
use crate::network::{KeepAlive, NetworkConfig, Timeout};
use crate::picture::{self, Picture};

// ---------------------------------------------------------------- network

/// Pairs each choice with the word the core uses for it.
macro_rules! words {
    ($name:ident, $kind:ty, [$(($variant:path, $word:literal)),* $(,)?], $default:path) => {
        mod $name {
            use super::*;

            pub(super) fn word(value: $kind) -> &'static str {
                match value {
                    $($variant => $word,)*
                }
            }

            pub(super) fn read(word: &str) -> $kind {
                match word {
                    $($word => $variant,)*
                    _ => $default,
                }
            }
        }
    };
}

words!(host_mode, HostMode, [(HostMode::OnionViaSocks, "onionViaSocks"), (HostMode::Onion, "onion"), (HostMode::Public, "public")], HostMode::OnionViaSocks);
words!(
    session_mode,
    SessionMode,
    [(SessionMode::User, "user"), (SessionMode::Session, "session"), (SessionMode::Server, "server"), (SessionMode::Entity, "entity")],
    SessionMode::Session
);
words!(
    private_routing,
    PrivateRouting,
    [
        (PrivateRouting::Always, "always"),
        (PrivateRouting::Unknown, "unknown"),
        (PrivateRouting::Unprotected, "unprotected"),
        (PrivateRouting::Never, "never")
    ],
    PrivateRouting::Unknown
);
words!(
    routing_fallback,
    RoutingFallback,
    [(RoutingFallback::Allow, "allow"), (RoutingFallback::AllowProtected, "allowProtected"), (RoutingFallback::Prohibit, "prohibit")],
    RoutingFallback::AllowProtected
);
words!(web_port, WebPort, [(WebPort::All, "all"), (WebPort::Preset, "preset"), (WebPort::Off, "off")], WebPort::Preset);

fn micros(duration: Duration) -> i64 {
    i64::try_from(duration.as_micros()).unwrap_or(i64::MAX)
}

fn from_micros(micros: i64) -> Duration {
    Duration::from_micros(u64::try_from(micros).unwrap_or(0))
}

fn whole_seconds(duration: Duration) -> i64 {
    i64::try_from(duration.as_secs()).unwrap_or(i64::MAX)
}

/// The configuration in the application's terms.
pub(crate) fn network_settings(config: &NetworkConfig) -> NetworkSettings {
    NetworkSettings {
        socks_proxy: config.socks_proxy.clone(),
        host_mode: host_mode::read(&config.host_mode),
        required_host_mode: config.required_host_mode,
        session_mode: session_mode::read(&config.session_mode),
        private_routing: private_routing::read(&config.smp_proxy_mode),
        routing_fallback: routing_fallback::read(&config.smp_proxy_fallback),
        web_port: web_port::read(&config.smp_web_port_servers),
        connect_timeout: (from_micros(config.tcp_connect_timeout.interactive), from_micros(config.tcp_connect_timeout.background)),
        response_timeout: (from_micros(config.tcp_timeout.interactive), from_micros(config.tcp_timeout.background)),
        timeout_per_kb: from_micros(config.tcp_timeout_per_kb),
        ping_interval: from_micros(config.smp_ping_interval),
        ping_count: u32::try_from(config.smp_ping_count).unwrap_or(3),
        keep_alive: config.tcp_keep_alive.map(|keep| KeepAliveSettings {
            idle: Duration::from_secs(u64::try_from(keep.idle).unwrap_or(30)),
            interval: Duration::from_secs(u64::try_from(keep.interval).unwrap_or(15)),
            count: u32::try_from(keep.count).unwrap_or(4),
        }),
    }
}

/// `base` with the application's settings put in; what the application does
/// not know about (receive concurrency, SOCKS mode) stays as it is.
pub(crate) fn network_config(settings: &NetworkSettings, base: &NetworkConfig) -> NetworkConfig {
    NetworkConfig {
        socks_proxy: settings.socks_proxy.as_ref().map(|proxy| proxy.trim().to_owned()),
        host_mode: host_mode::word(settings.host_mode).to_owned(),
        required_host_mode: settings.required_host_mode,
        session_mode: session_mode::word(settings.session_mode).to_owned(),
        smp_proxy_mode: private_routing::word(settings.private_routing).to_owned(),
        smp_proxy_fallback: routing_fallback::word(settings.routing_fallback).to_owned(),
        smp_web_port_servers: web_port::word(settings.web_port).to_owned(),
        tcp_connect_timeout: Timeout { interactive: micros(settings.connect_timeout.0), background: micros(settings.connect_timeout.1) },
        tcp_timeout: Timeout { interactive: micros(settings.response_timeout.0), background: micros(settings.response_timeout.1) },
        tcp_timeout_per_kb: micros(settings.timeout_per_kb),
        smp_ping_interval: micros(settings.ping_interval),
        smp_ping_count: i64::from(settings.ping_count),
        tcp_keep_alive: settings.keep_alive.map(|keep| KeepAlive {
            idle: whole_seconds(keep.idle),
            interval: whole_seconds(keep.interval),
            count: i64::from(keep.count),
        }),
        ..base.clone()
    }
}

fn count(value: &Value) -> u32 {
    value.as_u64().and_then(|n| u32::try_from(n).ok()).unwrap_or(0)
}

/// The statistics of the active profile from a `serversSummary`.
pub(crate) fn statistics(summary: &Value) -> NetworkStatistics {
    let mut servers = Vec::new();
    let smp = &summary["currentUserSMP"];
    for (list, current) in [("currentlyUsedSMPServers", true), ("previouslyUsedSMPServers", false), ("onlyProxiedSMPServers", false)] {
        for server in smp[list].as_array().into_iter().flatten() {
            let stats = &server["stats"];
            let sent = ["_sentDirect", "_sentViaProxy"].iter().filter_map(|name| stats[*name].as_u64()).sum();
            servers.push(ServerStatistics {
                kind: ServerKind::Messages,
                address: server["smpServer"].as_str().unwrap_or_default().to_owned(),
                current,
                connected: count(&server["sessions"]["ssConnected"]),
                connecting: count(&server["sessions"]["ssConnecting"]),
                errors: count(&server["sessions"]["ssErrors"]),
                sent,
                received: stats["_recvMsgs"].as_u64().unwrap_or(0),
                subscriptions_active: count(&server["subs"]["ssActive"]),
                subscriptions_pending: count(&server["subs"]["ssPending"]),
            });
        }
    }
    let xftp = &summary["currentUserXFTP"];
    for (list, current) in [("currentlyUsedXFTPServers", true), ("previouslyUsedXFTPServers", false)] {
        for server in xftp[list].as_array().into_iter().flatten() {
            let stats = &server["stats"];
            servers.push(ServerStatistics {
                kind: ServerKind::Files,
                address: server["xftpServer"].as_str().unwrap_or_default().to_owned(),
                current,
                connected: count(&server["sessions"]["ssConnected"]),
                connecting: count(&server["sessions"]["ssConnecting"]),
                errors: count(&server["sessions"]["ssErrors"]),
                // The core counts kilobytes.
                sent: stats["_uploadsSize"].as_u64().unwrap_or(0) * 1024,
                received: stats["_downloadsSize"].as_u64().unwrap_or(0) * 1024,
                subscriptions_active: 0,
                subscriptions_pending: 0,
            });
        }
    }
    NetworkStatistics {
        since: Timestamp(summary["statsStartedAt"].as_str().unwrap_or_default().to_owned()),
        subscriptions_active: count(&smp["smpTotals"]["subs"]["ssActive"]),
        subscriptions_pending: count(&smp["smpTotals"]["subs"]["ssPending"]),
        servers,
    }
}

impl NetworkControl for CoreGateway {
    fn settings(&self) -> Result<NetworkSettings> {
        let base = self.network_config().unwrap_or_else(NetworkConfig::classic_defaults);
        // Before the database is open there is no core to ask.
        let config = match self.value(&commands::get_network_config()) {
            Ok(result) => NetworkConfig::from_json(&result["networkConfig"], &base),
            Err(_) => base,
        };
        Ok(network_settings(&config))
    }

    fn apply(&self, settings: &NetworkSettings) -> Result<()> {
        let base = self.network_config().unwrap_or_else(NetworkConfig::classic_defaults);
        let config = network_config(settings, &base);
        self.perform(&commands::set_network_config(&config.to_json()))?;
        // The core forgets them when it stops: the next start sends these.
        self.set_network_config(config);
        Ok(())
    }

    fn reconnect(&self) -> Result<()> {
        self.perform(&commands::reconnect_all_servers())
    }

    fn statistics(&self, profile: ProfileId) -> Result<NetworkStatistics> {
        Ok(statistics(&self.value(&commands::get_servers_summary(profile.0))?["serversSummary"]))
    }

    fn reset_statistics(&self) -> Result<()> {
        self.perform(&commands::reset_servers_stats())
    }
}

// ---------------------------------------------------------------- servers and operators

pub(crate) fn operator(raw: &Value) -> Option<Operator> {
    let acceptance = &raw["conditionsAcceptance"];
    let moment = |name: &str| acceptance[name].as_str().map(|text| Timestamp(text.to_owned()));
    Some(Operator {
        id: raw["operatorId"].as_i64()?,
        name: raw["tradeName"].as_str().unwrap_or_default().to_owned(),
        legal_name: raw["legalName"].as_str().unwrap_or_default().to_owned(),
        domains: raw["serverDomains"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect(),
        enabled: raw["enabled"].as_bool().unwrap_or(false),
        conditions: match acceptance["type"].as_str() {
            Some("accepted") => ConditionsAcceptance::Accepted { at: moment("acceptedAt") },
            _ => ConditionsAcceptance::Required { deadline: moment("deadline") },
        },
        smp_storage: raw["smpRoles"]["storage"].as_bool().unwrap_or(false),
        smp_proxy: raw["smpRoles"]["proxy"].as_bool().unwrap_or(false),
        xftp_storage: raw["xftpRoles"]["storage"].as_bool().unwrap_or(false),
        xftp_proxy: raw["xftpRoles"]["proxy"].as_bool().unwrap_or(false),
    })
}

fn operators(result: &Value) -> Vec<Operator> {
    result["conditions"]["serverOperators"].as_array().into_iter().flatten().filter_map(operator).collect()
}

/// The operators as the core listed them, with the application's changes.
pub(crate) fn changed_operators(current: &Value, wanted: &[Operator]) -> Value {
    let mut list = current.as_array().cloned().unwrap_or_default();
    for raw in &mut list {
        let Some(change) = wanted.iter().find(|operator| Some(operator.id) == raw["operatorId"].as_i64()) else { continue };
        raw["enabled"] = Value::from(change.enabled);
        raw["smpRoles"]["storage"] = Value::from(change.smp_storage);
        raw["smpRoles"]["proxy"] = Value::from(change.smp_proxy);
        raw["xftpRoles"]["storage"] = Value::from(change.xftp_storage);
        raw["xftpRoles"]["proxy"] = Value::from(change.xftp_proxy);
    }
    Value::Array(list)
}

const SERVER_LISTS: [(&str, ServerKind); 2] = [("smpServers", ServerKind::Messages), ("xftpServers", ServerKind::Files)];

/// The servers of a profile, from the core's list grouped by operator.
pub(crate) fn user_servers(groups: &Value) -> Vec<UserServer> {
    let mut servers = Vec::new();
    for group in groups.as_array().into_iter().flatten() {
        let operator = group["operator"]["operatorId"].as_i64();
        for (list, kind) in SERVER_LISTS {
            for raw in group[list].as_array().into_iter().flatten() {
                if raw["deleted"].as_bool() == Some(true) {
                    continue;
                }
                servers.push(UserServer {
                    id: raw["serverId"].as_i64(),
                    kind,
                    address: raw["server"].as_str().unwrap_or_default().to_owned(),
                    preset: raw["preset"].as_bool().unwrap_or(false),
                    enabled: raw["enabled"].as_bool().unwrap_or(false),
                    tested: raw["tested"].as_bool(),
                    operator,
                });
            }
        }
    }
    servers
}

/// The core's grouped list changed to hold exactly `wanted`: servers left
/// out are marked deleted (preset ones only switched off), new ones are
/// added to the group without an operator. Everything else in the list
/// (operators, chat relays) goes back as it came.
pub(crate) fn changed_servers(current: &Value, wanted: &[UserServer]) -> Value {
    let mut groups = current.as_array().cloned().unwrap_or_default();
    let matches = |raw: &Value, kind: ServerKind, server: &UserServer| {
        server.kind == kind
            && match (server.id, raw["serverId"].as_i64()) {
                (Some(wanted), Some(known)) => wanted == known,
                _ => raw["server"].as_str() == Some(server.address.as_str()),
            }
    };
    let mut placed = vec![false; wanted.len()];
    for group in &mut groups {
        for (list, kind) in SERVER_LISTS {
            for raw in group[list].as_array_mut().into_iter().flatten() {
                match wanted.iter().position(|server| matches(raw, kind, server)) {
                    Some(index) => {
                        placed[index] = true;
                        raw["enabled"] = Value::from(wanted[index].enabled);
                        raw["deleted"] = Value::from(false);
                        if !raw["preset"].as_bool().unwrap_or(false) {
                            raw["server"] = Value::from(wanted[index].address.trim());
                        }
                    }
                    None if raw["preset"].as_bool() == Some(true) => raw["enabled"] = Value::from(false),
                    None => raw["deleted"] = Value::from(true),
                }
            }
        }
    }
    let new: Vec<&UserServer> = wanted.iter().zip(&placed).filter(|(_, placed)| !**placed).map(|(server, _)| server).collect();
    if !new.is_empty() {
        let own = match groups.iter().position(|group| !group["operator"].is_object()) {
            Some(index) => index,
            None => {
                groups.push(json!({"operator": null, "smpServers": [], "xftpServers": [], "chatRelays": []}));
                groups.len() - 1
            }
        };
        for server in new {
            let list = SERVER_LISTS.iter().find(|(_, kind)| *kind == server.kind).map_or("smpServers", |(list, _)| list);
            // `roles` has to be there (core 7.1.6 refuses the list without it), empty as for every server.
            let entry = json!({"server": server.address.trim(), "preset": false, "enabled": server.enabled, "deleted": false, "roles": {}});
            match groups[own][list].as_array_mut() {
                Some(known) => known.push(entry),
                None => groups[own][list] = json!([entry]),
            }
        }
    }
    Value::Array(groups)
}

/// `noServers` + `smp` -> "No servers (smp)"; the error tags of the core in words.
fn server_problem(error: &Value) -> String {
    let tag = error["type"].as_str().unwrap_or("problem");
    let mut text = String::new();
    for (index, c) in tag.chars().enumerate() {
        if c.is_uppercase() && index > 0 {
            text.push(' ');
        }
        text.extend(if index == 0 { c.to_uppercase().collect::<Vec<_>>() } else { c.to_lowercase().collect() });
    }
    let about: Vec<String> = ["protocol", "duplicateServer", "duplicateHost", "user"]
        .iter()
        .filter_map(|name| match &error[*name] {
            Value::String(text) => Some(text.clone()),
            Value::Object(fields) => fields.get("localDisplayName").and_then(Value::as_str).map(str::to_owned),
            _ => None,
        })
        .collect();
    if about.is_empty() {
        text
    } else {
        format!("{text} ({})", about.join(", "))
    }
}

impl CoreGateway {
    fn servers_json(&self, profile: ProfileId) -> Result<Value> {
        self.value(&commands::get_user_servers(profile.0)).map(|mut result| result["userServers"].take())
    }
}

impl Servers for CoreGateway {
    fn operators(&self) -> Result<Vec<Operator>> {
        Ok(operators(&self.value(&commands::get_server_operators())?))
    }

    fn set_operators(&self, wanted: &[Operator]) -> Result<Vec<Operator>> {
        let current = self.value(&commands::get_server_operators())?;
        let changed = changed_operators(&current["conditions"]["serverOperators"], wanted);
        Ok(operators(&self.value(&commands::set_server_operators(&changed))?))
    }

    fn conditions(&self) -> Result<UsageConditions> {
        let result = self.value(&commands::get_usage_conditions())?;
        let id = result["usageConditions"]["conditionsId"].as_i64().unwrap_or(0);
        Ok(UsageConditions {
            id,
            text: result["conditionsText"].as_str().unwrap_or_default().to_owned(),
            accepted_id: result["acceptedConditions"]["conditionsId"].as_i64().filter(|accepted| *accepted != id),
        })
    }

    fn accept_conditions(&self, conditions: i64, accepted_by: &[i64]) -> Result<Vec<Operator>> {
        Ok(operators(&self.value(&commands::accept_conditions(conditions, accepted_by))?))
    }

    fn servers(&self, profile: ProfileId) -> Result<Vec<UserServer>> {
        Ok(user_servers(&self.servers_json(profile)?))
    }

    fn set_servers(&self, profile: ProfileId, servers: &[UserServer]) -> Result<Vec<UserServer>> {
        let changed = changed_servers(&self.servers_json(profile)?, servers);
        self.perform(&commands::set_user_servers(profile.0, &changed))?;
        Servers::servers(self, profile)
    }

    fn validate(&self, profile: ProfileId, servers: &[UserServer]) -> Result<Vec<String>> {
        let changed = changed_servers(&self.servers_json(profile)?, servers);
        let result = self.value(&commands::validate_servers(profile.0, &changed))?;
        Ok(result["serverErrors"].as_array().into_iter().flatten().map(server_problem).collect())
    }

    fn test(&self, profile: ProfileId, address: &str) -> Result<Option<String>> {
        let result = self.value(&commands::test_server(profile.0, address.trim()))?;
        let failure = &result["testFailure"];
        Ok(failure.is_object().then(|| {
            let step = failure["testStep"].as_str().unwrap_or("test");
            let error = caute_wire::ChatError::from_raw(json!({"type": "errorAgent", "agentError": failure["testError"].clone()}));
            format!("{step}: {}", errors::describe(&error))
        }))
    }
}

// ---------------------------------------------------------------- privacy

impl CoreGateway {
    /// The profile as the core lists it (`/users`), as JSON.
    fn user_json(&self, profile: ProfileId) -> Result<Value> {
        let mut result = self.value(&commands::list_users())?;
        let users = result["users"].as_array_mut().map(std::mem::take).unwrap_or_default();
        users
            .into_iter()
            .map(|mut info| info["user"].take())
            .find(|user| user["userId"].as_i64() == Some(profile.0))
            .ok_or_else(|| AppError::NotFound("The profile".to_owned()))
    }
}

impl Privacy for CoreGateway {
    fn settings(&self, profile: ProfileId) -> Result<PrivacySettings> {
        let user = self.user_json(profile)?;
        Ok(PrivacySettings {
            receipts_contacts: user["sendRcptsContacts"].as_bool().unwrap_or(false),
            receipts_groups: user["sendRcptsSmallGroups"].as_bool().unwrap_or(false),
            auto_accept_member_contacts: user["autoAcceptMemberContacts"].as_bool().unwrap_or(false),
            encrypt_local_files: self.encrypts_local_files(),
            auto_receive_media: self.auto_receives_media(),
        })
    }

    fn change(&self, profile: ProfileId, change: PrivacyChange) -> Result<()> {
        match change {
            PrivacyChange::ReceiptsContacts { on, clear_overrides } => {
                self.perform(&commands::set_contact_receipts(profile.0, on, clear_overrides))
            }
            PrivacyChange::ReceiptsGroups { on, clear_overrides } => {
                self.perform(&commands::set_group_receipts(profile.0, on, clear_overrides))
            }
            PrivacyChange::AutoAcceptMemberContacts(on) => self.perform(&commands::set_auto_accept_member_contacts(profile.0, on)),
            PrivacyChange::EncryptLocalFiles(on) => {
                self.perform(&commands::set_encrypt_local_files(on))?;
                self.set_encrypts_local_files(on);
                Ok(())
            }
            PrivacyChange::AutoReceiveMedia(on) => {
                self.set_auto_receives_media(on);
                Ok(())
            }
        }
    }
}

// ---------------------------------------------------------------- the own profile

pub(crate) fn own_profile(profile: &Value) -> OwnProfile {
    let text = |name: &str| profile[name].as_str().unwrap_or_default().to_owned();
    OwnProfile {
        display_name: text("displayName"),
        full_name: text("fullName"),
        bio: text("shortDescr"),
        image: profile["image"].as_str().filter(|image| !image.is_empty()).map(str::to_owned),
        address_in_profile: profile["contactLink"].as_str().is_some_and(|link| !link.is_empty()),
    }
}

/// The profile as the core has it with the editable parts replaced; what
/// this program does not edit (preferences, the address, ...) stays.
pub(crate) fn changed_profile(current: &Value, changed: &OwnProfile) -> Value {
    let mut profile = current.as_object().cloned().unwrap_or_default();
    // Local to this device; not part of the profile that is sent.
    profile.remove("profileId");
    profile.remove("localAlias");
    profile.insert("displayName".to_owned(), Value::from(changed.display_name.as_str()));
    profile.insert("fullName".to_owned(), Value::from(changed.full_name.as_str()));
    for (name, value) in [("shortDescr", Some(changed.bio.as_str()).filter(|bio| !bio.is_empty())), ("image", changed.image.as_deref())] {
        match value {
            Some(value) => profile.insert(name.to_owned(), Value::from(value)),
            None => profile.remove(name),
        };
    }
    Value::Object(profile)
}

impl ProfileEditor for CoreGateway {
    fn own(&self, profile: ProfileId) -> Result<OwnProfile> {
        Ok(own_profile(&self.user_json(profile)?["profile"]))
    }

    fn update(&self, profile: ProfileId, changed: &OwnProfile) -> Result<OwnProfile> {
        let current = self.user_json(profile)?;
        let command = commands::update_profile_json(profile.0, &changed_profile(&current["profile"], changed));
        match self.request(&command)? {
            Response::UserProfileUpdated { .. } | Response::UserProfileNoChange { .. } => ProfileEditor::own(self, profile),
            other => Err(crate::session::unexpected(&command, &other)),
        }
    }

    fn share_address(&self, profile: ProfileId, share: bool) -> Result<OwnProfile> {
        let command = commands::set_profile_address(profile.0, share);
        match self.request(&command)? {
            Response::UserProfileUpdated { .. } | Response::UserProfileNoChange { .. } => ProfileEditor::own(self, profile),
            other => Err(crate::session::unexpected(&command, &other)),
        }
    }

    fn add_address_short_link(&self, profile: ProfileId) -> Result<Address> {
        let command = commands::add_address_short_link(profile.0);
        match self.request(&command)? {
            Response::UserContactLink { contact_link } | Response::UserContactLinkUpdated { contact_link } => {
                Ok(map::people::address(&contact_link))
            }
            other => Err(crate::session::unexpected(&command, &other)),
        }
    }

    fn avatar(&self, file: &Path) -> Result<String> {
        let picture = Picture::open(file).map_err(|error| AppError::Io(error.0))?;
        picture.avatar(picture::MAX_PROFILE_IMAGE_CHARS).map_err(|error| AppError::Io(error.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::fixtures::fixture;

    fn result(json: &str) -> Value {
        serde_json::from_str::<Value>(json).unwrap()["result"].take()
    }

    #[test]
    fn network_settings_survive_the_round_trip() {
        for base in [NetworkConfig::classic_defaults(), NetworkConfig { socks_proxy: Some("127.0.0.1:9050".into()), tcp_keep_alive: None, ..NetworkConfig::classic_defaults() }] {
            let settings = network_settings(&base);
            assert_eq!(network_config(&settings, &base), base);
        }
        let defaults = network_settings(&NetworkConfig::classic_defaults());
        assert_eq!(defaults.private_routing, PrivateRouting::Always);
        assert_eq!(defaults.routing_fallback, RoutingFallback::AllowProtected);
        assert_eq!(defaults.connect_timeout, (Duration::from_secs(15), Duration::from_secs(45)));
        assert_eq!(defaults.problem(), None);
        // What the application cannot set is kept.
        let odd = NetworkConfig { rcv_concurrency: 3, socks_mode: "onion".into(), ..NetworkConfig::classic_defaults() };
        let mut settings = network_settings(&odd);
        settings.host_mode = HostMode::Public;
        let changed = network_config(&settings, &odd);
        assert_eq!((changed.rcv_concurrency, changed.socks_mode.as_str(), changed.host_mode.as_str()), (3, "onion", "public"));
    }

    #[test]
    fn recorded_statistics_are_summed_up_per_server() {
        let stats = statistics(&result(fixture!("response_servers_summary"))["serversSummary"]);
        assert_eq!(stats.since.date(), "2026-12-21");
        assert_eq!((stats.subscriptions_active, stats.subscriptions_pending), (4, 0));
        let current: Vec<_> = stats.servers.iter().filter(|server| server.current).collect();
        assert_eq!(current.len(), 3);
        assert!(current.iter().all(|server| server.kind == ServerKind::Messages && server.address.starts_with("smp://")));
        assert_eq!(current.iter().map(|server| server.connected).sum::<u32>(), 3);
        assert!(stats.servers.iter().map(|server| server.sent).sum::<u64>() >= 13);
        assert_eq!(stats.servers.iter().filter(|server| !server.current).count(), 1);
    }

    #[test]
    fn recorded_operators_and_their_changes() {
        let recorded = result(fixture!("response_operators"));
        let listed = operators(&recorded);
        assert_eq!(listed.iter().map(|operator| operator.name.as_str()).collect::<Vec<_>>(), ["SimpleX Chat", "Flux"]);
        assert!(listed[0].enabled && listed[0].smp_storage && listed[0].xftp_proxy);
        assert!(matches!(listed[0].conditions, ConditionsAcceptance::Required { .. }));
        let mut flux = listed[1].clone();
        flux.enabled = false;
        flux.smp_proxy = false;
        flux.smp_storage = true;
        let changed = changed_operators(&recorded["conditions"]["serverOperators"], &[flux]);
        assert_eq!(changed[1]["enabled"], false);
        assert_eq!(changed[1]["smpRoles"], json!({"storage": true, "proxy": false, "names": true}));
        // The other operator and every field not edited go back untouched.
        assert_eq!(changed[0], recorded["conditions"]["serverOperators"][0]);
        assert_eq!(changed[1]["legalName"], "InFlux Technologies Limited");
        let accepted = operator(&json!({"operatorId": 1, "conditionsAcceptance": {"type": "accepted", "acceptedAt": "2026-01-01T00:00:00Z"}})).unwrap();
        assert_eq!(accepted.conditions, ConditionsAcceptance::Accepted { at: Some(Timestamp("2026-01-01T00:00:00Z".into())) });
    }

    #[test]
    fn recorded_servers_are_listed_and_changed_in_place() {
        let recorded = result(fixture!("response_user_servers"))["userServers"].take();
        let listed = user_servers(&recorded);
        assert!(listed.iter().all(|server| server.preset && server.id.is_some() && server.operator.is_some()));
        assert!(listed.iter().any(|server| server.kind == ServerKind::Files));
        // Unchanged, the list goes back as it came.
        assert_eq!(changed_servers(&recorded, &listed), recorded);

        let mut wanted = listed.clone();
        let dropped = wanted.remove(0);
        wanted[0].enabled = !wanted[0].enabled;
        let flipped = wanted[0].clone();
        wanted.push(UserServer { id: None, kind: ServerKind::Files, address: " xftp://abc=@files.example.org ".into(), preset: false, enabled: true, tested: None, operator: None });
        let changed = changed_servers(&recorded, &wanted);
        let after = user_servers(&changed);
        // A preset server that was left out is switched off, not removed.
        assert_eq!(after.iter().find(|server| server.id == dropped.id).map(|server| server.enabled), Some(false));
        assert_eq!(after.iter().find(|server| server.id == flipped.id).map(|server| server.enabled), Some(flipped.enabled));
        let own = after.iter().find(|server| server.address == "xftp://abc=@files.example.org").unwrap();
        assert_eq!((own.id, own.operator, own.preset), (None, None, false));
        // Chat relays and operators are not touched.
        assert_eq!(changed[0]["chatRelays"], recorded[0]["chatRelays"]);
        assert_eq!(changed[0]["operator"], recorded[0]["operator"]);
        // Removing the own server again marks it deleted, and it is no longer listed.
        let removed = changed_servers(&changed, &listed);
        assert!(user_servers(&removed).iter().all(|server| server.address != own.address));
    }

    #[test]
    fn server_problems_and_test_results_read_as_text() {
        assert_eq!(server_problem(&json!({"type": "noServers", "protocol": "smp"})), "No servers (smp)");
        assert_eq!(server_problem(&json!({"type": "storageMissing", "protocol": "xftp", "user": {"localDisplayName": "alice"}})), "Storage missing (xftp, alice)");
        assert_eq!(server_problem(&json!({})), "Problem");
        // A recorded successful test has no failure.
        assert!(!result(fixture!("response_server_test"))["testFailure"].is_object());
    }

    #[test]
    fn the_own_profile_is_read_and_changed_without_losing_fields() {
        let recorded = result(fixture!("response_profile_updated"));
        let own = own_profile(&recorded["toProfile"]);
        assert_eq!((own.full_name.as_str(), own.bio.as_str(), own.address_in_profile), ("Alice A", "bio text", false));
        assert!(own.image.is_some());
        assert!(own_profile(&result(fixture!("response_profile_address"))["toProfile"]).address_in_profile);

        let current = json!({"profileId": 1, "localAlias": "", "displayName": "alice", "fullName": "", "image": "data:image/jpg;base64,AA",
            "contactLink": "https://smp9.simplex.im/a#x", "preferences": {"calls": {"allow": "no"}}});
        let wanted = OwnProfile { display_name: "alice".into(), full_name: "Alice".into(), bio: "hi".into(), image: None, address_in_profile: false };
        assert_eq!(
            changed_profile(&current, &wanted),
            json!({"displayName": "alice", "fullName": "Alice", "shortDescr": "hi",
                "contactLink": "https://smp9.simplex.im/a#x", "preferences": {"calls": {"allow": "no"}}})
        );
    }
}
