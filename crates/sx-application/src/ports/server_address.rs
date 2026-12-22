//! A server address taken apart, so that nothing outside has to parse it.

use super::{ServerStatistics, UserServer};

/// The parts of a server address
/// `smp://<key fingerprint>[:<password>]@<host>[,<host>...][:<port>]`.
///
/// A server usually lists two hosts: its name on the internet and its onion
/// address, by which it is reached through Tor.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ServerAddress {
    /// `smp` or `xftp`; empty when the address names none.
    pub scheme: String,
    /// The fingerprint of the server's key, by which it is recognised.
    pub fingerprint: String,
    /// The password for creating queues, on a server that asks for one.
    pub password: Option<String>,
    /// Every host, in the order given, without ports.
    pub hosts: Vec<String>,
    /// The port, when the address names one.
    pub port: Option<u16>,
}

impl ServerAddress {
    /// Takes an address apart. Lenient: a bare `host` is an address too
    /// (with nothing else known), so anything a list of servers can hold
    /// has at least a host to show. Empty text has none.
    pub fn parse(address: &str) -> Self {
        let address = address.trim();
        let (scheme, rest) = address.split_once("://").unwrap_or(("", address));
        // The key and password stand before the last `@`.
        let (identity, hosts) = match rest.rsplit_once('@') {
            Some((identity, hosts)) => (identity, hosts),
            None => ("", rest),
        };
        let (fingerprint, password) = match identity.split_once(':') {
            Some((fingerprint, password)) => (fingerprint, Some(password.to_owned()).filter(|p| !p.is_empty())),
            None => (identity, None),
        };
        let mut port = None;
        let hosts = hosts
            .split(',')
            .map(|host| {
                // A port may follow any host; they share it.
                match host.rsplit_once(':').and_then(|(name, number)| Some((name, number.parse::<u16>().ok()?))) {
                    Some((name, number)) => {
                        port = Some(number);
                        name
                    }
                    None => host,
                }
            })
            .map(str::trim)
            .filter(|host| !host.is_empty())
            .map(str::to_owned)
            .collect();
        Self { scheme: scheme.to_owned(), fingerprint: fingerprint.to_owned(), password, hosts, port }
    }

    /// The host that names the server: the first one.
    pub fn host(&self) -> &str {
        self.hosts.first().map_or("", String::as_str)
    }

    /// The server's onion address, when it lists one.
    pub fn onion_host(&self) -> Option<&str> {
        self.hosts.iter().map(String::as_str).find(|host| host.ends_with(".onion"))
    }
}

impl UserServer {
    /// The address taken apart: hosts, key fingerprint, port.
    pub fn address_parts(&self) -> ServerAddress {
        ServerAddress::parse(&self.address)
    }
}

impl ServerStatistics {
    /// The address taken apart: hosts, key fingerprint, port.
    pub fn address_parts(&self) -> ServerAddress {
        ServerAddress::parse(&self.address)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_gives_its_hosts_key_and_port() {
        let both = ServerAddress::parse("smp://0YuTwO05YJWS8rkjn9eLJDjQhFKvIYd8d4xG8X1blIU=@smp8.simplex.im,beccx4yfxxbvyhqypaavemqurytl6hozr47wfc7uuecacjqdvwpw2xid.onion");
        assert_eq!(both.scheme, "smp");
        assert_eq!(both.fingerprint, "0YuTwO05YJWS8rkjn9eLJDjQhFKvIYd8d4xG8X1blIU=");
        assert_eq!(both.hosts, ["smp8.simplex.im", "beccx4yfxxbvyhqypaavemqurytl6hozr47wfc7uuecacjqdvwpw2xid.onion"]);
        assert_eq!(both.host(), "smp8.simplex.im");
        assert_eq!(both.onion_host(), Some("beccx4yfxxbvyhqypaavemqurytl6hozr47wfc7uuecacjqdvwpw2xid.onion"));
        assert_eq!((both.password.as_deref(), both.port), (None, None));

        let own = ServerAddress::parse(" xftp://abc=:secret@files.example.org:5443 ");
        assert_eq!((own.scheme.as_str(), own.fingerprint.as_str(), own.password.as_deref()), ("xftp", "abc=", Some("secret")));
        assert_eq!((own.hosts.as_slice(), own.port, own.onion_host()), (["files.example.org".to_owned()].as_slice(), Some(5443), None));
        // A port after the first of two hosts is the server's port all the same.
        let ported = ServerAddress::parse("smp://k=@a.example:5223,b.onion");
        assert_eq!((ported.hosts.as_slice(), ported.port), (["a.example".to_owned(), "b.onion".to_owned()].as_slice(), Some(5223)));
    }

    #[test]
    fn what_is_not_a_full_address_still_has_a_host_to_show() {
        let bare = ServerAddress::parse("smp1.example");
        assert_eq!((bare.host(), bare.scheme.as_str(), bare.fingerprint.as_str()), ("smp1.example", "", ""));
        assert_eq!(ServerAddress::parse("").host(), "");
        assert!(ServerAddress::parse("smp://key@").hosts.is_empty());
    }
}
