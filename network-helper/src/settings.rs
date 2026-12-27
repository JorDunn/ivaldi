//! From checked values to the documents of the files, and back again for `List`.

use std::net::IpAddr;

use crate::checks::{
    Endpoint, Family, InterfaceName, IpSettings, Mode, Peer, PublicKey, Subnet, Vpn, Wired,
    dns_servers, vpn_addresses,
};
use crate::text::{Document, ReadSection};

/// Marks the packets of a tunnel that takes all traffic, so that they do not go into the
/// tunnel themselves. The table with the tunnel's routes has the same number. "MW" in ASCII.
const TUNNEL_NUMBER: &str = "19799";

/// The rules come just before the kernel's rule for the main table, 32766.
const MAIN_TABLE_PRIORITY: &str = "32764";
const TUNNEL_TABLE_PRIORITY: &str = "32765";

/// `50-midgard-wired-<interface>.network`
pub fn wired_document(wired: &Wired) -> Document {
    let mut document = Document::default();
    document.section("Match");
    document.entry("Name", wired.interface.as_str());

    document.section("Network");
    let dhcp = match (wired.ipv4.mode, wired.ipv6.mode) {
        (Mode::Auto, Mode::Auto) => "yes",
        (Mode::Auto, _) => "ipv4",
        (_, Mode::Auto) => "ipv6",
        _ => "no",
    };
    document.entry("DHCP", dhcp);
    if wired.ipv6.mode == Mode::Off {
        document.entry("LinkLocalAddressing", "no");
    }
    let advertisements = if wired.ipv6.mode == Mode::Auto {
        "yes"
    } else {
        "no"
    };
    document.entry("IPv6AcceptRA", advertisements);
    for settings in [&wired.ipv4, &wired.ipv6] {
        for address in &settings.addresses {
            document.entry("Address", address.to_string());
        }
        if let Some(gateway) = settings.gateway {
            document.entry("Gateway", gateway.to_string());
        }
    }
    add_dns(&mut document, &wired.dns);

    // With DNS servers of the user's own, only those are used.
    if !wired.dns.is_empty() {
        for source in ["DHCPv4", "DHCPv6", "IPv6AcceptRA"] {
            document.section(source);
            document.entry("UseDNS", "no");
        }
    }
    document
}

/// `05-midgard-hotspot.network`
pub fn hotspot_document(interface: &InterfaceName) -> Document {
    let mut document = Document::default();
    document.section("Match");
    document.entry("Name", interface.as_str());
    document.entry("WLANInterfaceType", "ap");
    document.section("Network");
    // networkd reads this as "pick a free private subnet".
    document.entry("Address", "0.0.0.0/24");
    document.entry("DHCPServer", "yes");
    document.entry("IPMasquerade", "ipv4");
    document
}

/// `50-midgard-wg-<name>.netdev`, which holds the keys.
pub fn vpn_netdev_document(vpn: &Vpn) -> Document {
    let mut document = Document::default();
    document.section("NetDev");
    document.entry("Name", vpn.name.interface());
    document.entry("Kind", "wireguard");

    document.section("WireGuard");
    document.entry("PrivateKey", vpn.private_key.encode().as_str());
    if vpn.listen_port != 0 {
        document.entry("ListenPort", vpn.listen_port.to_string());
    }
    if takes_all_traffic(&vpn.peers) {
        document.entry("FirewallMark", TUNNEL_NUMBER);
        document.entry("RouteTable", TUNNEL_NUMBER);
    } else {
        document.entry("RouteTable", "main");
    }

    for peer in &vpn.peers {
        document.section("WireGuardPeer");
        document.entry("PublicKey", peer.public_key.encode());
        if let Some(key) = &peer.preshared_key {
            document.entry("PresharedKey", key.encode().as_str());
        }
        if let Some(endpoint) = &peer.endpoint {
            document.entry("Endpoint", endpoint.to_string());
        }
        for range in &peer.allowed_ips {
            document.entry("AllowedIPs", range.to_string());
        }
        if peer.keepalive != 0 {
            document.entry("PersistentKeepalive", peer.keepalive.to_string());
        }
    }
    document
}

