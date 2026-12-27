//! Puts the simulated networkd and a stand-in for polkit on a private bus.

use std::collections::HashMap;
use std::io;
use std::sync::{Arc, Mutex, MutexGuard};

use network_helper::netlink::DeleteLink;
use tokio::sync::Notify;
use zbus::Connection;
use zbus::zvariant::{ObjectPath, OwnedValue};

use super::networkd::Simulation;

/// What polkit answers.
#[derive(Clone)]
pub enum Rule {
    Allow,
    Refuse,
    /// Yes, if the call lets polkit ask for a password.
    Password,
    /// Yes, once this is notified: a prompt that stays open.
    Wait(Arc<Notify>),
}

/// A question that polkit got.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asked {
    pub caller: String,
    pub action: String,
    pub details: HashMap<String, String>,
    pub may_prompt: bool,
}

pub struct World {
    pub networkd: Simulation,
    pub rule: Rule,
    pub asked: Vec<Asked>,
    pub cancelled: usize,
}

#[derive(Clone)]
pub struct Shared(Arc<Mutex<World>>);

impl Shared {
    pub fn new(networkd: Simulation) -> Self {
        Self(Arc::new(Mutex::new(World {
            networkd,
            rule: Rule::Allow,
            asked: Vec::new(),
            cancelled: 0,
        })))
    }

    pub fn lock(&self) -> MutexGuard<'_, World> {
        self.0.lock().unwrap()
    }
}

/// Deletes simulated interfaces only.
impl DeleteLink for Shared {
    async fn delete(&self, index: i32) -> io::Result<()> {
        self.lock().networkd.delete(index);
        Ok(())
    }
}

struct Networkd(Shared);

#[zbus::interface(name = "org.freedesktop.network1.Manager")]
impl Networkd {
    fn reload(&self) {
        self.0.lock().networkd.reload();
    }

    fn get_link_by_name(&self, name: &str) -> Result<(i32, ObjectPath<'static>), NoSuchLink> {
        let index = self.0.lock().networkd.index_of(name).ok_or(NoSuchLink)?;
        Ok((index, ObjectPath::from_static_str_unchecked("/link")))
    }

    fn describe_link(&self, index: i32) -> Result<String, NoSuchLink> {
        self.0.lock().networkd.describe(index).ok_or(NoSuchLink)
    }
}

struct NoSuchLink;

impl zbus::DBusError for NoSuchLink {
    fn create_reply(&self, call: &zbus::message::Header<'_>) -> zbus::Result<zbus::Message> {
        zbus::Message::error(call, self.name())?.build(&("Link not known",))
    }

    fn name(&self) -> zbus::names::ErrorName<'_> {
        // networkd really uses resolved's name for this error.
        zbus::names::ErrorName::from_static_str_unchecked("org.freedesktop.resolve1.NoSuchLink")
    }

    fn description(&self) -> Option<&str> {
        None
    }
}

struct Polkit(Shared);

type Subject = (String, HashMap<String, OwnedValue>);

#[zbus::interface(name = "org.freedesktop.PolicyKit1.Authority")]
impl Polkit {
    #[zbus(out_args("result"))]
    async fn check_authorization(
        &self,
        subject: Subject,
        action: String,
        details: HashMap<String, String>,
        flags: u32,
        _cancellation: String,
    ) -> ((bool, bool, HashMap<String, String>),) {
        assert_eq!(subject.0, "system-bus-name");
        let may_prompt = flags & 1 != 0;
        let rule = {
            let mut world = self.0.lock();
            world.asked.push(Asked {
                caller: String::try_from(subject.1["name"].clone()).unwrap(),
                action,
                details,
                may_prompt,
            });
            world.rule.clone()
        };
        let (authorized, challenge) = match rule {
            Rule::Allow => (true, false),
            Rule::Refuse => (false, false),
            Rule::Password => (may_prompt, !may_prompt),
            Rule::Wait(answered) => {
                answered.notified().await;
                (true, false)
            }
        };
        ((authorized, challenge, HashMap::new()),)
    }

    fn cancel_check_authorization(&self, _cancellation: String) {
        self.0.lock().cancelled += 1;
    }
}

pub async fn serve_networkd(bus: &str, world: &Shared) -> zbus::Result<Connection> {
    zbus::connection::Builder::address(bus)?
        .serve_at("/org/freedesktop/network1", Networkd(world.clone()))?
        .name("org.freedesktop.network1")?
        .build()
        .await
}

pub async fn serve_polkit(bus: &str, world: &Shared) -> zbus::Result<Connection> {
    zbus::connection::Builder::address(bus)?
        .serve_at(
            "/org/freedesktop/PolicyKit1/Authority",
            Polkit(world.clone()),
        )?
        .name("org.freedesktop.PolicyKit1")?
        .build()
        .await
}
