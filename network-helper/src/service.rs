//! The service on the bus, from its start to its exit.

use std::future::Future;
use std::path::PathBuf;
use std::pin::pin;
use std::sync::Arc;
use std::time::Duration;

use tokio::signal::unix::{SignalKind, signal};
use tokio::sync::{Mutex, watch};
use tokio::time::sleep;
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
/// How long the answers may take once the helper was told to stop and no change runs. It is
/// far below the time that systemd gives a service to stop.
const ANSWERS: Duration = Duration::from_secs(5);

/// Everything that differs between the installed program and a trial run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Setup {
    pub bus: String,
    pub place: Place,
    /// How long to wait for another call before the helper exits.
    pub idle: Duration,
    /// How long to wait, after the helper gave up its name, for a call that is on its way.
    pub last_calls: Duration,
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
            last_calls: Duration::from_millis(50),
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
    run_until(setup, kernel, async move {
        terminate.recv().await;
    })
    .await
}

/// [`run`], with the request to stop given as a future in place of `SIGTERM`.
pub async fn run_until(
    setup: Setup,
    kernel: impl DeleteLink + 'static,
    stop: impl Future<Output = ()>,
) -> zbus::Result<()> {
    let connection = connect(&setup.bus).await?;
    let changes = Changes::new(setup.place, NetworkdOnBus::new(connection.clone()), kernel);
    changes.clean_up();
    let changes = Arc::new(Mutex::new(changes));
    let activity = Activity::default();
    let stopping = watch::Sender::new(false);
    let interface = Interface {
        changes: Arc::clone(&changes),
        authority: Polkit::new(connection.clone()),
        waiting: Waiting::default(),
        activity: activity.clone(),
        stopping: stopping.clone(),
    };
    connection
        .object_server()
        .at(OBJECT_PATH, interface)
        .await?;
    // The name comes last, so that no call arrives before the interface is there.
    connection.request_name(BUS_NAME).await?;

    let mut stop = pin!(stop);
    let told = tokio::select! {
        () = activity.finished(setup.idle) => false,
        () = &mut stop => true,
    };
    // Calls that wait are refused from here on.
    stopping.send_replace(told);
    let mut leave = pin!(async {
        // The bus starts a new helper for a new call. A call that is already on its way
        // still gets its answer.
        if let Err(error) = connection.release_name(BUS_NAME).await {
            eprintln!("Cannot give up the name on the bus: {error}");
        }
        sleep(setup.last_calls).await;
        activity.quiet().await;
    });
    if !told {
        // systemd tells the service to stop as soon as the name is gone, so this is where
        // the request to stop usually arrives.
        tokio::select! {
            () = &mut leave => return Ok(()),
            () = &mut stop => stopping.send_replace(true),
        };
    }
    leave_when_told(&changes, leave).await;
    Ok(())
}

/// Waits for `leave`, which ends when every call has its answer, but not for ever.
async fn leave_when_told<T>(changes: &Mutex<T>, leave: impl Future<Output = ()>) {
    let limit = async {
        // A change that runs is never cut short: it is finished or undone first. No other
        // one starts, so the lock is not needed after this.
        drop(changes.lock().await);
        sleep(ANSWERS).await;
    };
    tokio::select! {
        () = leave => {}
        () = limit => eprintln!("Stopping with a call that has no answer"),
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

    /// How long [`leave_when_told`] takes with these two.
    async fn waited(changes: &Arc<Mutex<()>>, leave: impl Future<Output = ()>) -> Duration {
        let start = tokio::time::Instant::now();
        // The clock is paused, so this is no real wait. Without a limit of its own,
        // `leave_when_told` would hang the test.
        tokio::time::timeout(Duration::from_secs(600), leave_when_told(changes, leave))
            .await
            .expect("the helper would never stop");
        start.elapsed()
    }

    #[tokio::test(start_paused = true)]
    async fn an_answer_that_is_never_sent_does_not_keep_the_helper() {
        let changes = Arc::default();
        assert_eq!(waited(&changes, std::future::pending()).await, ANSWERS);
        assert_eq!(
            waited(&changes, std::future::ready(())).await,
            Duration::ZERO
        );
    }

    #[tokio::test(start_paused = true)]
    async fn the_limit_starts_after_the_change_that_runs() {
        let changes = Arc::new(Mutex::new(()));
        let running = Arc::clone(&changes).lock_owned().await;
        let change = Duration::from_secs(65);
        tokio::spawn(async move {
            tokio::time::sleep(change).await;
            drop(running);
        });
        let waited = waited(&changes, std::future::pending()).await;
        assert_eq!(waited, change + ANSWERS);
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
