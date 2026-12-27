//! The D-Bus interface `io.nodetwo.Midgard.Network1`.
//!
//! Every method goes through the same steps: check the form of the arguments, take a place in
//! the queue, ask polkit, take the lock, and only then look at the system.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use serde::{Serialize, Serializer};
use tokio::sync::{Mutex, MutexGuard};
use zbus::DBusError;
use zbus::message::{Flags, Header, Message};
use zbus::names::ErrorName;
use zbus::zvariant::{Signature, Type};

use crate::activity::{Activity, Call};
use crate::changes::{Changes, State, VpnEntry, WiredEntry};
use crate::checks::{
    Family, InterfaceName, IpSettings, PeerText, SecretKey, SecretText, Vpn, VpnName, Wired,
    dns_servers, peers, vpn_addresses,
};
use crate::error::Error;
use crate::limits::{Place, Waiting};
use crate::netlink::DeleteLink;
use crate::networkd::Networkd;
use crate::polkit::{Action, Answer, Authority, Question};
use crate::settings::ShownPeer;

pub const BUS_NAME: &str = "io.nodetwo.Midgard.Network1";
pub const OBJECT_PATH: &str = "/io/nodetwo/Midgard/Network1";

/// Mode, addresses and gateway, `(sass)`.
type IpText = (String, Vec<String>, String);

/// An entry for a wired interface, `(s(sass)(sass)ass)`.
#[derive(Debug, Default, Serialize, Type)]
#[zvariant(crate = "zbus::zvariant")]
struct WiredOut {
    interface: String,
    ipv4: IpText,
    ipv6: IpText,
    dns: Vec<String>,
    state: &'static str,
}

/// An entry for a VPN, `(ssasasa(ssasqb)s)`. It has no field for a secret.
#[derive(Debug, Default, Serialize, Type)]
#[zvariant(crate = "zbus::zvariant")]
struct VpnOut {
    name: String,
    interface: String,
    addresses: Vec<String>,
    dns: Vec<String>,
    peers: Vec<PeerOut>,
    state: &'static str,
}

#[derive(Debug, Default, Serialize, Type)]
#[zvariant(crate = "zbus::zvariant")]
struct PeerOut {
    public_key: String,
    endpoint: String,
    allowed_ips: Vec<String>,
    keepalive: u16,
    has_preshared_key: bool,
}

pub struct Interface<N, D, A> {
    pub changes: Arc<Mutex<Changes<N, D>>>,
    pub authority: A,
    pub waiting: Waiting,
    pub activity: Activity,
    /// Set when the helper has to stop. A call that waits is then refused.
    pub stopping: Arc<AtomicBool>,
}

/// The right to make one change. It holds the lock and the place in the queue.
struct Turn<'a, N, D> {
    changes: MutexGuard<'a, Changes<N, D>>,
    _place: Place,
}

