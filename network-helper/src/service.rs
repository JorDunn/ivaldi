//! The service on the bus, from its start to its exit.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use tokio::signal::unix::{SignalKind, signal};
use tokio::sync::Mutex;
use zbus::Connection;

use crate::activity::Activity;
use crate::changes::{Changes, Place};
use crate::interface::{BUS_NAME, Interface, OBJECT_PATH};
use crate::limits::Waiting;
use crate::netlink::DeleteLink;
use crate::networkd::NetworkdOnBus;
use crate::polkit::Polkit;

/// The system bus. It is fixed here, because the usual way to find it asks an environment
/// variable.
const SYSTEM_BUS: &str = "unix:path=/run/dbus/system_bus_socket";
const FOLDER: &str = "/etc/systemd/network";
const ROOT: u32 = 0;
/// networkd runs as a user of this group, and reads the files with keys through it.
const KEY_GROUP: &str = "systemd-network";
const GROUPS: &str = "/etc/group";

/// Everything that differs between the installed program and a trial run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Setup {
    pub bus: String,
    pub place: Place,
    /// How long to wait for another call before the helper exits.
    pub idle: Duration,
}

impl Setup {
    /// The installed program's setup. Nothing outside the program can change it.
    pub fn installed() -> Self {
        let groups = std::fs::read_to_string(GROUPS).unwrap_or_default();
        Self::with_groups(&groups)
    }

    fn with_groups(groups: &str) -> Self {
        Self {
            bus: SYSTEM_BUS.into(),
            place: Place {
                folder: PathBuf::from(FOLDER),
                owner: ROOT,
                key_group: group_number(groups, KEY_GROUP),
                patience: Duration::from_secs(10),
            },
            idle: Duration::from_secs(60),
        }
    }
}

/// Finds a group in the text of `/etc/group`: name, password, number, members.
fn group_number(groups: &str, name: &str) -> Option<u32> {
    groups.lines().find_map(|line| {
        let mut fields = line.split(':');
        (fields.next() == Some(name)).then(|| fields.nth(1)?.parse().ok())?
    })
}

/// Serves calls until the helper is idle, has handled a key, or is asked to stop.
pub async fn run(setup: Setup, kernel: impl DeleteLink + 'static) -> zbus::Result<()> {
    let mut terminate = signal(SignalKind::terminate())
        .map_err(|error| zbus::Error::InputOutput(Arc::new(error)))?;

    let connection = connect(&setup.bus).await?;
    let changes = Changes::new(setup.place, NetworkdOnBus::new(connection.clone()), kernel);
    changes.clean_up();
    let changes = Arc::new(Mutex::new(changes));
    let activity = Activity::default();
    let stopping = Arc::new(AtomicBool::new(false));
    let interface = Interface {
        changes: Arc::clone(&changes),
        authority: Polkit::new(connection.clone()),
        waiting: Waiting::default(),
        activity: activity.clone(),
        stopping: Arc::clone(&stopping),
    };
    connection
        .object_server()
        .at(OBJECT_PATH, interface)
        .await?;
    // The name comes last, so that no call arrives before the interface is there.
    connection.request_name(BUS_NAME).await?;

    let idle = async {
        activity.finished(setup.idle).await;
        // From here on, the bus starts a new helper for a new call. A call that is already
        // on its way still gets its answer.
        connection.release_name(BUS_NAME).await?;
        tokio::time::sleep(Duration::from_millis(50)).await;
        activity.quiet().await;
        zbus::Result::Ok(())
    };
    tokio::select! {
        result = idle => result,
        _ = terminate.recv() => {
            // A change that runs is finished or undone first. Calls that wait are refused.
            stopping.store(true, Ordering::SeqCst);
            let _changes = changes.lock().await;
            Ok(())
        }
    }
}

async fn connect(bus: &str) -> zbus::Result<Connection> {
    zbus::connection::Builder::address(bus)?.build().await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_installed_program_has_fixed_places() {
        let setup = Setup::with_groups("root:x:0:\nsystemd-network:x:981:\n");
        assert_eq!(setup.bus, "unix:path=/run/dbus/system_bus_socket");
        assert_eq!(setup.place.folder, PathBuf::from("/etc/systemd/network"));
        assert_eq!(setup.place.owner, 0);
        assert_eq!(setup.place.key_group, Some(981));
        assert_eq!(setup.idle, Duration::from_secs(60));
    }

    #[test]
    fn a_group_is_found_by_its_whole_name() {
        let groups =
            "a-systemd-network:x:1:\nsystemd-network-x:x:2:\nbroken\nsystemd-network:x:3:me\n";
        assert_eq!(group_number(groups, "systemd-network"), Some(3));
        assert_eq!(group_number("root:x:0:\n", "systemd-network"), None);
        assert_eq!(
            group_number("systemd-network:x:\n", "systemd-network"),
            None
        );
    }
}
