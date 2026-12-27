//! Who may call what. polkit decides; the helper only asks.

use std::collections::HashMap;
use std::future::Future;
use std::sync::atomic::{AtomicU64, Ordering};

use futures_util::StreamExt;
use zbus::Connection;
use zbus::fdo::DBusProxy;
use zbus::names::{BusName, UniqueName};
use zbus::zvariant::Value;

/// The polkit actions. Each is in the policy file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Action {
    Read,
    SetWired,
    SetWireGuard,
    SetHotspot,
}

impl Action {
    pub fn id(self) -> &'static str {
        match self {
            Self::Read => "io.nodetwo.Midgard.Network1.read",
            Self::SetWired => "io.nodetwo.Midgard.Network1.set-wired",
            Self::SetWireGuard => "io.nodetwo.Midgard.Network1.set-wireguard",
            Self::SetHotspot => "io.nodetwo.Midgard.Network1.set-hotspot",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    Yes,
    No,
    /// A password would help, but the call did not allow a prompt.
    NeedsPassword,
}

/// One question for polkit.
#[derive(Debug, Clone)]
pub struct Question<'a> {
    /// The caller's unique bus name, which the bus sets and never gives to another.
    pub caller: UniqueName<'a>,
    pub action: Action,
    /// What the change is about: a key and a checked name. Never a key of a VPN.
    pub detail: Option<(&'static str, &'a str)>,
    pub may_prompt: bool,
}

/// What the helper needs to know about a caller. polkit and the bus, or a stand-in.
pub trait Authority: Send + Sync {
    /// The user that a connection belongs to.
    fn user(&self, caller: &UniqueName<'_>) -> impl Future<Output = Option<u32>> + Send;

    /// Anything but a clear yes is a no.
    fn ask(&self, question: Question<'_>) -> impl Future<Output = Answer> + Send;
}

/// polkit on the bus.
pub struct Polkit {
    connection: Connection,
    next_cancellation: AtomicU64,
}

const NAME: &str = "org.freedesktop.PolicyKit1";
const PATH: &str = "/org/freedesktop/PolicyKit1/Authority";
const INTERFACE: &str = "org.freedesktop.PolicyKit1.Authority";
const ALLOW_USER_INTERACTION: u32 = 1;

impl Polkit {
    pub fn new(connection: Connection) -> Self {
        Self {
            connection,
            next_cancellation: AtomicU64::new(1),
        }
    }

    async fn check(
        &self,
        question: &Question<'_>,
        cancellation: &str,
    ) -> zbus::Result<(bool, bool, HashMap<String, String>)> {
        let caller = Value::from(question.caller.as_str());
        let subject = ("system-bus-name", HashMap::from([("name", caller)]));
        let details: HashMap<&str, &str> = question.detail.into_iter().collect();
        let flags = if question.may_prompt {
            ALLOW_USER_INTERACTION
        } else {
            0
        };
        let arguments = (subject, question.action.id(), details, flags, cancellation);
        // No time limit: the user may take a while to type a password.
        self.connection
            .call_method(
                Some(NAME),
                PATH,
                Some(INTERFACE),
                "CheckAuthorization",
                &arguments,
            )
            .await?
            .body()
            .deserialize()
    }

    async fn cancel(&self, cancellation: &str) {
        // Best effort: without its caller the answer is not used in any case.
        let _ = self
            .connection
            .call_method(
                Some(NAME),
                PATH,
                Some(INTERFACE),
                "CancelCheckAuthorization",
                &(cancellation,),
            )
            .await;
    }

    async fn ask_while_caller_is_there(&self, question: &Question<'_>) -> zbus::Result<Answer> {
        let bus = DBusProxy::new(&self.connection).await?;
        let name = question.caller.as_str();
        // First watch, then look, so that no moment is missed.
        let mut leaves = bus
            .receive_name_owner_changed_with_args(&[(0, name)])
            .await?;
        let caller = BusName::from(question.caller.clone());
        if !bus.name_has_owner(caller).await? {
            return Ok(Answer::No);
        }

        let cancellation = self
            .next_cancellation
            .fetch_add(1, Ordering::Relaxed)
            .to_string();
        let (authorized, challenge, _) = tokio::select! {
            biased;
            // A unique name has one change after it appeared: its end.
            _ = leaves.next() => {
                self.cancel(&cancellation).await;
                return Ok(Answer::No);
            }
            answer = self.check(question, &cancellation) => answer?,
        };
        Ok(if authorized {
            Answer::Yes
        } else if challenge && !question.may_prompt {
            Answer::NeedsPassword
        } else {
            Answer::No
        })
    }
}

impl Authority for Polkit {
    async fn user(&self, caller: &UniqueName<'_>) -> Option<u32> {
        let bus = DBusProxy::new(&self.connection).await.ok()?;
        bus.get_connection_unix_user(BusName::from(caller.clone()))
            .await
            .ok()
    }

    async fn ask(&self, question: Question<'_>) -> Answer {
        self.ask_while_caller_is_there(&question)
            .await
            .unwrap_or_else(|error| {
                eprintln!("No answer from polkit: {error}");
                Answer::No
            })
    }
}
