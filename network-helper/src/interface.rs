//! The D-Bus interface `io.nodetwo.Midgard.Network1`.
//!
//! Every method goes through the same steps: check the form of the arguments, take a place in
//! the queue, ask polkit, take the lock, and only then look at the system.

use std::sync::Arc;

use serde::{Serialize, Serializer};
use tokio::sync::{Mutex, MutexGuard, watch};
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
    pub stopping: watch::Sender<bool>,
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
    ) -> Result<(Vec<WiredOut>, Vec<VpnOut>, Answered<String>), Refused> {
        let call = self.activity.begin();
        let result = async {
            let turn = self.turn(&header, Action::Read, None).await?;
            turn.changes.list()
        };
        let Answered {
            value: saved,
            _call,
        } = answer(call, result.await)?;
        let hotspot = saved
            .hotspot
            .map(|interface| interface.as_str().to_owned())
            .unwrap_or_default();
        // A tuple, so that the interface keeps its three arguments. The last one holds the
        // call until all are sent.
        Ok((
            saved.wired.into_iter().map(WiredOut::from).collect(),
            saved.vpns.into_iter().map(VpnOut::from).collect(),
            Answered {
                value: hotspot,
                _call,
            },
        ))
    }

    async fn set_wired(
        &self,
        #[zbus(header)] header: Header<'_>,
        interface: String,
        ipv4: IpText,
        ipv6: IpText,
        dns: Vec<String>,
    ) -> Result<Answered<()>, Refused> {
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
        answer(call, result.await)
    }

    async fn remove_wired(
        &self,
        #[zbus(header)] header: Header<'_>,
        interface: String,
    ) -> Result<Answered<()>, Refused> {
        let call = self.activity.begin();
        let result = async {
            let interface = InterfaceName::parse(&interface)?;
            let detail = Some(("interface", interface.as_str()));
            let turn = self.turn(&header, Action::SetWired, detail).await?;
            turn.changes.remove_wired(&interface).await
        };
        answer(call, result.await)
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
    ) -> Result<Answered<()>, Refused> {
        let call = self.activity.begin();
        let result = async {
            let name = VpnName::parse(&name)?;
            let detail = Some(("vpn", name.as_str()));
            let turn = self.turn(&header, Action::SetWireGuard, detail).await?;
            turn.changes.remove_vpn(&name).await
        };
        answer(call, result.await)
    }

    /// An empty interface removes the hotspot's file.
    async fn set_hotspot(
        &self,
        #[zbus(header)] header: Header<'_>,
        interface: String,
    ) -> Result<Answered<()>, Refused> {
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
        answer(call, result.await)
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
        let mut stopping = self.stopping.subscribe();
        let answer = tokio::select! {
            biased;
            // A helper that stops makes no new change, so the prompt's answer is not needed.
            // The sender lives as long as `self`, so this wait never fails.
            () = async { drop(stopping.wait_for(|stopping| *stopping).await) } => {
                return Err(Error::Busy);
            }
            answer = self.authority.ask(question) => answer,
        };
        match answer {
            Answer::Yes => {}
            Answer::No => return Err(Error::AccessDenied),
            Answer::NeedsPassword => return Err(Error::InteractiveAuthorizationRequired),
        }

        let changes = self.changes.lock().await;
        if *self.stopping.borrow() {
            return Err(Error::Busy);
        }
        Ok(Turn {
            changes,
            _place: place,
        })
    }
}

