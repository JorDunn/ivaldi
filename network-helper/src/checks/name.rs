//! Names that become part of a file name.

use crate::error::Error;

/// Every WireGuard interface of Midgard starts with this.
pub const VPN_PREFIX: &str = "mwg-";

/// A network interface's name.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct InterfaceName(String);

impl InterfaceName {
    pub fn parse(text: &str) -> Result<Self, Error> {
        let valid = (1..=15).contains(&text.len())
            && text.starts_with(|first: char| first.is_ascii_alphanumeric())
            && text
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
            && !text.bytes().all(|byte| byte.is_ascii_digit())
            && text != "all"
            && text != "default";
        if valid {
            Ok(Self(text.to_owned()))
        } else {
            Err(Error::InvalidValue("interface"))
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// A VPN's name, as the user sees it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct VpnName(String);

impl VpnName {
    pub fn parse(text: &str) -> Result<Self, Error> {
        let valid = (1..=11).contains(&text.len())
            && !text.starts_with('-')
            && text
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-');
        if valid {
            Ok(Self(text.to_owned()))
        } else {
            Err(Error::InvalidValue("name"))
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The VPN's interface, such as `mwg-home`.
    pub fn interface(&self) -> String {
        format!("{VPN_PREFIX}{}", self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Text that would change a file or a path if it got through.
    const HOSTILE: [&str; 20] = [
        "",
        ".",
        "..",
        "../x",
        "a/b",
        "/etc",
        "a b",
        "a\nb",
        "a\n[Match]",
        "a\r",
        "a\0",
        "a\\",
        "a=b",
        "a#b",
        "a;b",
        "a%i",
        "a*",
        "a?",
        "\"a\"",
        "é",
    ];

    #[test]
    fn interface_names_follow_the_rule() {
        for good in [
            "eth0",
            "enp1s0f0",
            "wlan0",
            "a",
            "br.10",
            "a_b-c",
            "0a",
            "abcdefghijklmno",
        ] {
            assert_eq!(InterfaceName::parse(good).unwrap().as_str(), good);
        }
        for bad in [
            "-a",
            ".a",
            "_a",
            "123",
            "all",
            "default",
            "abcdefghijklmnop",
        ] {
            assert!(InterfaceName::parse(bad).is_err(), "{bad:?}");
        }
        for bad in HOSTILE {
            assert!(InterfaceName::parse(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn vpn_names_follow_the_rule_and_fit_in_an_interface_name() {
        for good in ["home", "a", "0", "my-vpn", "abcdefghijk"] {
            let name = VpnName::parse(good).unwrap();
            assert_eq!(name.as_str(), good);
            assert!(name.interface().len() <= 15);
        }
        for bad in ["-a", "Home", "a_b", "a.b", "abcdefghijkl"] {
            assert!(VpnName::parse(bad).is_err(), "{bad:?}");
        }
        for bad in HOSTILE {
            assert!(VpnName::parse(bad).is_err(), "{bad:?}");
        }
    }
}
