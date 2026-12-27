//! What the helper asks of systemd-networkd.

use std::fmt;
use std::future::Future;

use serde::Deserialize;
use zbus::Connection;
use zbus::proxy::{CacheProperties, MethodFlags};

/// networkd, or a stand-in for it in tests.
pub trait Networkd: Send + Sync {
    /// Whether networkd runs. It is never started.
    fn is_running(&self) -> impl Future<Output = bool> + Send;

    /// Reads all files again.
    fn reload(&self) -> impl Future<Output = Result<(), NetworkdError>> + Send;

    /// The interface that has this name or alternative name.
    fn link(&self, name: &str) -> impl Future<Output = Result<Option<Link>, NetworkdError>> + Send;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NetworkdError {
    /// It reads the files for someone else. Trying again helps.
    AlreadyReloading,
    Failed,
}

/// The part of networkd's description of an interface that the helper uses.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct Link {
    pub index: i32,
    pub name: String,
    /// `ether`, `wlan`, `wireguard` and so on.
    #[serde(rename = "Type")]
    pub link_type: String,
    /// Set for a virtual device, such as `bridge`.
    pub kind: Option<String>,
    /// The `.network` file that networkd uses for it.
    pub network_file: Option<String>,
    /// The `.netdev` file that made it.
    #[serde(rename = "NetDevFile")]
    pub netdev_file: Option<String>,
    #[serde(rename = "AdministrativeState")]
    pub state: String,
    #[serde(rename = "CarrierState")]
    pub carrier: String,
}

impl Link {
    pub fn from_json(text: &str) -> Result<Self, NetworkdError> {
        serde_json::from_str(text).map_err(|error| failed("DescribeLink", &error))
    }

    /// Whether networkd has carried out the interface's file.
    pub fn is_configured(&self) -> bool {
        self.state == "configured"
    }

    pub fn is_configuring(&self) -> bool {
        self.state == "configuring"
    }

    pub fn has_cable(&self) -> bool {
        !matches!(self.carrier.as_str(), "off" | "no-carrier")
    }
}

/// networkd on the bus.
pub struct NetworkdOnBus {
    connection: Connection,
}

const NAME: &str = "org.freedesktop.network1";
const PATH: &str = "/org/freedesktop/network1";
const MANAGER: &str = "org.freedesktop.network1.Manager";

impl NetworkdOnBus {
    pub fn new(connection: Connection) -> Self {
        Self { connection }
    }

    async fn call<A, R>(&self, method: &str, arguments: &A) -> zbus::Result<R>
    where
        A: serde::Serialize + zbus::zvariant::DynamicType + Sync,
        R: for<'d> zbus::zvariant::DynamicDeserialize<'d>,
    {
        let proxy = zbus::proxy::Builder::<zbus::Proxy<'_>>::new(&self.connection)
            .destination(NAME)?
            .path(PATH)?
            .interface(MANAGER)?
            .cache_properties(CacheProperties::No)
            .build()
            .await?;
        // On a system that does not use networkd, a call must not start it.
        proxy
            .call_with_flags(method, MethodFlags::NoAutoStart.into(), arguments)
            .await?
            .ok_or(zbus::Error::InvalidReply)
    }
}

impl Networkd for NetworkdOnBus {
    async fn is_running(&self) -> bool {
        let Ok(bus) = zbus::fdo::DBusProxy::new(&self.connection).await else {
            return false;
        };
        let Ok(name) = zbus::names::BusName::try_from(NAME) else {
            return false;
        };
        bus.name_has_owner(name).await.unwrap_or(false)
    }

    async fn reload(&self) -> Result<(), NetworkdError> {
        self.call("Reload", &())
            .await
            .map_err(|error| match error_name(&error) {
                Some("org.freedesktop.network1.AlreadyReloading") => {
                    NetworkdError::AlreadyReloading
                }
                _ => failed("Reload", &error),
            })
    }

    async fn link(&self, name: &str) -> Result<Option<Link>, NetworkdError> {
        // networkd uses resolved's name for this error.
        let missing = |error: &zbus::Error| {
            error_name(error).is_some_and(|name| name.ends_with(".NoSuchLink"))
        };
        let found: zbus::Result<(i32, zbus::zvariant::OwnedObjectPath)> =
            self.call("GetLinkByName", &(name,)).await;
        let index = match found {
            Ok((index, _)) => index,
            Err(error) if missing(&error) => return Ok(None),
            Err(error) => return Err(failed("GetLinkByName", &error)),
        };
        let described: zbus::Result<String> = self.call("DescribeLink", &(index,)).await;
        match described {
            Ok(text) => Link::from_json(&text).map(Some),
            // It went away between the two calls.
            Err(error) if missing(&error) => Ok(None),
            Err(error) => Err(failed("DescribeLink", &error)),
        }
    }
}

fn error_name(error: &zbus::Error) -> Option<&str> {
    match error {
        zbus::Error::MethodError(name, _, _) => Some(name.as_str()),
        _ => None,
    }
}

fn failed(method: &str, error: &dyn fmt::Display) -> NetworkdError {
    eprintln!("systemd-networkd's {method} failed: {error}");
    NetworkdError::Failed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_description_from_networkd_is_read() {
        let link = Link::from_json(
            r#"{"Index":3,"Name":"mwg-home","Kind":"wireguard","Type":"wireguard","MTU":1420,
                "AdministrativeState":"configured","CarrierState":"carrier",
                "NetworkFile":"/etc/systemd/network/50-midgard-wg-home.network",
                "NetDevFile":"/etc/systemd/network/50-midgard-wg-home.netdev"}"#,
        )
        .unwrap();
        assert_eq!((link.index, link.name.as_str()), (3, "mwg-home"));
        assert_eq!(link.kind.as_deref(), Some("wireguard"));
        assert_eq!(link.link_type, "wireguard");
        assert!(link.network_file.unwrap().ends_with(".network"));
        assert!(link.netdev_file.unwrap().ends_with(".netdev"));
        assert_eq!(link.state, "configured");
        assert_eq!(link.carrier, "carrier");
    }

    #[test]
    fn missing_fields_are_empty() {
        let link = Link::from_json(r#"{"Index":2,"Name":"eth0"}"#).unwrap();
        assert_eq!(link.kind, None);
        assert_eq!(link.network_file, None);
        assert!(!link.is_configured() && !link.is_configuring());
        assert!(Link::from_json("[").is_err());
    }
}