/// `50-midgard-wg-<name>.network`
pub fn vpn_network_document(vpn: &Vpn) -> Document {
    let mut document = Document::default();
    document.section("Match");
    document.entry("Name", vpn.name.interface());
    document.section("Network");
    for address in &vpn.addresses {
        document.entry("Address", address.to_string());
    }
    add_dns(&mut document, &vpn.dns);
    if !takes_all_traffic(&vpn.peers) {
        return document;
    }
    if !vpn.dns.is_empty() {
        document.entry("Domains", "~.");
    }
    // All of the tunnel's routes are in its own table, so each family it has routes for
    // needs the rules, also one whose ranges are narrow.
    for (family, name) in [(Family::V4, "ipv4"), (Family::V6, "ipv6")] {
        let mut ranges = vpn.peers.iter().flat_map(|peer| &peer.allowed_ips);
        if !ranges.any(|range| range.family() == family) {
            continue;
        }
        // First the main table without its default route, such as the local network.
        document.section("RoutingPolicyRule");
        document.entry("Family", name);
        document.entry("Table", "main");
        document.entry("SuppressPrefixLength", "0");
        document.entry("Priority", MAIN_TABLE_PRIORITY);
        // Then the tunnel, for everything but its own packets.
        document.section("RoutingPolicyRule");
        document.entry("Family", name);
        document.entry("FirewallMark", TUNNEL_NUMBER);
        document.entry("InvertRule", "yes");
        document.entry("Table", TUNNEL_NUMBER);
        document.entry("Priority", TUNNEL_TABLE_PRIORITY);
    }
    document
}

fn add_dns(document: &mut Document, servers: &[IpAddr]) {
    for server in servers {
        document.entry("DNS", server.to_string());
    }
}

/// Whether a VPN takes all traffic of a family: a range wider than `/8` for IPv4 or `/7` for
/// IPv6. `fc00::/7`, the whole private IPv6 range, does not count.
pub fn takes_all_traffic(peers: &[Peer]) -> bool {
    peers.iter().flat_map(|peer| &peer.allowed_ips).any(is_wide)
}

fn is_wide(range: &Subnet) -> bool {
    match range.family() {
        Family::V4 => range.prefix < 8,
        Family::V6 => range.prefix < 7,
    }
}

/// Whether a `.netdev` file is one that takes all traffic. It also gives an answer for a file
/// that was edited by hand.
pub fn netdev_takes_all_traffic(body: &str) -> bool {
    body.lines()
        .any(|line| line.trim_start().starts_with("FirewallMark"))
}

