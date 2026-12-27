use std::collections::VecDeque;
use std::fs;
use std::io;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::sync::{Arc, Mutex};

use super::*;
use crate::networkd::NetworkdError;
use crate::settings::tests::{vpn, wired};
use simulated::Simulation;

#[path = "../../simulated/networkd.rs"]
#[allow(dead_code, reason = "the example uses more of it")]
mod simulated;

const AUTO: (&str, &[&str], &str) = ("auto", &[], "");
const OFF: (&str, &[&str], &str) = ("off", &[], "");
const MANUAL: (&str, &[&str], &str) = ("manual", &["192.0.2.5/24"], "192.0.2.1");

const WIRED_FILE: &str = "50-midgard-wired-eth0.network";
const HOTSPOT_FILE: &str = "05-midgard-hotspot.network";
const NETDEV_FILE: &str = "50-midgard-wg-home.netdev";
const NETWORK_FILE: &str = "50-midgard-wg-home.network";

/// What the next calls to `Reload` do. Without an entry, they work.
#[derive(Debug, Clone, Copy)]
enum OnReload {
    Refuse(NetworkdError),
    /// Answer with success, but take nothing up.
    Ignore,
    /// Take the files up, but report this state.
    Reach(&'static str),
    /// Fail, after someone replaced this file.
    Overwrite(&'static str),
}

struct World {
    folder: PathBuf,
    simulation: Simulation,
    running: bool,
    on_reload: VecDeque<OnReload>,
    reloads: usize,
    deleted: Vec<i32>,
    delete_fails: bool,
}

#[derive(Clone)]
pub(crate) struct Fake(Arc<Mutex<World>>);

impl Networkd for Fake {
    async fn is_running(&self) -> bool {
        self.0.lock().unwrap().running
    }

    async fn reload(&self) -> Result<(), NetworkdError> {
        let mut world = self.0.lock().unwrap();
        world.reloads += 1;
        match world.on_reload.pop_front() {
            Some(OnReload::Refuse(error)) => return Err(error),
            Some(OnReload::Ignore) => return Ok(()),
            Some(OnReload::Reach(state)) => {
                world.simulation.state_after_reload = state.into();
            }
            Some(OnReload::Overwrite(name)) => {
                fs::write(world.folder.join(name), "mine").unwrap();
                return Err(NetworkdError::Failed);
            }
            None => {}
        }
        world.simulation.reload();
        world.simulation.state_after_reload = "configured".into();
        Ok(())
    }

    async fn link(&self, name: &str) -> Result<Option<Link>, NetworkdError> {
        // An answer over a bus is never there at once.
        tokio::time::sleep(Duration::from_millis(5)).await;
        let world = self.0.lock().unwrap();
        world
            .simulation
            .index_of(name)
            .and_then(|index| world.simulation.describe(index))
            .map(|text| Link::from_json(&text))
            .transpose()
    }
}

impl DeleteLink for Fake {
    async fn delete(&self, index: i32) -> io::Result<()> {
        let mut world = self.0.lock().unwrap();
        world.deleted.push(index);
        if world.delete_fails {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        world.simulation.delete(index);
        Ok(())
    }
}

pub(crate) struct Setup {
    pub(crate) temp: tempfile::TempDir,
    folder: PathBuf,
    fake: Fake,
    pub(crate) changes: Changes<Fake, Fake>,
}

pub(crate) fn setup() -> Setup {
    let temp = tempfile::tempdir().unwrap();
    let folder = temp.path().canonicalize().unwrap().join("network");
    fs::create_dir(&folder).unwrap();
    fs::set_permissions(&folder, fs::Permissions::from_mode(0o755)).unwrap();
    let mut simulation = Simulation::new(folder.clone());
    simulation.add("eth0", "ether", None);
    simulation.add("wlan0", "wlan", None).access_point = true;
    simulation.add("br0", "ether", Some("bridge"));
    let fake = Fake(Arc::new(Mutex::new(World {
        folder: folder.clone(),
        simulation,
        running: true,
        on_reload: VecDeque::new(),
        reloads: 0,
        deleted: Vec::new(),
        delete_fails: false,
    })));
    let place = Place {
        folder: folder.clone(),
        owner: rustix::process::geteuid().as_raw(),
        key_group: Some(rustix::process::getegid().as_raw()),
        patience: Duration::from_secs(10),
    };
    Setup {
        temp,
        folder,
        changes: Changes::new(place, fake.clone(), fake.clone()),
        fake,
    }
}

impl Setup {
    fn world(&self) -> std::sync::MutexGuard<'_, World> {
        self.fake.0.lock().unwrap()
    }

    fn on_reload(&self, steps: impl IntoIterator<Item = OnReload>) {
        self.world().on_reload = steps.into_iter().collect();
    }

    fn write(&self, name: &str, text: &str) {
        fs::write(self.folder.join(name), text).unwrap();
    }

    fn read(&self, name: &str) -> String {
        fs::read_to_string(self.folder.join(name)).unwrap()
    }

    fn edit(&self, name: &str) -> String {
        let text = self.read(name) + "#mine\n";
        self.write(name, &text);
        text
    }

    fn names(&self) -> Vec<String> {
        let mut names: Vec<_> = fs::read_dir(&self.folder)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    fn network_file(&self, interface: &str) -> Option<String> {
        let world = self.world();
        let file = world
            .simulation
            .devices
            .get(interface)?
            .network_file
            .clone()?;
        Some(file.rsplit('/').next().unwrap().to_owned())
    }

    fn has_link(&self, interface: &str) -> bool {
        self.world().simulation.devices.contains_key(interface)
    }

    fn vpn_state(&self) -> Option<State> {
        self.changes
            .list()
            .unwrap()
            .vpns
            .first()
            .map(|vpn| vpn.state)
    }
}

fn eth0() -> InterfaceName {
    InterfaceName::parse("eth0").unwrap()
}

fn wlan0() -> InterfaceName {
    InterfaceName::parse("wlan0").unwrap()
}

fn home() -> VpnName {
    VpnName::parse("home").unwrap()
}

fn auto() -> Wired {
    wired(AUTO, AUTO, &[])
}

fn manual() -> Wired {
    wired(MANUAL, OFF, &[])
}

fn home_vpn() -> Vpn {
    vpn("home", &["10.9.0.0/24"], &["10.9.0.1"])
}

fn on(interface: &str) -> Wired {
    Wired {
        interface: InterfaceName::parse(interface).unwrap(),
        ..auto()
    }
}

// Wired.

#[tokio::test(start_paused = true)]
async fn wired_settings_are_saved_replaced_and_removed() {
    let setup = setup();
    setup.changes.set_wired(&auto()).await.unwrap();
    assert_eq!(setup.network_file("eth0").unwrap(), WIRED_FILE);
    setup.changes.set_wired(&manual()).await.unwrap();
    assert_eq!(
        setup.changes.list().unwrap().wired,
        [WiredEntry {
            interface: eth0(),
            settings: Some(manual()),
        }]
    );
    setup.changes.remove_wired(&eth0()).await.unwrap();
    assert!(setup.names().is_empty());
    assert_eq!(setup.network_file("eth0"), None);
}

#[tokio::test(start_paused = true)]
async fn only_real_wired_interfaces_are_configured() {
    let setup = setup();
    setup
        .world()
        .simulation
        .devices
        .get_mut("eth0")
        .unwrap()
        .alternative_name = Some("enp1s0".into());
    for (interface, error) in [
        ("eth9", Error::NoSuchInterface),
        // An alternative name, which networkd's `Name=` matches too.
        ("enp1s0", Error::NoSuchInterface),
        ("wlan0", Error::WrongInterfaceType),
        ("br0", Error::WrongInterfaceType),
    ] {
        assert_eq!(setup.changes.set_wired(&on(interface)).await, Err(error));
    }
    assert!(setup.names().is_empty());
    assert_eq!(setup.world().reloads, 0);
}

#[tokio::test(start_paused = true)]
async fn an_interface_with_another_file_is_left_alone() {
    let setup = setup();
    setup.write("60-mine.network", "[Match]\nName=eth0\n");
    setup.world().simulation.reload();
    assert_eq!(
        setup.changes.set_wired(&auto()).await,
        Err(Error::ManagedElsewhere)
    );
    assert_eq!(setup.names(), ["60-mine.network"]);
}

#[tokio::test(start_paused = true)]
async fn midgards_file_for_another_name_counts_as_another_file() {
    let setup = setup();
    setup
        .world()
        .simulation
        .devices
        .get_mut("eth0")
        .unwrap()
        .network_file = Some(format!(
        "{}/50-midgard-wired-enp1s0.network",
        setup.folder.display()
    ));
    assert_eq!(
        setup.changes.set_wired(&auto()).await,
        Err(Error::ManagedElsewhere)
    );
}

#[tokio::test(start_paused = true)]
async fn a_default_file_of_the_system_may_be_replaced() {
    let setup = setup();
    {
        let mut world = setup.world();
        world.simulation.default_file = Some("/usr/lib/systemd/network/89-ether.network".into());
        world.simulation.reload();
    }
    setup.changes.set_wired(&auto()).await.unwrap();
    setup.changes.remove_wired(&eth0()).await.unwrap();
    assert_eq!(setup.network_file("eth0").unwrap(), "89-ether.network");
}

#[tokio::test(start_paused = true)]
async fn a_file_that_wins_after_the_change_undoes_it() {
    let setup = setup();
    // An administrator's file that networkd has not read yet.
    setup.write("10-mine.network", "[Match]\nName=eth0\n");
    assert_eq!(
        setup.changes.set_wired(&auto()).await,
        Err(Error::ManagedElsewhere)
    );
    assert_eq!(setup.names(), ["10-mine.network"]);
    assert_eq!(setup.world().reloads, 2);
}

#[tokio::test(start_paused = true)]
async fn configuring_is_enough_when_an_address_may_come_later() {
    let setup = setup();
    setup.on_reload([OnReload::Reach("configuring")]);
    setup.changes.set_wired(&auto()).await.unwrap();

    // A fixed address must be there, if there is a cable.
    setup.on_reload([OnReload::Reach("configuring")]);
    assert_eq!(
        setup.changes.set_wired(&manual()).await,
        Err(Error::ApplyFailed)
    );
    setup
        .world()
        .simulation
        .devices
        .get_mut("eth0")
        .unwrap()
        .carrier = "no-carrier".into();
    setup.on_reload([OnReload::Reach("configuring")]);
    setup.changes.set_wired(&manual()).await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn a_failed_change_puts_the_old_file_back() {
    let setup = setup();
    setup.changes.set_wired(&manual()).await.unwrap();
    let old = setup.read(WIRED_FILE);

    for failure in [
        OnReload::Refuse(NetworkdError::Failed),
        OnReload::Reach("failed"),
    ] {
        setup.on_reload([failure]);
        assert_eq!(
            setup.changes.set_wired(&auto()).await,
            Err(Error::ApplyFailed)
        );
        assert_eq!(setup.read(WIRED_FILE), old);
        assert!(setup.world().on_reload.is_empty());
    }
}

#[tokio::test(start_paused = true)]
async fn a_failed_first_change_removes_the_new_file() {
    let setup = setup();
    // The unchanged answer of networkd to a file it cannot read.
    setup.on_reload([OnReload::Ignore]);
    assert_eq!(
        setup.changes.set_wired(&auto()).await,
        Err(Error::ApplyFailed)
    );
    assert!(setup.names().is_empty());
}

#[tokio::test(start_paused = true)]
async fn an_undo_that_fails_names_the_file() {
    let setup = setup();
    let failed = OnReload::Refuse(NetworkdError::Failed);
    setup.on_reload([failed, failed]);
    assert_eq!(
        setup.changes.set_wired(&auto()).await,
        Err(Error::UndoFailed(WIRED_FILE.into()))
    );
}

#[tokio::test(start_paused = true)]
async fn an_undo_keeps_a_file_that_someone_else_wrote_meanwhile() {
    let setup = setup();
    setup.changes.set_wired(&manual()).await.unwrap();
    setup.on_reload([OnReload::Overwrite(WIRED_FILE)]);
    assert_eq!(
        setup.changes.set_wired(&auto()).await,
        Err(Error::UndoFailed(WIRED_FILE.into()))
    );
    assert_eq!(setup.read(WIRED_FILE), "mine");
}

#[tokio::test(start_paused = true)]
async fn a_reload_waits_for_another_one() {
    let setup = setup();
    let busy = OnReload::Refuse(NetworkdError::AlreadyReloading);
    setup.on_reload([busy; 5]);
    setup.changes.set_wired(&auto()).await.unwrap();
    assert_eq!(setup.world().reloads, 6);
}

#[tokio::test(start_paused = true)]
async fn a_reload_does_not_wait_for_ever() {
    let setup = setup();
    setup.on_reload([OnReload::Refuse(NetworkdError::AlreadyReloading); 10_000]);
    let start = tokio::time::Instant::now();
    assert_eq!(
        setup.changes.set_wired(&auto()).await,
        Err(Error::UndoFailed(WIRED_FILE.into()))
    );
    // Ten seconds for the change and ten for its undo.
    let waited = start.elapsed();
    assert!(waited >= Duration::from_secs(20) && waited < Duration::from_secs(21));
}

#[tokio::test(start_paused = true)]
async fn other_and_edited_files_are_never_replaced_or_removed() {
    let setup = setup();
    setup.changes.set_wired(&auto()).await.unwrap();
    let edited = setup.edit(WIRED_FILE);
    assert_eq!(
        setup.changes.set_wired(&manual()).await,
        Err(Error::EditedByHand)
    );
    assert_eq!(
        setup.changes.remove_wired(&eth0()).await,
        Err(Error::EditedByHand)
    );
    assert_eq!(setup.read(WIRED_FILE), edited);

    let other = "[Match]\nName=eth0\n";
    setup.write(WIRED_FILE, other);
    assert_eq!(setup.changes.set_wired(&auto()).await, Err(Error::NotOurs));
    assert_eq!(
        setup.changes.remove_wired(&eth0()).await,
        Err(Error::NotOurs)
    );
    assert_eq!(setup.read(WIRED_FILE), other);
}

#[tokio::test(start_paused = true)]
async fn a_link_at_the_target_is_refused() {
    let setup = setup();
    let outside = setup.folder.parent().unwrap().join("outside");
    fs::write(&outside, "outside").unwrap();
    symlink(&outside, setup.folder.join(WIRED_FILE)).unwrap();
    assert_eq!(setup.changes.set_wired(&auto()).await, Err(Error::NotOurs));
    assert_eq!(
        setup.changes.remove_wired(&eth0()).await,
        Err(Error::NotOurs)
    );
    assert_eq!(fs::read_to_string(&outside).unwrap(), "outside");
}

#[tokio::test(start_paused = true)]
async fn removing_works_without_the_interface() {
    let setup = setup();
    setup.changes.set_wired(&auto()).await.unwrap();
    setup.world().simulation.devices.remove("eth0");
    setup.changes.remove_wired(&eth0()).await.unwrap();
    assert!(setup.names().is_empty());
}

#[tokio::test(start_paused = true)]
async fn removing_nothing_still_reloads() {
    // After a crash between the removal and the reload, networkd uses the deleted file.
    let setup = setup();
    setup.changes.set_wired(&auto()).await.unwrap();
    fs::remove_file(setup.folder.join(WIRED_FILE)).unwrap();
    assert_eq!(
        setup.changes.remove_wired(&eth0()).await,
        Err(Error::NotFound)
    );
    assert_eq!(setup.network_file("eth0"), None);
}

#[tokio::test(start_paused = true)]
async fn a_failed_removal_puts_the_file_back() {
    let setup = setup();
    setup.changes.set_wired(&auto()).await.unwrap();
    let old = setup.read(WIRED_FILE);
    for failure in [OnReload::Refuse(NetworkdError::Failed), OnReload::Ignore] {
        setup.on_reload([failure]);
        assert_eq!(
            setup.changes.remove_wired(&eth0()).await,
            Err(Error::ApplyFailed)
        );
        assert_eq!(setup.read(WIRED_FILE), old);
    }
}

#[tokio::test(start_paused = true)]
async fn nothing_is_written_without_networkd() {
    let setup = setup();
    setup.changes.set_wired(&auto()).await.unwrap();
    setup.world().running = false;
    let before = setup.names();
    let unavailable = Err(Error::NetworkdUnavailable);
    assert_eq!(setup.changes.set_wired(&manual()).await, unavailable);
    assert_eq!(setup.changes.remove_wired(&eth0()).await, unavailable);
    assert_eq!(setup.changes.set_hotspot(&wlan0()).await, unavailable);
    assert_eq!(setup.changes.remove_hotspot().await, unavailable);
    assert_eq!(setup.changes.add_vpn(&home_vpn()).await, unavailable);
    assert_eq!(setup.changes.remove_vpn(&home()).await, unavailable);
    assert_eq!(setup.names(), before);
    // Reading works.
    assert_eq!(setup.changes.list().unwrap().wired.len(), 1);
}

#[tokio::test(start_paused = true)]
async fn nothing_is_done_in_an_unsafe_folder() {
    let setup = setup();
    fs::set_permissions(&setup.folder, fs::Permissions::from_mode(0o777)).unwrap();
    let unsafe_folder = Err(Error::UnsafeFolder);
    assert_eq!(setup.changes.list(), Err(Error::UnsafeFolder));
    assert_eq!(setup.changes.set_wired(&auto()).await, unsafe_folder);
    assert_eq!(setup.changes.remove_wired(&eth0()).await, unsafe_folder);
    assert_eq!(setup.changes.set_hotspot(&wlan0()).await, unsafe_folder);
    assert_eq!(setup.changes.remove_hotspot().await, unsafe_folder);
    assert_eq!(setup.changes.add_vpn(&home_vpn()).await, unsafe_folder);
    assert_eq!(setup.changes.remove_vpn(&home()).await, unsafe_folder);
    assert!(setup.names().is_empty());
}

// The hotspot.

#[tokio::test(start_paused = true)]
async fn the_hotspot_wins_over_a_wifi_file_of_the_user() {
    let setup = setup();
    setup.write("25-wireless.network", "[Match]\nName=wl*\n");
    setup.world().simulation.reload();
    setup.changes.set_hotspot(&wlan0()).await.unwrap();
    assert_eq!(setup.network_file("wlan0").unwrap(), HOTSPOT_FILE);
    assert_eq!(setup.changes.list().unwrap().hotspot, Some(wlan0()));

    setup.changes.remove_hotspot().await.unwrap();
    assert_eq!(setup.network_file("wlan0").unwrap(), "25-wireless.network");
    assert_eq!(setup.names(), ["25-wireless.network"]);
    assert_eq!(setup.changes.remove_hotspot().await, Err(Error::NotFound));
}

#[tokio::test(start_paused = true)]
async fn a_hotspot_needs_wifi_in_access_point_mode() {
    let setup = setup();
    assert_eq!(
        setup.changes.set_hotspot(&eth0()).await,
        Err(Error::WrongInterfaceType)
    );
    let missing = InterfaceName::parse("wlan9").unwrap();
    assert_eq!(
        setup.changes.set_hotspot(&missing).await,
        Err(Error::NoSuchInterface)
    );
    setup
        .world()
        .simulation
        .devices
        .get_mut("wlan0")
        .unwrap()
        .access_point = false;
    assert_eq!(
        setup.changes.set_hotspot(&wlan0()).await,
        Err(Error::ManagedElsewhere)
    );
    assert!(setup.names().is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_file_that_sorts_before_the_hotspots_wins() {
    let setup = setup();
    setup.write("01-mine.network", "[Match]\nName=wlan0\n");
    assert_eq!(
        setup.changes.set_hotspot(&wlan0()).await,
        Err(Error::ManagedElsewhere)
    );
    assert_eq!(setup.names(), ["01-mine.network"]);
}

#[tokio::test(start_paused = true)]
async fn a_hotspot_moves_to_another_interface_or_stays() {
    let setup = setup();
    let wlan1 = InterfaceName::parse("wlan1").unwrap();
    setup.world().simulation.add("wlan1", "wlan", None);
    setup.changes.set_hotspot(&wlan0()).await.unwrap();
    // It is not in access point mode, so the old hotspot comes back.
    assert_eq!(
        setup.changes.set_hotspot(&wlan1).await,
        Err(Error::ManagedElsewhere)
    );
    assert_eq!(setup.changes.list().unwrap().hotspot, Some(wlan0()));
    setup
        .world()
        .simulation
        .devices
        .get_mut("wlan1")
        .unwrap()
        .access_point = true;
    setup.changes.set_hotspot(&wlan1).await.unwrap();
    assert_eq!(setup.changes.list().unwrap().hotspot, Some(wlan1));
}

#[tokio::test(start_paused = true)]
async fn an_edited_hotspot_file_stays_and_is_not_listed() {
    let setup = setup();
    setup.changes.set_hotspot(&wlan0()).await.unwrap();
    let edited = setup.edit(HOTSPOT_FILE);
    assert_eq!(
        setup.changes.remove_hotspot().await,
        Err(Error::EditedByHand)
    );
    assert_eq!(
        setup.changes.set_hotspot(&wlan0()).await,
        Err(Error::EditedByHand)
    );
    assert_eq!(setup.read(HOTSPOT_FILE), edited);
    assert_eq!(setup.changes.list().unwrap().hotspot, None);
}

#[tokio::test(start_paused = true)]
async fn a_failed_hotspot_removal_puts_the_file_back() {
    let setup = setup();
    setup.changes.set_hotspot(&wlan0()).await.unwrap();
    setup.on_reload([OnReload::Ignore]);
    assert_eq!(
        setup.changes.remove_hotspot().await,
        Err(Error::ApplyFailed)
    );
    assert_eq!(setup.changes.list().unwrap().hotspot, Some(wlan0()));
}

// WireGuard.

#[tokio::test(start_paused = true)]
async fn a_vpn_is_added_and_removed() {
    let setup = setup();
    setup.changes.add_vpn(&home_vpn()).await.unwrap();
    assert_eq!(setup.names(), [NETDEV_FILE, NETWORK_FILE]);
    let mode = |name| fs::metadata(setup.folder.join(name)).unwrap().mode() & 0o7777;
    assert_eq!(mode(NETDEV_FILE), 0o640);
    assert_eq!(mode(NETWORK_FILE), 0o644);
    assert!(setup.has_link("mwg-home"));

    let vpn = setup.changes.list().unwrap().vpns.remove(0);
    assert_eq!((vpn.name, vpn.state), (home(), State::Ok));
    assert_eq!(vpn.addresses, home_vpn().addresses);
    assert_eq!(vpn.dns, home_vpn().dns);
    assert!(vpn.peers[0].has_preshared_key);

    setup.changes.remove_vpn(&home()).await.unwrap();
    assert!(setup.names().is_empty());
    assert!(!setup.has_link("mwg-home"));
    assert_eq!(setup.world().deleted.len(), 1);
    assert_eq!(
        setup.changes.remove_vpn(&home()).await,
        Err(Error::NotFound)
    );
}

#[tokio::test(start_paused = true)]
async fn an_existing_vpn_or_interface_is_not_taken_over() {
    let setup = setup();
    setup.changes.add_vpn(&home_vpn()).await.unwrap();
    let before = setup.read(NETDEV_FILE);
    assert_eq!(
        setup.changes.add_vpn(&home_vpn()).await,
        Err(Error::AlreadyExists)
    );
    assert_eq!(setup.read(NETDEV_FILE), before);

    setup
        .world()
        .simulation
        .add("mwg-other", "wireguard", Some("wireguard"));
    assert_eq!(
        setup
            .changes
            .add_vpn(&vpn("other", &["10.8.0.0/24"], &[]))
            .await,
        Err(Error::AlreadyExists)
    );
    assert!(setup.has_link("mwg-other"));
}

#[tokio::test(start_paused = true)]
async fn only_one_vpn_takes_all_traffic() {
    let setup = setup();
    let wide = |name| vpn(name, &["0.0.0.0/0"], &[]);
    setup.changes.add_vpn(&wide("home")).await.unwrap();
    assert_eq!(
        setup.changes.add_vpn(&wide("b")).await,
        Err(Error::Conflict)
    );
    setup
        .changes
        .add_vpn(&vpn("c", &["10.7.0.0/24"], &[]))
        .await
        .unwrap();
    // It still counts after someone changed the file.
    setup.edit(NETDEV_FILE);
    assert_eq!(
        setup.changes.add_vpn(&wide("b")).await,
        Err(Error::Conflict)
    );
}

#[tokio::test(start_paused = true)]
async fn a_vpn_that_fails_leaves_nothing() {
    for failure in [
        OnReload::Refuse(NetworkdError::Failed),
        OnReload::Ignore,
        OnReload::Reach("failed"),
    ] {
        let setup = setup();
        setup.on_reload([failure]);
        assert_eq!(
            setup.changes.add_vpn(&home_vpn()).await,
            Err(Error::ApplyFailed),
            "{failure:?}"
        );
        assert!(setup.names().is_empty(), "{failure:?}");
        assert!(!setup.has_link("mwg-home"), "{failure:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_vpn_that_another_file_configures_is_undone() {
    let setup = setup();
    setup.write("10-mine.network", "[Match]\nName=mwg-*\n");
    assert_eq!(
        setup.changes.add_vpn(&home_vpn()).await,
        Err(Error::ManagedElsewhere)
    );
    assert_eq!(setup.names(), ["10-mine.network"]);
    assert!(!setup.has_link("mwg-home"));
}

#[tokio::test(start_paused = true)]
async fn an_undo_of_a_vpn_that_fails_names_the_files() {
    let setup = setup();
    setup.on_reload([OnReload::Reach("failed")]);
    setup.world().delete_fails = true;
    let error = setup.changes.add_vpn(&home_vpn()).await.unwrap_err();
    assert_eq!(
        error,
        Error::UndoFailed(format!("{NETDEV_FILE}, {NETWORK_FILE}"))
    );
    // The key is gone in any case.
    assert_eq!(setup.names(), [NETWORK_FILE]);
}

#[tokio::test(start_paused = true)]
async fn without_the_key_group_nothing_is_written() {
    let mut setup = setup();
    setup.changes.place.key_group = None;
    assert_eq!(
        setup.changes.add_vpn(&home_vpn()).await,
        Err(Error::WriteFailed)
    );
    assert!(setup.names().is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_key_file_that_cannot_be_written_takes_the_other_file_along() {
    let mut setup = setup();
    // A group that this user is not in, so the kernel refuses to give the file away.
    setup.changes.place.key_group = Some(0);
    assert_eq!(
        setup.changes.add_vpn(&home_vpn()).await,
        Err(Error::WriteFailed)
    );
    assert!(setup.names().is_empty());
    assert_eq!(setup.world().reloads, 0);
}

#[tokio::test(start_paused = true)]
async fn a_leftover_network_file_is_replaced() {
    let setup = setup();
    setup.changes.add_vpn(&home_vpn()).await.unwrap();
    setup.changes.remove_vpn(&home()).await.unwrap();
    // A crash after the first step of adding.
    let old = vpn_network(&vpn("home", &["10.1.0.0/24"], &[]));
    setup.write(NETWORK_FILE, &old);
    assert_eq!(setup.vpn_state(), Some(State::Incomplete));
    setup.changes.add_vpn(&home_vpn()).await.unwrap();
    assert_eq!(setup.vpn_state(), Some(State::Ok));
}

fn vpn_network(vpn: &Vpn) -> String {
    crate::settings::vpn_network_document(vpn)
        .render()
        .unwrap()
        .to_string()
}

#[tokio::test(start_paused = true)]
async fn a_leftover_file_with_an_edit_stays() {
    let setup = setup();
    setup.write(NETWORK_FILE, &(vpn_network(&home_vpn()) + "#mine\n"));
    assert_eq!(
        setup.changes.add_vpn(&home_vpn()).await,
        Err(Error::EditedByHand)
    );
    setup.write(NETWORK_FILE, "mine");
    assert_eq!(
        setup.changes.add_vpn(&home_vpn()).await,
        Err(Error::NotOurs)
    );
    assert_eq!(setup.read(NETWORK_FILE), "mine");
}

#[tokio::test(start_paused = true)]
async fn a_removal_can_be_finished_after_a_crash_at_any_step() {
    // 1: the key's file is gone. 2: and networkd knows. 3: and the interface is gone.
    for steps in 1..=3 {
        let setup = setup();
        setup.changes.add_vpn(&home_vpn()).await.unwrap();
        fs::remove_file(setup.folder.join(NETDEV_FILE)).unwrap();
        if steps >= 2 {
            setup.world().simulation.reload();
        }
        if steps == 3 {
            setup.world().simulation.devices.remove("mwg-home");
        }
        assert_eq!(setup.vpn_state(), Some(State::Incomplete), "{steps}");
        setup.changes.remove_vpn(&home()).await.unwrap();
        assert!(setup.names().is_empty(), "{steps}");
        assert!(!setup.has_link("mwg-home"), "{steps}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_removal_that_stops_never_brings_the_key_back() {
    let failed = OnReload::Refuse(NetworkdError::Failed);
    let setup = setup();
    setup.changes.add_vpn(&home_vpn()).await.unwrap();
    setup.on_reload([failed]);
    assert_eq!(
        setup.changes.remove_vpn(&home()).await,
        Err(Error::NotFinished)
    );
    assert_eq!(setup.names(), [NETWORK_FILE]);

    setup.world().delete_fails = true;
    assert_eq!(
        setup.changes.remove_vpn(&home()).await,
        Err(Error::NotFinished)
    );
    assert_eq!(setup.names(), [NETWORK_FILE]);

    setup.world().delete_fails = false;
    setup.changes.remove_vpn(&home()).await.unwrap();
    assert!(setup.names().is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_removal_deletes_no_interface_of_someone_else() {
    // Another kind of interface, and one that another file made.
    for foreign_file in [false, true] {
        let setup = setup();
        setup.write(NETWORK_FILE, &vpn_network(&home_vpn()));
        if foreign_file {
            setup.write(
                "10-mine.netdev",
                "[NetDev]\nName=mwg-home\nKind=wireguard\n",
            );
        } else {
            setup
                .world()
                .simulation
                .add("mwg-home", "ether", Some("dummy"));
        }
        assert_eq!(
            setup.changes.remove_vpn(&home()).await,
            Err(Error::NotFinished)
        );
        assert!(setup.world().deleted.is_empty());
        assert!(setup.has_link("mwg-home"));
    }
}

#[tokio::test(start_paused = true)]
async fn a_removal_ignores_an_alternative_name() {
    let setup = setup();
    setup.write(NETWORK_FILE, &vpn_network(&home_vpn()));
    setup
        .world()
        .simulation
        .add("wg0", "wireguard", Some("wireguard"))
        .alternative_name = Some("mwg-home".into());
    setup.changes.remove_vpn(&home()).await.unwrap();
    assert!(setup.has_link("wg0"));
}

#[tokio::test(start_paused = true)]
async fn a_vpn_with_an_edited_file_stays() {
    for file in [NETDEV_FILE, NETWORK_FILE] {
        let setup = setup();
        setup.changes.add_vpn(&home_vpn()).await.unwrap();
        setup.edit(file);
        assert_eq!(setup.vpn_state(), Some(State::Edited), "{file}");
        let entry = setup.changes.list().unwrap().vpns.remove(0);
        assert!(entry.addresses.is_empty() && entry.peers.is_empty() && entry.dns.is_empty());
        assert_eq!(
            setup.changes.remove_vpn(&home()).await,
            Err(Error::EditedByHand)
        );
        assert_eq!(setup.names(), [NETDEV_FILE, NETWORK_FILE]);
        // Someone else's file.
        setup.write(file, "mine");
        assert_eq!(setup.changes.remove_vpn(&home()).await, Err(Error::NotOurs));
        assert_eq!(setup.names(), [NETDEV_FILE, NETWORK_FILE]);
    }
}

// Listing.

#[tokio::test(start_paused = true)]
async fn the_list_leaves_out_what_is_not_midgards() {
    let setup = setup();
    setup.changes.set_wired(&auto()).await.unwrap();
    setup.edit(WIRED_FILE);
    setup.write("50-midgard-wired-eth1.network", "mine");
    setup.write("50-midgard-wg-other.netdev", "mine");
    setup.write(HOTSPOT_FILE, "mine");
    let saved = setup.changes.list().unwrap();
    assert_eq!(
        saved.wired,
        [WiredEntry {
            interface: eth0(),
            settings: None,
        }]
    );
    assert!(saved.vpns.is_empty());
    assert_eq!(saved.hotspot, None);
}
