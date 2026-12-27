//! Checking values from a caller.
//!
//! Each value is parsed to a type here, and the files are built from those types only. The
//! three kinds of value that stay text (interface name, VPN name, endpoint host) allow no
//! character that has a meaning in a systemd file.
//!
//! These checks look at the form alone, never at the system.

mod address;
mod key;
mod name;
mod peer;

pub use address::{Family, IpSettings, Mode, Subnet, dns_servers, vpn_addresses};
pub use key::{PublicKey, SecretKey, SecretText};
pub use name::{InterfaceName, VPN_PREFIX, VpnName};
pub use peer::{Endpoint, Host, Peer, PeerText, peers};

use crate::error::Error;

/// What `SetWired` saves.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wired {
    pub interface: InterfaceName,
    pub ipv4: IpSettings,
    pub ipv6: IpSettings,
    pub dns: Vec<std::net::IpAddr>,
}

impl Wired {
    pub fn new(
        interface: InterfaceName,
        ipv4: IpSettings,
        ipv6: IpSettings,
        dns: Vec<std::net::IpAddr>,
    ) -> Result<Self, Error> {
        if ipv4.mode == Mode::Off && ipv6.mode == Mode::Off {
            return Err(Error::InvalidValue("mode"));
        }
        Ok(Self {
            interface,
            ipv4,
            ipv6,
            dns,
        })
    }
}

/// What `AddWireGuard` saves.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Vpn {
    pub name: VpnName,
    pub private_key: SecretKey,
    /// 0 is automatic.
    pub listen_port: u16,
    pub addresses: Vec<Subnet>,
    pub dns: Vec<std::net::IpAddr>,
    pub peers: Vec<Peer>,
}

/// A whole number written the one plain way: no sign and no leading zero.
fn number<T: std::str::FromStr>(text: &str) -> Option<T> {
    let plain =
        text.bytes().all(|byte| byte.is_ascii_digit()) && (text == "0" || !text.starts_with('0'));
    if plain { text.parse().ok() } else { None }
}
