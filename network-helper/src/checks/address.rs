//! IP addresses, and the settings of one address family.

use std::fmt;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use super::number;
use crate::error::Error;

const MAX_ADDRESSES: usize = 8;
const MAX_DNS_SERVERS: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Family {
    V4,
    V6,
}

impl Family {
    pub fn of(address: IpAddr) -> Self {
        if address.is_ipv4() {
            Self::V4
        } else {
            Self::V6
        }
    }

    fn bits(self) -> u8 {
        match self {
            Self::V4 => 32,
            Self::V6 => 128,
        }
    }
}

/// How a family gets its addresses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Auto,
    Manual,
    Off,
}

impl Mode {
    pub fn parse(text: &str) -> Result<Self, Error> {
        match text {
            "auto" => Ok(Self::Auto),
            "manual" => Ok(Self::Manual),
            "off" => Ok(Self::Off),
            _ => Err(Error::InvalidValue("mode")),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Manual => "manual",
            Self::Off => "off",
        }
    }
}

/// An address with its prefix length, such as `192.0.2.5/24`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Subnet {
    pub address: IpAddr,
    pub prefix: u8,
}

impl Subnet {
    /// An address for an interface.
    pub fn parse(text: &str) -> Result<Self, Error> {
        parse_subnet(text)
            .filter(|subnet| subnet.prefix > 0 && is_host(subnet.address))
            .ok_or(Error::InvalidValue("addresses"))
    }

    /// A range of addresses that a VPN peer may use. The bits after the prefix are cleared.
    pub fn parse_range(text: &str) -> Result<Self, Error> {
        parse_subnet(text)
            .map(|subnet| Self {
                address: subnet.first_address(),
                prefix: subnet.prefix,
            })
            .ok_or(Error::InvalidValue("allowed IPs"))
    }

    pub fn family(&self) -> Family {
        Family::of(self.address)
    }

    fn contains(&self, address: IpAddr) -> bool {
        Family::of(address) == self.family()
            && Self {
                address,
                prefix: self.prefix,
            }
            .first_address()
                == self.first_address()
    }

    fn first_address(&self) -> IpAddr {
        match self.address {
            IpAddr::V4(address) => {
                let mask = u32::MAX
                    .checked_shl(32 - u32::from(self.prefix))
                    .unwrap_or(0);
                Ipv4Addr::from_bits(address.to_bits() & mask).into()
            }
            IpAddr::V6(address) => {
                let mask = u128::MAX
                    .checked_shl(128 - u32::from(self.prefix))
                    .unwrap_or(0);
                Ipv6Addr::from_bits(address.to_bits() & mask).into()
            }
        }
    }
}

impl fmt::Display for Subnet {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.address, self.prefix)
    }
}

/// The settings of one address family. Only `manual` has addresses and a gateway.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IpSettings {
    pub mode: Mode,
    pub addresses: Vec<Subnet>,
    pub gateway: Option<IpAddr>,
}

impl IpSettings {
    /// `gateway` is empty for none.
    pub fn parse(
        family: Family,
        mode: &str,
        addresses: &[impl AsRef<str>],
        gateway: &str,
    ) -> Result<Self, Error> {
        let mode = Mode::parse(mode)?;
        if (mode == Mode::Manual) == addresses.is_empty() || addresses.len() > MAX_ADDRESSES {
            return Err(Error::InvalidValue("addresses"));
        }
        let addresses = addresses
            .iter()
            .map(|text| Subnet::parse(text.as_ref()))
            .collect::<Result<Vec<_>, _>>()?;
        if addresses.iter().any(|subnet| subnet.family() != family) {
            return Err(Error::InvalidValue("addresses"));
        }
        let gateway = if gateway.is_empty() {
            None
        } else {
            let reachable = |address: &IpAddr| {
                addresses.iter().any(|subnet| subnet.contains(*address))
                    || (mode == Mode::Manual && family == Family::V6 && is_link_local(*address))
            };
            Some(
                parse_ip(gateway)
                    .filter(|address| Family::of(*address) == family)
                    .filter(|address| is_host(*address))
                    .filter(reachable)
                    .ok_or(Error::InvalidValue("gateway"))?,
            )
        };
        Ok(Self {
            mode,
            addresses,
            gateway,
        })
    }
}