/// An answer that holds its [`Call`] until zbus has sent it, so that the helper does not exit
/// before. Every method needs this: the helper exits right after `AddWireGuard`, and it can
/// be told to stop at any time.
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
    use std::future::Future;
    use std::pin::pin;
    use std::task::{Context, Waker};

    use zbus::names::UniqueName;

    use super::*;
    use crate::changes::tests::{Fake, setup};
    use crate::settings::tests::{KEY, PEER_KEY, PSK};

    /// A polkit that says yes at once, so that a call gets to the lock without a wait.
    struct Allow;

    impl Authority for Allow {
        async fn user(&self, _caller: &UniqueName<'_>) -> Option<u32> {
            Some(1000)
        }

        async fn ask(&self, _question: Question<'_>) -> Answer {
            Answer::Yes
        }
    }

    /// The interface over a scratch folder, which lasts as long as the second value.
    fn interface() -> (Interface<Fake, Fake, Allow>, tempfile::TempDir) {
        let setup = setup();
        let interface = Interface {
            changes: Arc::new(Mutex::new(setup.changes)),
            authority: Allow,
            waiting: Waiting::default(),
            activity: Activity::default(),
            stopping: watch::Sender::new(false),
        };
        (interface, setup.temp)
    }

    fn message() -> Message {
        Message::method_call(OBJECT_PATH, "Method")
            .unwrap()
            .sender(":1.7")
            .unwrap()
            .build(&())
            .unwrap()
    }

    /// Whether the helper counts no open call, and so may exit.
    fn no_open_call(activity: &Activity) -> bool {
        pin!(activity.quiet())
            .poll(&mut Context::from_waker(Waker::noop()))
            .is_ready()
    }

    /// zbus keeps what a method returns until it has sent it. So a call that stays open as
    /// long as that value lives stays open until the answer is out.
    #[track_caller]
    fn holds_the_helper<T>(activity: &Activity, answer: Result<T, Refused>) {
        assert!(answer.is_ok(), "the call failed");
        assert!(
            !no_open_call(activity),
            "the answer does not hold the helper"
        );
        drop(answer);
        assert!(no_open_call(activity));
    }

    #[tokio::test(start_paused = true)]
    async fn every_answer_holds_the_helper_until_it_is_sent() {
        let (interface, _folder) = interface();
        let activity = &interface.activity;
        let message = message();
        let header = || message.header();
        let text = |text: &str| text.to_owned();
        let auto = || (text("auto"), Vec::new(), String::new());

        let answer = interface.list(header()).await;
        holds_the_helper(activity, answer);
        let answer = interface
            .set_wired(header(), text("eth0"), auto(), auto(), Vec::new())
            .await;
        holds_the_helper(activity, answer);
        let answer = interface.remove_wired(header(), text("eth0")).await;
        holds_the_helper(activity, answer);
        let answer = interface.set_hotspot(header(), text("wlan0")).await;
        holds_the_helper(activity, answer);
        let answer = interface.set_hotspot(header(), String::new()).await;
        holds_the_helper(activity, answer);
        let peer = PeerText {
            public_key: text(PEER_KEY),
            preshared_key: text(PSK).into(),
            endpoint: text("vpn.example.org:51820"),
            allowed_ips: vec![text("10.9.0.0/24")],
            keepalive: 25,
        };
        let answer = interface
            .add_wireguard(
                header(),
                text("home"),
                text(KEY).into(),
                0,
                vec![text("10.9.0.2/32")],
                Vec::new(),
                vec![peer],
            )
            .await;
        holds_the_helper(activity, answer);
        let answer = interface.remove_wireguard(header(), text("home")).await;
        holds_the_helper(activity, answer);
    }

    #[tokio::test(start_paused = true)]
    async fn a_call_that_waits_for_its_turn_makes_no_change_after_a_stop() {
        let (interface, _folder) = interface();
        let message = message();
        let header = message.header();
        let running = interface.changes.lock().await;
        let mut waiting = pin!(interface.turn(&header, Action::SetWired, None));
        // Everything before the lock answers at once, so this stops at the lock.
        let mut context = Context::from_waker(Waker::noop());
        assert!(waiting.as_mut().poll(&mut context).is_pending());

        interface.stopping.send_replace(true);
        drop(running);
        assert!(matches!(waiting.await, Err(Error::Busy)));
    }

    #[test]
    fn the_signatures_are_those_of_the_design() {
        assert_eq!(
            <(Vec<WiredOut>, Vec<VpnOut>, String)>::SIGNATURE.to_string(),
            "(a(s(sass)(sass)ass)a(ssasasa(ssasqb)s)s)"
        );
        assert_eq!(Vec::<PeerText>::SIGNATURE.to_string(), "a(sssasq)");
    }
}