#[zbus::interface(name = "io.nodetwo.Midgard.Network1")]
impl<N, D, A> Interface<N, D, A>
where
    N: Networkd + 'static,
    D: DeleteLink + 'static,
    A: Authority + 'static,
{
    #[zbus(out_args("wired", "wireguard", "hotspot"))]
    async fn list(
        &self,
        #[zbus(header)] header: Header<'_>,
    ) -> Result<(Vec<WiredOut>, Vec<VpnOut>, String), Refused> {
        let call = self.activity.begin();
        let result = async {
            let turn = self.turn(&header, Action::Read, None).await?;
            turn.changes.list()
        };
        let saved = answer(call, result.await)?.value;
        let hotspot = saved
            .hotspot
            .map(|interface| interface.as_str().to_owned())
            .unwrap_or_default();
        Ok((
            saved.wired.into_iter().map(WiredOut::from).collect(),
            saved.vpns.into_iter().map(VpnOut::from).collect(),
            hotspot,
        ))
    }

    async fn set_wired(
        &self,
        #[zbus(header)] header: Header<'_>,
        interface: String,
        ipv4: IpText,
        ipv6: IpText,
        dns: Vec<String>,
    ) -> Result<(), Refused> {
        let call = self.activity.begin();
        let result = async {
            let wired = Wired::new(
                InterfaceName::parse(&interface)?,
                IpSettings::parse(Family::V4, &ipv4.0, &ipv4.1, &ipv4.2)?,
                IpSettings::parse(Family::V6, &ipv6.0, &ipv6.1, &ipv6.2)?,
                dns_servers(&dns)?,
            )?;
            let detail = Some(("interface", wired.interface.as_str()));
            let turn = self.turn(&header, Action::SetWired, detail).await?;
            turn.changes.set_wired(&wired).await
        };
        answer(call, result.await).map(drop)
    }

    async fn remove_wired(
        &self,
        #[zbus(header)] header: Header<'_>,
        interface: String,
    ) -> Result<(), Refused> {
        let call = self.activity.begin();
        let result = async {
            let interface = InterfaceName::parse(&interface)?;
            let detail = Some(("interface", interface.as_str()));
            let turn = self.turn(&header, Action::SetWired, detail).await?;
            turn.changes.remove_wired(&interface).await
        };
        answer(call, result.await).map(drop)
    }

    #[allow(clippy::too_many_arguments, reason = "the D-Bus method has these")]
    #[zbus(name = "AddWireGuard", out_args("interface"))]
    async fn add_wireguard(
        &self,
        #[zbus(header)] header: Header<'_>,
        name: String,
        private_key: SecretText,
        listen_port: u16,
        addresses: Vec<String>,
        dns: Vec<String>,
        peers: Vec<PeerText>,
    ) -> Result<Answered<String>, Refused> {
        let call = self.activity.begin();
        let result = async {
            let vpn = Vpn {
                name: VpnName::parse(&name)?,
                private_key: SecretKey::parse(private_key.as_str(), "private key")?,
                listen_port,
                addresses: vpn_addresses(&addresses)?,
                dns: dns_servers(&dns)?,
                peers: self::peers(&peers)?,
            };
            let detail = Some(("vpn", vpn.name.as_str()));
            let turn = self.turn(&header, Action::SetWireGuard, detail).await?;
            // The message with the key passed through buffers that cannot be cleared, so the
            // helper does not stay. Only a call that polkit allowed counts: otherwise any
            // user could make the helper stop and start over and over.
            self.activity.exit_soon();
            turn.changes.add_vpn(&vpn).await?;
            Ok(vpn.name.interface())
        };
        answer(call, result.await)
    }

    #[zbus(name = "RemoveWireGuard")]
    async fn remove_wireguard(
        &self,
        #[zbus(header)] header: Header<'_>,
        name: String,
    ) -> Result<(), Refused> {
        let call = self.activity.begin();
        let result = async {
            let name = VpnName::parse(&name)?;
            let detail = Some(("vpn", name.as_str()));
            let turn = self.turn(&header, Action::SetWireGuard, detail).await?;
            turn.changes.remove_vpn(&name).await
        };
        answer(call, result.await).map(drop)
    }

    /// An empty interface removes the hotspot's file.
    async fn set_hotspot(
        &self,
        #[zbus(header)] header: Header<'_>,
        interface: String,
    ) -> Result<(), Refused> {
        let call = self.activity.begin();
        let result = async {
            let interface = match interface.as_str() {
                "" => None,
                name => Some(InterfaceName::parse(name)?),
            };
            let detail = interface.as_ref().map(|name| ("interface", name.as_str()));
            let turn = self.turn(&header, Action::SetHotspot, detail).await?;
            match &interface {
                Some(interface) => turn.changes.set_hotspot(interface).await,
                None => turn.changes.remove_hotspot().await,
            }
        };
        answer(call, result.await).map(drop)
    }
}