/// The addresses of a VPN: at least one, and at most eight for each family.
pub fn vpn_addresses(texts: &[impl AsRef<str>]) -> Result<Vec<Subnet>, Error> {
    if texts.is_empty() || texts.len() > 2 * MAX_ADDRESSES {
        return Err(Error::InvalidValue("addresses"));
    }
    let addresses = texts
        .iter()
        .map(|text| Subnet::parse(text.as_ref()))
        .collect::<Result<Vec<_>, _>>()?;
    for family in [Family::V4, Family::V6] {
        let count = addresses
            .iter()
            .filter(|subnet| subnet.family() == family)
            .count();
        if count > MAX_ADDRESSES {
            return Err(Error::InvalidValue("addresses"));
        }
    }
    Ok(addresses)
}

pub fn dns_servers(texts: &[impl AsRef<str>]) -> Result<Vec<IpAddr>, Error> {
    if texts.len() > MAX_DNS_SERVERS {
        return Err(Error::InvalidValue("DNS servers"));
    }
    texts
        .iter()
        .map(|text| {
            parse_ip(text.as_ref())
                .filter(|address| !is_reserved(*address))
                .ok_or(Error::InvalidValue("DNS servers"))
        })
        .collect()
}

/// An IP address. An IPv4 address inside an IPv6 one is refused: it would pass the rules for
/// IPv6 and could still mean, for example, `127.0.0.1`.
pub(super) fn parse_ip(text: &str) -> Option<IpAddr> {
    let address = text.parse().ok()?;
    match address {
        IpAddr::V6(v6) if v6.to_ipv4_mapped().is_some() => None,
        _ => Some(address),
    }
}

/// Whether no single computer can have this address.
pub(super) fn is_reserved(address: IpAddr) -> bool {
    address.is_multicast() || address.is_unspecified() || address == IpAddr::V4(Ipv4Addr::BROADCAST)
}

fn is_host(address: IpAddr) -> bool {
    !is_reserved(address) && !address.is_loopback()
}

fn is_link_local(address: IpAddr) -> bool {
    matches!(address, IpAddr::V6(v6) if v6.is_unicast_link_local())
}

fn parse_subnet(text: &str) -> Option<Subnet> {
    let (address, prefix) = text.split_once('/')?;
    let address = parse_ip(address)?;
    let prefix = number(prefix)?;
    (prefix <= Family::of(address).bits()).then_some(Subnet { address, prefix })
}

#[cfg(test)]
mod tests {
    use super::*;

    const NONE: [&str; 0] = [];

