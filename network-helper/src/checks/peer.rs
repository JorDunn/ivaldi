//! The peers of a WireGuard VPN.

use std::fmt;
use std::net::{IpAddr, Ipv6Addr};

use serde::Deserialize;
use zbus::zvariant::Type;

use super::address::{is_reserved, parse_ip};
use super::{PublicKey, SecretKey, SecretText, Subnet, number};
use crate::error::Error;

const MAX_PEERS: usize = 16;
const MAX_RANGES: usize = 64;

/// A peer as the caller sends it, `(sssasq)`.
#[derive(Debug, Clone, Deserialize, Type)]
#[zvariant(crate = "zbus::zvariant")]
pub struct PeerText {
    pub public_key: String,
    /// Empty for none.
    pub preshared_key: SecretText,
    /// Empty for none.
    pub endpoint: String,
    pub allowed_ips: Vec<String>,
    /// Seconds; 0 is off.
    pub keepalive: u16,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Peer {
    pub public_key: PublicKey,
    pub preshared_key: Option<SecretKey>,
    pub endpoint: Option<Endpoint>,
    pub allowed_ips: Vec<Subnet>,
    pub keepalive: u16,
}

impl Peer {
    fn parse(text: &PeerText) -> Result<Self, Error> {
        let preshared_key = match text.preshared_key.as_str() {
            "" => None,
            key => Some(SecretKey::parse(key, "preshared key")?),
        };
        let endpoint = match text.endpoint.as_str() {
            "" => None,
            endpoint => Some(Endpoint::parse(endpoint)?),
        };
        if !(1..=MAX_RANGES).contains(&text.allowed_ips.len()) {
            return Err(Error::InvalidValue("allowed IPs"));
        }
        Ok(Self {
            public_key: PublicKey::parse(&text.public_key)?,
            preshared_key,
            endpoint,
            allowed_ips: text
                .allowed_ips
                .iter()
                .map(|range| Subnet::parse_range(range))
                .collect::<Result<_, _>>()?,
            keepalive: text.keepalive,
        })
    }
}

/// Checks a VPN's peers: 1 to 16, each with a different public key.
pub fn peers(texts: &[PeerText]) -> Result<Vec<Peer>, Error> {
    if !(1..=MAX_PEERS).contains(&texts.len()) {
        return Err(Error::InvalidValue("peers"));
    }
    let peers = texts
        .iter()
        .map(Peer::parse)
        .collect::<Result<Vec<_>, _>>()?;
    let repeated = peers.iter().enumerate().any(|(index, peer)| {
        peers[..index]
            .iter()
            .any(|earlier| earlier.public_key == peer.public_key)
    });
    if repeated {
        return Err(Error::InvalidValue("public key"));
    }
    Ok(peers)
}

/// Where a peer can be reached: a host and a port.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoint {
    pub host: Host,
    pub port: u16,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Host {
    Address(IpAddr),
    Name(String),
}

impl Endpoint {
    pub fn parse(text: &str) -> Result<Self, Error> {
        Self::parse_parts(text).ok_or(Error::InvalidValue("endpoint"))
    }

    fn parse_parts(text: &str) -> Option<Self> {
        let (host, port) = text.rsplit_once(':')?;
        let port = number(port).filter(|port| *port != 0)?;
        let host = if let Some(inner) = host.strip_prefix('[') {
            let address: Ipv6Addr = inner.strip_suffix(']')?.parse().ok()?;
            Host::Address(parse_ip(&address.to_string())?)
        } else if let Ok(IpAddr::V4(address)) = host.parse() {
            Host::Address(address.into())
        } else if is_host_name(host) {
            Host::Name(host.to_owned())
        } else {
            return None;
        };
        if matches!(host, Host::Address(address) if is_reserved(address)) {
            return None;
        }
        Some(Self { host, port })
    }
}

impl fmt::Display for Endpoint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.host {
            Host::Address(IpAddr::V6(address)) => write!(f, "[{address}]:{}", self.port),
            Host::Address(address) => write!(f, "{address}:{}", self.port),
            Host::Name(name) => write!(f, "{name}:{}", self.port),
        }
    }
}