impl<N, D, A: Authority> Interface<N, D, A> {
    /// Waits until this call may make its change: a place in the queue, polkit's yes, and the
    /// lock, in this order.
    async fn turn(
        &self,
        header: &Header<'_>,
        action: Action,
        detail: Option<(&'static str, &str)>,
    ) -> Result<Turn<'_, N, D>, Error> {
        // The bus sets the sender. Without one there is nobody to ask polkit about.
        let caller = header.sender().ok_or(Error::AccessDenied)?;
        let place = self.waiting.enter(caller.as_str()).ok_or(Error::Busy)?;
        let user = self
            .authority
            .user(caller)
            .await
            .ok_or(Error::AccessDenied)?;
        let place = place.for_user(user).ok_or(Error::Busy)?;

        let may_prompt = header
            .primary()
            .flags()
            .contains(Flags::AllowInteractiveAuth);
        let question = Question {
            caller: caller.to_owned(),
            action,
            detail,
            may_prompt,
        };
        match self.authority.ask(question).await {
            Answer::Yes => {}
            Answer::No => return Err(Error::AccessDenied),
            Answer::NeedsPassword => return Err(Error::InteractiveAuthorizationRequired),
        }

        let changes = self.changes.lock().await;
        if self.stopping.load(Ordering::SeqCst) {
            return Err(Error::Busy);
        }
        Ok(Turn {
            changes,
            _place: place,
        })
    }
}

/// An answer that holds its [`Call`] until zbus has sent it, so that the helper does not exit
/// before. `AddWireGuard` needs this, because the helper exits right after it. After the
/// other methods it stays for a while, so they return plain values.
struct Answered<T> {
    value: T,
    _call: Call,
}

/// An error that holds its [`Call`] in the same way.
struct Refused {
    error: Error,
    _call: Call,
}

fn answer<T>(call: Call, result: Result<T, Error>) -> Result<Answered<T>, Refused> {
    match result {
        Ok(value) => Ok(Answered { value, _call: call }),
        Err(error) => Err(Refused { error, _call: call }),
    }
}

impl<T: Serialize> Serialize for Answered<T> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.value.serialize(serializer)
    }
}

impl<T: Type> Type for Answered<T> {
    const SIGNATURE: &'static Signature = T::SIGNATURE;
}

impl DBusError for Refused {
    fn create_reply(&self, call: &Header<'_>) -> zbus::Result<Message> {
        self.error.create_reply(call)
    }

    fn name(&self) -> ErrorName<'_> {
        self.error.name()
    }

    fn description(&self) -> Option<&str> {
        self.error.description()
    }
}

fn texts(values: &[impl ToString]) -> Vec<String> {
    values.iter().map(ToString::to_string).collect()
}

impl From<WiredEntry> for WiredOut {
    fn from(entry: WiredEntry) -> Self {
        let interface = entry.interface.as_str().to_owned();
        let Some(wired) = entry.settings else {
            return Self {
                interface,
                state: State::Edited.as_str(),
                ..Self::default()
            };
        };
        let family = |settings: &IpSettings| {
            (
                settings.mode.as_str().to_owned(),
                texts(&settings.addresses),
                settings
                    .gateway
                    .map(|gateway| gateway.to_string())
                    .unwrap_or_default(),
            )
        };
        Self {
            interface,
            ipv4: family(&wired.ipv4),
            ipv6: family(&wired.ipv6),
            dns: texts(&wired.dns),
            state: State::Ok.as_str(),
        }
    }
}

impl From<VpnEntry> for VpnOut {
    fn from(entry: VpnEntry) -> Self {
        Self {
            name: entry.name.as_str().to_owned(),
            interface: entry.name.interface(),
            addresses: texts(&entry.addresses),
            dns: texts(&entry.dns),
            peers: entry.peers.into_iter().map(PeerOut::from).collect(),
            state: entry.state.as_str(),
        }
    }
}

impl From<ShownPeer> for PeerOut {
    fn from(peer: ShownPeer) -> Self {
        Self {
            public_key: peer.public_key.encode(),
            endpoint: peer
                .endpoint
                .map(|endpoint| endpoint.to_string())
                .unwrap_or_default(),
            allowed_ips: texts(&peer.allowed_ips),
            keepalive: peer.keepalive,
            has_preshared_key: peer.has_preshared_key,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_signatures_are_those_of_the_design() {
        assert_eq!(
            <(Vec<WiredOut>, Vec<VpnOut>, String)>::SIGNATURE.to_string(),
            "(a(s(sass)(sass)ass)a(ssasasa(ssasqb)s)s)"
        );
        assert_eq!(Vec::<PeerText>::SIGNATURE.to_string(), "a(sssasq)");
    }
}