    #[test]
    fn modes_are_three_exact_words() {
        for mode in ["auto", "manual", "off"] {
            assert_eq!(Mode::parse(mode).unwrap().as_str(), mode);
        }
        for bad in ["", "Auto", "auto ", "yes", "off\n"] {
            assert!(Mode::parse(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn interface_addresses_follow_the_rule() {
        assert_eq!(
            Subnet::parse("192.0.2.5/24").unwrap().to_string(),
            "192.0.2.5/24"
        );
        // Written in the usual short form, whatever the caller wrote.
        assert_eq!(
            Subnet::parse("2001:DB8:0:0::5/64").unwrap().to_string(),
            "2001:db8::5/64"
        );
        for bad in [
            "",
            "192.0.2.5",
            "192.0.2.5/",
            "192.0.2.5/0",
            "192.0.2.5/33",
            "192.0.2.5/+24",
            "192.0.2.5/024",
            "192.0.2.5/24/24",
            "192.0.2.05/24",
            "2001:db8::5/129",
            // networkd reads this as "pick a free subnet".
            "0.0.0.0/24",
            "::/64",
            "127.0.0.1/8",
            "::1/128",
            "224.0.0.1/24",
            "ff02::1/64",
            "255.255.255.255/32",
            "::ffff:127.0.0.1/128",
            "fe80::1%eth0/64",
            "192.0.2.5/24\nGateway=192.0.2.1",
            " 192.0.2.5/24",
            "192.0.2.5/24 ",
        ] {
            assert!(Subnet::parse(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn ranges_lose_the_bits_after_the_prefix() {
        for (text, expected) in [
            ("10.1.2.3/8", "10.0.0.0/8"),
            ("10.1.2.3/32", "10.1.2.3/32"),
            ("1.2.3.4/0", "0.0.0.0/0"),
            ("fd00:1:2::9/48", "fd00:1:2::/48"),
            ("2001:db8::1/0", "::/0"),
            ("2001:db8::1/128", "2001:db8::1/128"),
        ] {
            assert_eq!(Subnet::parse_range(text).unwrap().to_string(), expected);
        }
        for bad in ["", "10.0.0.0", "10.0.0.0/33", "x/8", "10.0.0.0/8\n"] {
            assert!(Subnet::parse_range(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn only_manual_has_addresses_and_a_gateway() {
        let address = ["192.0.2.5/24"];
        assert!(IpSettings::parse(Family::V4, "manual", &address, "192.0.2.1").is_ok());
        assert!(IpSettings::parse(Family::V4, "manual", &address, "").is_ok());
        assert!(IpSettings::parse(Family::V4, "auto", &NONE, "").is_ok());
        assert!(IpSettings::parse(Family::V4, "off", &NONE, "").is_ok());

        assert!(IpSettings::parse(Family::V4, "manual", &NONE, "").is_err());
        for mode in ["auto", "off"] {
            assert!(IpSettings::parse(Family::V4, mode, &address, "").is_err());
            assert!(IpSettings::parse(Family::V4, mode, &NONE, "192.0.2.1").is_err());
            assert!(IpSettings::parse(Family::V6, mode, &NONE, "fe80::1").is_err());
        }
    }

    #[test]
    fn addresses_belong_to_the_right_family_and_are_at_most_eight() {
        assert!(IpSettings::parse(Family::V6, "manual", &["192.0.2.5/24"], "").is_err());
        assert!(IpSettings::parse(Family::V4, "manual", &["2001:db8::5/64"], "").is_err());
        let many: Vec<_> = (1..=9).map(|n| format!("192.0.2.{n}/24")).collect();
        assert!(IpSettings::parse(Family::V4, "manual", &many[..8], "").is_ok());
        assert!(IpSettings::parse(Family::V4, "manual", &many, "").is_err());
    }

    #[test]
    fn a_gateway_is_in_one_of_the_subnets_or_link_local() {
        let gateway = |family, address: &str, gateway: &str| {
            IpSettings::parse(family, "manual", &["10.0.0.5/8", address][1..], gateway).is_ok()
        };
        assert!(gateway(Family::V4, "192.0.2.5/24", "192.0.2.254"));
        assert!(!gateway(Family::V4, "192.0.2.5/24", "192.0.3.1"));
        assert!(!gateway(Family::V4, "192.0.2.5/24", "2001:db8::1"));
        assert!(!gateway(Family::V4, "192.0.2.5/24", "169.254.0.1"));
        // Inside this very wide subnet, but not a computer.
        assert!(!gateway(Family::V4, "10.0.0.5/1", "0.0.0.0"));
        assert!(!gateway(Family::V4, "10.0.0.5/1", "127.0.0.1"));
        assert!(gateway(Family::V6, "2001:db8::5/64", "2001:db8::1"));
        assert!(gateway(Family::V6, "2001:db8::5/64", "fe80::1"));
        assert!(!gateway(Family::V6, "2001:db8::5/64", "2001:db9::1"));
        for bad in ["_dhcp4", "192.0.2.1\n[Route]", "192.0.2.1 "] {
            assert!(!gateway(Family::V4, "192.0.2.5/24", bad), "{bad:?}");
        }
    }

    #[test]
    fn dns_servers_are_plain_addresses() {
        assert_eq!(dns_servers(&["192.0.2.1", "2001:db8::1"]).unwrap().len(), 2);
        // A resolver on this computer is a normal choice.
        assert!(dns_servers(&["127.0.0.1"]).is_ok());
        for bad in [
            "",
            "192.0.2.1:53",
            "192.0.2.1#dns.example",
            "192.0.2.1%eth0",
            "dns.example",
            "0.0.0.0",
            "::",
            "224.0.0.1",
            "192.0.2.1\nDomains=~.",
        ] {
            assert!(dns_servers(&[bad]).is_err(), "{bad:?}");
        }
        assert!(dns_servers(&["192.0.2.1"; 8]).is_ok());
        assert!(dns_servers(&["192.0.2.1"; 9]).is_err());
    }

    #[test]
    fn a_vpn_has_one_to_eight_addresses_of_each_family() {
        assert!(vpn_addresses(&NONE).is_err());
        let mut texts = vec!["10.0.0.2/32"; 8];
        texts.extend(["fd00::2/128"; 8]);
        assert!(vpn_addresses(&texts).is_ok());
        assert!(vpn_addresses(&["10.0.0.2/32"; 9]).is_err());
        assert!(vpn_addresses(&["fd00::2/128"; 9]).is_err());
    }
}