fn is_host_name(text: &str) -> bool {
    let label = |label: &str| {
        (1..=63).contains(&label.len())
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
    };
    // A last label of digits only is a mistyped IPv4 address, which some resolvers read as
    // another address.
    let digits_last = text
        .rsplit('.')
        .next()
        .is_some_and(|last| last.bytes().all(|byte| byte.is_ascii_digit()));
    text.len() <= 253 && text.split('.').all(label) && !digits_last
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "AQIDBAUGBwgJCgsMDQ4PEBESExQVFhcYGRobHB0eHyA=";

    fn peer() -> PeerText {
        PeerText {
            public_key: KEY.into(),
            preshared_key: String::new().into(),
            endpoint: String::new(),
            allowed_ips: vec!["10.0.0.0/24".into()],
            keepalive: 0,
        }
    }

    #[test]
    fn endpoints_have_a_host_and_a_port() {
        for good in [
            "192.0.2.1:51820",
            "[2001:db8::1]:51820",
            "vpn.example.org:1",
            "vpn:65535",
            "a-b.c3:51820",
        ] {
            assert_eq!(Endpoint::parse(good).unwrap().to_string(), good);
        }
        let long_label = format!("{}.org:1", "a".repeat(64));
        let long_name = format!("{}org:1", "abcdefg.".repeat(32));
        for bad in [
            "",
            "vpn.example.org",
            "vpn.example.org:",
            "vpn.example.org:0",
            "vpn.example.org:65536",
            "vpn.example.org:+1",
            ":51820",
            "2001:db8::1:51820",
            "[2001:db8::1]",
            "[192.0.2.1]:1",
            "[::ffff:192.0.2.1]:1",
            "[fe80::1%eth0]:1",
            "[::]:1",
            "0.0.0.0:1",
            "224.0.0.1:1",
            "192.0.2.999:1",
            "1:1",
            "-a.org:1",
            "a-.org:1",
            "a..org:1",
            "a.org.:1",
            "a_b.org:1",
            "a b.org:1",
            "a.org\n[WireGuardPeer]:1",
            "a%n.org:1",
            "a.org:1\n",
            "é.org:1",
            &long_label,
            &long_name,
        ] {
            assert!(Endpoint::parse(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn a_vpn_has_1_to_16_peers_with_different_keys() {
        assert!(peers(&[]).is_err());
        assert!(peers(&[peer()]).is_ok());
        assert_eq!(
            peers(&[peer(), peer()]),
            Err(Error::InvalidValue("public key"))
        );
        let many: Vec<_> = (1..=17)
            .map(|n| PeerText {
                public_key: KEY.replace("AQID", &format!("A{}ID", char::from(b'A' + n))),
                ..peer()
            })
            .collect();
        assert!(peers(&many[..16]).is_ok());
        assert!(peers(&many).is_err());
    }

    #[test]
    fn a_peer_has_1_to_64_ranges() {
        let with = |count| PeerText {
            allowed_ips: vec!["10.0.0.0/24".into(); count],
            ..peer()
        };
        assert!(peers(&[with(0)]).is_err());
        assert!(peers(&[with(64)]).is_ok());
        assert!(peers(&[with(65)]).is_err());
    }

    #[test]
    fn a_bad_preshared_key_is_named_and_not_repeated() {
        let bad = PeerText {
            preshared_key: "my-secret-text".to_owned().into(),
            ..peer()
        };
        assert!(!format!("{bad:?}").contains("my-secret-text"));
        let error = peers(&[bad]).unwrap_err();
        assert_eq!(error, Error::InvalidValue("preshared key"));
        assert!(!error.to_string().contains("my-secret-text"));
    }
}