/// Reads back what [`wired_document`] wrote.
pub fn read_wired(sections: &[ReadSection<'_>]) -> Option<Wired> {
    let interface = find(sections, "Match")?.first("Name")?;
    let network = find(sections, "Network")?;
    let dhcp = network.first("DHCP")?;
    let split = |family| {
        let of = move |text: &&str| {
            let address = text.split('/').next().unwrap_or_default();
            address.parse().is_ok_and(|ip| Family::of(ip) == family)
        };
        let addresses: Vec<_> = network.all("Address").filter(of).collect();
        let gateway = network.all("Gateway").find(of).unwrap_or_default();
        (addresses, gateway)
    };
    let read = |family, auto: &str| {
        let (addresses, gateway) = split(family);
        let mode = if dhcp == "yes" || dhcp == auto {
            "auto"
        } else if addresses.is_empty() {
            "off"
        } else {
            "manual"
        };
        IpSettings::parse(family, mode, &addresses, gateway).ok()
    };
    Wired::new(
        InterfaceName::parse(interface).ok()?,
        read(Family::V4, "ipv4")?,
        read(Family::V6, "ipv6")?,
        dns_servers(&network.all("DNS").collect::<Vec<_>>()).ok()?,
    )
    .ok()
}

/// Reads back the interface that [`hotspot_document`] wrote.
pub fn read_hotspot(sections: &[ReadSection<'_>]) -> Option<InterfaceName> {
    InterfaceName::parse(find(sections, "Match")?.first("Name")?).ok()
}

/// The addresses and DNS servers that [`vpn_network_document`] wrote.
pub fn read_vpn_network(sections: &[ReadSection<'_>]) -> Option<(Vec<Subnet>, Vec<IpAddr>)> {
    let network = find(sections, "Network")?;
    Some((
        vpn_addresses(&network.all("Address").collect::<Vec<_>>()).ok()?,
        dns_servers(&network.all("DNS").collect::<Vec<_>>()).ok()?,
    ))
}

/// A peer without its secret, as `List` shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShownPeer {
    pub public_key: PublicKey,
    pub endpoint: Option<Endpoint>,
    pub allowed_ips: Vec<Subnet>,
    pub keepalive: u16,
    pub has_preshared_key: bool,
}

/// The peers that [`vpn_netdev_document`] wrote. It takes no copy of a secret key.
pub fn read_vpn_peers(sections: &[ReadSection<'_>]) -> Option<Vec<ShownPeer>> {
    sections
        .iter()
        .filter(|section| section.name == "WireGuardPeer")
        .map(|section| {
            let endpoint = match section.first("Endpoint") {
                Some(text) => Some(Endpoint::parse(text).ok()?),
                None => None,
            };
            let keepalive = match section.first("PersistentKeepalive") {
                Some(text) => text.parse().ok()?,
                None => 0,
            };
            Some(ShownPeer {
                public_key: PublicKey::parse(section.first("PublicKey")?).ok()?,
                endpoint,
                allowed_ips: section
                    .all("AllowedIPs")
                    .map(|text| Subnet::parse_range(text).ok())
                    .collect::<Option<_>>()?,
                keepalive,
                has_preshared_key: section.first("PresharedKey").is_some(),
            })
        })
        .collect()
}

fn find<'a, 'b>(sections: &'b [ReadSection<'a>], name: &str) -> Option<&'b ReadSection<'a>> {
    sections.iter().find(|section| section.name == name)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::checks::{PeerText, SecretKey, VpnName, peers};
    use crate::text::parse;

    pub const KEY: &str = "AQIDBAUGBwgJCgsMDQ4PEBESExQVFhcYGRobHB0eHyA=";
    pub const PSK: &str = "/wIDBAUGBwgJCgsMDQ4PEBESExQVFhcYGRobHB0eHyA=";
    pub const PEER_KEY: &str = "7gIDBAUGBwgJCgsMDQ4PEBESExQVFhcYGRobHB0eHyA=";

    /// The text after the mark.
    fn body(document: &Document) -> String {
        let text = document.render().unwrap();
        text.split_once('\n').unwrap().1.to_owned()
    }

    pub fn wired(ipv4: (&str, &[&str], &str), ipv6: (&str, &[&str], &str), dns: &[&str]) -> Wired {
        Wired::new(
            InterfaceName::parse("eth0").unwrap(),
            IpSettings::parse(Family::V4, ipv4.0, ipv4.1, ipv4.2).unwrap(),
            IpSettings::parse(Family::V6, ipv6.0, ipv6.1, ipv6.2).unwrap(),
            dns_servers(dns).unwrap(),
        )
        .unwrap()
    }

    pub fn vpn(name: &str, allowed_ips: &[&str], dns: &[&str]) -> Vpn {
        Vpn {
            name: VpnName::parse(name).unwrap(),
            private_key: SecretKey::parse(KEY, "private key").unwrap(),
            listen_port: 51820,
            addresses: vpn_addresses(&["10.9.0.2/32"]).unwrap(),
            dns: dns_servers(dns).unwrap(),
            peers: peers(&[PeerText {
                public_key: PEER_KEY.into(),
                preshared_key: PSK.to_owned().into(),
                endpoint: "vpn.example.org:51820".into(),
                allowed_ips: allowed_ips.iter().map(|&ip| ip.into()).collect(),
                keepalive: 25,
            }])
            .unwrap(),
        }
    }

    const AUTO: (&str, &[&str], &str) = ("auto", &[], "");
    const OFF: (&str, &[&str], &str) = ("off", &[], "");

    #[test]
    fn automatic_addresses_for_both_families() {
        assert_eq!(
            body(&wired_document(&wired(AUTO, AUTO, &[]))),
            "\n[Match]\nName=eth0\n\n[Network]\nDHCP=yes\nIPv6AcceptRA=yes\n"
        );
    }

    #[test]
    fn fixed_addresses_with_own_dns_servers() {
        let settings = wired(
            ("manual", &["192.0.2.5/24", "10.0.0.5/8"], "192.0.2.1"),
            ("manual", &["2001:db8::5/64"], "fe80::1"),
            &["192.0.2.53", "2001:db8::53"],
        );
        assert_eq!(
            body(&wired_document(&settings)),
            "\n[Match]\nName=eth0\n\n[Network]\nDHCP=no\nIPv6AcceptRA=no\n\
             Address=192.0.2.5/24\nAddress=10.0.0.5/8\nGateway=192.0.2.1\n\
             Address=2001:db8::5/64\nGateway=fe80::1\nDNS=192.0.2.53\nDNS=2001:db8::53\n\
             \n[DHCPv4]\nUseDNS=no\n\n[DHCPv6]\nUseDNS=no\n\n[IPv6AcceptRA]\nUseDNS=no\n"
        );
    }

    #[test]
    fn a_family_that_is_off_has_no_address_at_all() {
        assert_eq!(
            body(&wired_document(&wired(AUTO, OFF, &[]))),
            "\n[Match]\nName=eth0\n\n[Network]\nDHCP=ipv4\nLinkLocalAddressing=no\nIPv6AcceptRA=no\n"
        );
        assert_eq!(
            body(&wired_document(&wired(OFF, AUTO, &[]))),
            "\n[Match]\nName=eth0\n\n[Network]\nDHCP=ipv6\nIPv6AcceptRA=yes\n"
        );
    }

    #[test]
    fn wired_settings_read_back_the_same() {
        let manual4: (&str, &[&str], &str) = ("manual", &["192.0.2.5/24"], "192.0.2.1");
        let manual6: (&str, &[&str], &str) = ("manual", &["2001:db8::5/64"], "");
        for settings in [
            wired(AUTO, AUTO, &[]),
            wired(AUTO, OFF, &["192.0.2.53"]),
            wired(OFF, AUTO, &[]),
            wired(manual4, AUTO, &[]),
            wired(AUTO, manual6, &[]),
            wired(manual4, manual6, &["2001:db8::53"]),
            wired(manual4, OFF, &[]),
        ] {
            let body = body(&wired_document(&settings));
            assert_eq!(read_wired(&parse(&body).unwrap()), Some(settings));
        }
    }

    #[test]
    fn a_hotspot_shares_the_connection_in_access_point_mode_only() {
        let interface = InterfaceName::parse("wlan0").unwrap();
        let body = body(&hotspot_document(&interface));
        assert_eq!(
            body,
            "\n[Match]\nName=wlan0\nWLANInterfaceType=ap\n\n[Network]\nAddress=0.0.0.0/24\n\
             DHCPServer=yes\nIPMasquerade=ipv4\n"
        );
        assert_eq!(read_hotspot(&parse(&body).unwrap()), Some(interface));
    }

    #[test]
    fn a_vpn_for_some_ranges_uses_the_main_table() {
        let vpn = vpn("home", &["10.9.0.0/24", "fd00::/64"], &["10.9.0.1"]);
        assert_eq!(
            body(&vpn_netdev_document(&vpn)),
            format!(
                "\n[NetDev]\nName=mwg-home\nKind=wireguard\n\n[WireGuard]\nPrivateKey={KEY}\n\
                 ListenPort=51820\nRouteTable=main\n\n[WireGuardPeer]\nPublicKey={PEER_KEY}\n\
                 PresharedKey={PSK}\nEndpoint=vpn.example.org:51820\nAllowedIPs=10.9.0.0/24\n\
                 AllowedIPs=fd00::/64\nPersistentKeepalive=25\n"
            )
        );
        assert_eq!(
            body(&vpn_network_document(&vpn)),
            "\n[Match]\nName=mwg-home\n\n[Network]\nAddress=10.9.0.2/32\nDNS=10.9.0.1\n"
        );
    }

    #[test]
    fn a_vpn_for_all_traffic_has_its_own_table_and_rules() {
        let vpn = vpn("home", &["0.0.0.0/0"], &["10.9.0.1"]);
        let netdev = body(&vpn_netdev_document(&vpn));
        assert!(netdev.contains("\nFirewallMark=19799\nRouteTable=19799\n"));
        assert!(netdev_takes_all_traffic(&netdev));
        assert_eq!(
            body(&vpn_network_document(&vpn)),
            "\n[Match]\nName=mwg-home\n\n[Network]\nAddress=10.9.0.2/32\nDNS=10.9.0.1\n\
             Domains=~.\n\
             \n[RoutingPolicyRule]\nFamily=ipv4\nTable=main\nSuppressPrefixLength=0\n\
             Priority=32764\n\
             \n[RoutingPolicyRule]\nFamily=ipv4\nFirewallMark=19799\nInvertRule=yes\n\
             Table=19799\nPriority=32765\n"
        );
    }

    #[test]
    fn a_narrow_range_beside_a_wide_one_has_rules_for_its_own_family() {
        let vpn = vpn("home", &["::/0", "10.9.0.0/24"], &[]);
        let text = body(&vpn_network_document(&vpn));
        assert_eq!(text.matches("Family=ipv4").count(), 2);
        assert_eq!(text.matches("Family=ipv6").count(), 2);
        assert!(!text.contains("Domains"));
    }

    #[test]
    fn all_traffic_starts_just_above_the_private_ranges() {
        for (range, wide) in [
            ("0.0.0.0/0", true),
            ("128.0.0.0/7", true),
            ("10.0.0.0/8", false),
            ("::/0", true),
            ("8000::/6", true),
            ("fc00::/7", false),
        ] {
            let vpn = vpn("home", &[range], &[]);
            assert_eq!(takes_all_traffic(&vpn.peers), wide, "{range}");
            let netdev = body(&vpn_netdev_document(&vpn));
            assert_eq!(netdev_takes_all_traffic(&netdev), wide, "{range}");
        }
    }

    #[test]
    fn a_vpn_reads_back_without_its_secrets() {
        let vpn = vpn("home", &["10.9.0.0/24"], &["10.9.0.1"]);
        let network = body(&vpn_network_document(&vpn));
        assert_eq!(
            read_vpn_network(&parse(&network).unwrap()),
            Some((vpn.addresses.clone(), vpn.dns.clone()))
        );
        let netdev = body(&vpn_netdev_document(&vpn));
        let shown = read_vpn_peers(&parse(&netdev).unwrap()).unwrap();
        let peer = &vpn.peers[0];
        assert_eq!(
            shown,
            [ShownPeer {
                public_key: peer.public_key.clone(),
                endpoint: peer.endpoint.clone(),
                allowed_ips: peer.allowed_ips.clone(),
                keepalive: 25,
                has_preshared_key: true,
            }]
        );
    }

    #[test]
    fn automatic_port_and_no_keepalive_have_no_line() {
        let mut vpn = vpn("home", &["10.9.0.0/24"], &[]);
        vpn.listen_port = 0;
        vpn.peers[0].keepalive = 0;
        vpn.peers[0].preshared_key = None;
        vpn.peers[0].endpoint = None;
        let netdev = body(&vpn_netdev_document(&vpn));
        for key in [
            "ListenPort",
            "PersistentKeepalive",
            "PresharedKey",
            "Endpoint",
        ] {
            assert!(!netdev.contains(key), "{key}");
        }
        let shown = read_vpn_peers(&parse(&netdev).unwrap()).unwrap();
        assert!(!shown[0].has_preshared_key);
        assert_eq!(shown[0].endpoint, None);
    }
}
