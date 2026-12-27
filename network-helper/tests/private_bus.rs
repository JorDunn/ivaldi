//! The whole helper on a private bus, with a scratch folder and stand-ins for networkd and
//! polkit. Nothing here touches the computer's own bus, `/etc` or network.

use std::collections::HashMap;
use std::fs;
use std::io::{BufRead, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::Duration;

use network_helper::changes::Place;
use network_helper::polkit::{Action, Answer, Authority, Polkit, Question};
use network_helper::service::{Setup, run, run_until};
use tokio::sync::{Notify, oneshot};
use tokio::task::JoinHandle;
use tokio::time::timeout;
use zbus::Connection;
use zbus::proxy::MethodFlags;
use zbus::zvariant::{DynamicDeserialize, DynamicType};

use simulated::bus::{Rule, Shared, serve_networkd, serve_polkit};
use simulated::networkd::Simulation;

#[path = "../simulated/mod.rs"]
#[allow(dead_code, reason = "the example and the unit tests use more of it")]
mod simulated;

const KEY: &str = "AQIDBAUGBwgJCgsMDQ4PEBESExQVFhcYGRobHB0eHyA=";
const PSK: &str = "/wIDBAUGBwgJCgsMDQ4PEBESExQVFhcYGRobHB0eHyA=";
const PEER_KEY: &str = "7gIDBAUGBwgJCgsMDQ4PEBESExQVFhcYGRobHB0eHyA=";

const MIDGARD: &str = "io.nodetwo.Midgard.Network1";
const DENIED: &str = "org.freedesktop.DBus.Error.AccessDenied";
const LONG: Duration = Duration::from_secs(60);
const LAST_CALLS: Duration = Duration::from_millis(50);

type Ip<'a> = (&'a str, Vec<&'a str>, &'a str);
type Peer<'a> = (&'a str, &'a str, &'a str, Vec<&'a str>, u16);
type IpOut = (String, Vec<String>, String);
type WiredOut = (String, IpOut, IpOut, Vec<String>, String);
type PeerOut = (String, String, Vec<String>, u16, bool);
type VpnOut = (
    String,
    String,
    Vec<String>,
    Vec<String>,
    Vec<PeerOut>,
    String,
);
type Saved = (Vec<WiredOut>, Vec<VpnOut>, String);

/// A bus of our own, which ends with the test.
struct Bus {
    daemon: Child,
    address: String,
    temp: tempfile::TempDir,
}

impl Bus {
    fn start() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let config = temp.path().join("bus.conf");
        fs::write(
            &config,
            format!(
                "<busconfig><type>session</type><listen>unix:dir={}</listen>\
                 <auth>EXTERNAL</auth><policy context=\"default\"><allow send_destination=\"*\"/>\
                 <allow own=\"*\"/><allow eavesdrop=\"false\"/></policy></busconfig>",
                temp.path().display()
            ),
        )
        .unwrap();
        let mut daemon = Command::new("dbus-daemon")
            .arg(format!("--config-file={}", config.display()))
            .args(["--nofork", "--print-address=1"])
            .stdout(Stdio::piped())
            .spawn()
            .expect("these tests need `dbus-daemon`");
        let mut address = String::new();
        BufReader::new(daemon.stdout.take().unwrap())
            .read_line(&mut address)
            .unwrap();
        Self {
            daemon,
            address: address.trim().to_owned(),
            temp,
        }
    }
}

impl Drop for Bus {
    fn drop(&mut self) {
        let _ = self.daemon.kill();
        let _ = self.daemon.wait();
    }
}

struct Trial {
    folder: PathBuf,
    world: Shared,
    helper: JoinHandle<zbus::Result<()>>,
    networkd: Connection,
    polkit: Connection,
    caller: Connection,
    bus: Bus,
}

impl Trial {
    async fn start(idle: Duration) -> Self {
        Self::start_with(idle, LAST_CALLS, |setup, world| {
            tokio::spawn(run(setup, world))
        })
        .await
    }

    /// Starts a helper as the program does: in a runtime of its own, which ends with it. So
    /// an answer that was not sent by then is never sent. It stops when `stop` is used.
    async fn start_stoppable(idle: Duration, last_calls: Duration) -> (Self, oneshot::Sender<()>) {
        let (stop, stopped) = oneshot::channel();
        let trial = Self::start_with(idle, last_calls, |setup, world| {
            tokio::task::spawn_blocking(move || {
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .unwrap();
                runtime.block_on(run_until(setup, world, async move {
                    // A test that fails drops the sender, which stops the helper too.
                    let _ = stopped.await;
                }))
            })
        })
        .await;
        (trial, stop)
    }

    async fn start_with(
        idle: Duration,
        last_calls: Duration,
        helper: impl FnOnce(Setup, Shared) -> JoinHandle<zbus::Result<()>>,
    ) -> Self {
        let bus = Bus::start();
        let folder = bus.temp.path().canonicalize().unwrap().join("network");
        fs::create_dir(&folder).unwrap();
        fs::set_permissions(&folder, fs::Permissions::from_mode(0o755)).unwrap();

        let mut simulation = Simulation::new(folder.clone());
        simulation.add("eth0", "ether", None);
        simulation.add("wlan0", "wlan", None).access_point = true;
        let world = Shared::new(simulation);
        let networkd = serve_networkd(&bus.address, &world).await.unwrap();
        let polkit = serve_polkit(&bus.address, &world).await.unwrap();

        let setup = Setup {
            bus: bus.address.clone(),
            place: Place {
                folder: folder.clone(),
                owner: rustix::process::geteuid().as_raw(),
                key_group: Some(rustix::process::getegid().as_raw()),
                patience: Duration::from_secs(1),
            },
            idle,
            last_calls,
        };
        let caller = connect(&bus).await;
        let helper = helper(setup, world.clone());
        let trial = Self {
            folder,
            world,
            helper,
            networkd,
            polkit,
            caller,
            bus,
        };
        for _ in 0..500 {
            if trial.is_on_the_bus().await {
                return trial;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("the helper did not start");
    }

    async fn is_on_the_bus(&self) -> bool {
        let bus = zbus::fdo::DBusProxy::new(&self.caller).await.unwrap();
        bus.name_has_owner(MIDGARD.try_into().unwrap())
            .await
            .unwrap()
    }

    async fn call<A, R>(&self, method: &str, arguments: &A) -> Result<R, Failure>
    where
        A: serde::Serialize + DynamicType + Sync,
        R: for<'d> DynamicDeserialize<'d>,
    {
        call(&self.caller, method, arguments, false).await
    }

    async fn set_wired(&self) -> Result<(), Failure> {
        self.call("SetWired", &wired()).await
    }

    async fn add_vpn(&self, private_key: &str) -> Result<String, Failure> {
        self.call("AddWireGuard", &vpn(private_key)).await
    }

    fn names(&self) -> Vec<String> {
        let mut names: Vec<_> = fs::read_dir(&self.folder)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    fn read(&self, name: &str) -> String {
        fs::read_to_string(self.folder.join(name)).unwrap()
    }

    /// The actions that polkit was asked about since the last time.
    fn asked(&self) -> Vec<String> {
        let asked = std::mem::take(&mut self.world.lock().asked);
        asked
            .into_iter()
            .map(|asked| asked.action.rsplit('.').next().unwrap().to_owned())
            .collect()
    }

    /// Waits until polkit was asked this many times.
    async fn wait_for_questions(&self, count: usize) {
        for _ in 0..500 {
            if self.world.lock().asked.len() >= count {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("polkit was not asked");
    }

    async fn exits(&mut self) -> bool {
        match timeout(Duration::from_secs(5), &mut self.helper).await {
            Ok(result) => {
                result.unwrap().unwrap();
                true
            }
            Err(_) => false,
        }
    }
}

async fn connect(bus: &Bus) -> Connection {
    zbus::connection::Builder::address(bus.address.as_str())
        .unwrap()
        .build()
        .await
        .unwrap()
}

/// An error's name and text.
#[derive(Debug, PartialEq, Eq)]
struct Failure(String, String);

impl Failure {
    fn is(&self, name: &str) -> bool {
        self.0 == name || self.0 == format!("{MIDGARD}.Error.{name}")
    }
}

async fn call<A, R>(
    connection: &Connection,
    method: &str,
    arguments: &A,
    may_prompt: bool,
) -> Result<R, Failure>
where
    A: serde::Serialize + DynamicType + Sync,
    R: for<'d> DynamicDeserialize<'d>,
{
    call_to(connection, MIDGARD, method, arguments, may_prompt).await
}

async fn call_to<A, R>(
    connection: &Connection,
    destination: &str,
    method: &str,
    arguments: &A,
    may_prompt: bool,
) -> Result<R, Failure>
where
    A: serde::Serialize + DynamicType + Sync,
    R: for<'d> DynamicDeserialize<'d>,
{
    let proxy = zbus::Proxy::new(
        connection,
        destination,
        "/io/nodetwo/Midgard/Network1",
        MIDGARD,
    )
    .await
    .unwrap();
    let flags = if may_prompt {
        MethodFlags::AllowInteractiveAuth.into()
    } else {
        Default::default()
    };
    match timeout(
        Duration::from_secs(20),
        proxy.call_with_flags(method, flags, arguments),
    )
    .await
    .expect("no answer")
    {
        Ok(answer) => Ok(answer.unwrap()),
        Err(zbus::Error::MethodError(name, text, _)) => {
            Err(Failure(name.to_string(), text.unwrap_or_default()))
        }
        Err(error) => panic!("{error}"),
    }
}

fn wired() -> (&'static str, Ip<'static>, Ip<'static>, Vec<&'static str>) {
    (
        "eth0",
        ("manual", vec!["192.0.2.5/24"], "192.0.2.1"),
        ("auto", vec![], ""),
        vec!["192.0.2.53"],
    )
}

type VpnIn<'a> = (
    &'a str,
    &'a str,
    u16,
    Vec<&'a str>,
    Vec<&'a str>,
    Vec<Peer<'a>>,
);

fn vpn(private_key: &str) -> VpnIn<'_> {
    (
        "home",
        private_key,
        0,
        vec!["10.9.0.2/32"],
        vec!["10.9.0.1"],
        vec![(
            PEER_KEY,
            PSK,
            "vpn.example.org:51820",
            vec!["10.9.0.0/24"],
            25,
        )],
    )
}

#[tokio::test]
async fn each_change_is_made_and_can_be_read_back() {
    let trial = Trial::start(LONG).await;
    let empty: Saved = trial.call("List", &()).await.unwrap();
    assert_eq!(empty, Saved::default());

    trial.set_wired().await.unwrap();
    let name = "50-midgard-wired-eth0.network";
    let text = trial.read(name);
    let (mark, body) = text.split_once('\n').unwrap();
    assert!(mark.starts_with("# midgard-network 1 sha256="));
    assert!(body.contains("\nAddress=192.0.2.5/24\nGateway=192.0.2.1\nDNS=192.0.2.53\n"));

    let () = trial.call("SetHotspot", &("wlan0",)).await.unwrap();
    assert!(
        trial
            .read("05-midgard-hotspot.network")
            .contains("\nWLANInterfaceType=ap\n")
    );

    let saved: Saved = trial.call("List", &()).await.unwrap();
    let text = |text: &str| text.to_owned();
    assert_eq!(
        saved.0,
        [(
            text("eth0"),
            (
                text("manual"),
                vec![text("192.0.2.5/24")],
                text("192.0.2.1")
            ),
            (text("auto"), vec![], text("")),
            vec![text("192.0.2.53")],
            text("ok"),
        )]
    );
    assert_eq!(saved.2, "wlan0");

    let () = trial.call("SetHotspot", &("",)).await.unwrap();
    let () = trial.call("RemoveWired", &("eth0",)).await.unwrap();
    assert!(trial.names().is_empty());
    assert_eq!(
        trial.asked(),
        [
            "read",
            "set-wired",
            "set-hotspot",
            "read",
            "set-hotspot",
            "set-wired"
        ]
    );
}

#[tokio::test]
async fn a_vpn_is_saved_and_its_secrets_never_come_back() {
    // Two helpers: the first exits after it had the key.
    let mut trial = Trial::start(LONG).await;
    assert_eq!(trial.add_vpn(KEY).await.unwrap(), "mwg-home");
    let netdev = trial.read("50-midgard-wg-home.netdev");
    assert!(netdev.contains(&format!("\nPrivateKey={KEY}\n")));
    assert!(netdev.contains(&format!("\nPresharedKey={PSK}\n")));
    let file = fs::metadata(trial.folder.join("50-midgard-wg-home.netdev")).unwrap();
    assert_eq!(file.permissions().mode() & 0o7777, 0o640);
    assert_eq!(trial.asked(), ["set-wireguard"]);
    assert!(trial.exits().await);

    let setup = Setup {
        bus: trial.bus.address.clone(),
        place: Place {
            folder: trial.folder.clone(),
            owner: rustix::process::geteuid().as_raw(),
            key_group: None,
            patience: Duration::from_secs(1),
        },
        idle: LONG,
        last_calls: LAST_CALLS,
    };
    trial.helper = tokio::spawn(run(setup, trial.world.clone()));
    while !trial.is_on_the_bus().await {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let saved: Saved = trial.call("List", &()).await.unwrap();
    let (name, interface, addresses, dns, peers, state) = &saved.1[0];
    assert_eq!((name.as_str(), interface.as_str()), ("home", "mwg-home"));
    assert_eq!(
        (&addresses[0][..], &dns[0][..]),
        ("10.9.0.2/32", "10.9.0.1")
    );
    assert_eq!(state, "ok");
    assert_eq!(peers[0].0, PEER_KEY);
    assert!(peers[0].4, "it has a preshared key");
    let shown = format!("{saved:?}");
    assert!(!shown.contains(KEY) && !shown.contains(PSK));

    let () = trial.call("RemoveWireGuard", &("home",)).await.unwrap();
    assert!(trial.names().is_empty());
    assert!(!trial.world.lock().networkd.devices.contains_key("mwg-home"));
}

#[tokio::test]
async fn the_interface_describes_itself_as_in_the_design() {
    let trial = Trial::start(LONG).await;
    let proxy = zbus::fdo::IntrospectableProxy::builder(&trial.caller)
        .destination(MIDGARD)
        .unwrap()
        .path("/io/nodetwo/Midgard/Network1")
        .unwrap()
        .build()
        .await
        .unwrap();
    let xml = proxy.introspect().await.unwrap();
    let own = xml
        .split("<interface name=\"io.nodetwo.Midgard.Network1\">")
        .nth(1)
        .unwrap()
        .split("</interface>")
        .next()
        .unwrap();
    let mut methods = Vec::new();
    for method in own.split("<method name=\"").skip(1) {
        let name = method.split('"').next().unwrap();
        let types = |direction: &str| -> String {
            method
                .lines()
                .filter(|line| line.contains(&format!("direction=\"{direction}\"")))
                .map(|line| {
                    line.split("type=\"")
                        .nth(1)
                        .unwrap()
                        .split('"')
                        .next()
                        .unwrap()
                })
                .collect()
        };
        methods.push(format!("{name}({}) -> {}", types("in"), types("out")));
    }
    methods.sort();
    assert_eq!(
        methods,
        [
            "AddWireGuard(ssqasasa(sssasq)) -> s",
            "List() -> a(s(sass)(sass)ass)a(ssasasa(ssasqb)s)s",
            "RemoveWireGuard(s) -> ",
            "RemoveWired(s) -> ",
            "SetHotspot(s) -> ",
            "SetWired(s(sass)(sass)as) -> ",
        ]
    );
    assert!(!own.contains("<signal") && !own.contains("<property"));
}

#[tokio::test]
async fn nothing_happens_without_polkits_yes() {
    let trial = Trial::start(LONG).await;
    fs::write(trial.folder.join("10-mine.network"), "mine").unwrap();

    trial.world.lock().rule = Rule::Refuse;
    let refused = |result: Result<(), Failure>| assert!(result.unwrap_err().is(DENIED));
    refused(trial.set_wired().await);
    refused(trial.call("RemoveWired", &("eth0",)).await);
    refused(trial.add_vpn(KEY).await.map(drop));
    refused(trial.call("RemoveWireGuard", &("home",)).await);
    refused(trial.call("SetHotspot", &("wlan0",)).await);
    refused(trial.call("SetHotspot", &("",)).await);
    refused(trial.call::<_, Saved>("List", &()).await.map(drop));

    // No polkit at all.
    trial.world.lock().rule = Rule::Allow;
    trial.polkit.close().await.unwrap();
    // `close` took the connection, so the name is gone from the bus.
    let caller = connect(&trial.bus).await;
    refused(call(&caller, "SetWired", &wired(), true).await);
    assert_eq!(trial_names(&trial.folder), ["10-mine.network"]);
}

fn trial_names(folder: &std::path::Path) -> Vec<String> {
    fs::read_dir(folder)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect()
}

#[tokio::test]
async fn a_prompt_needs_the_callers_consent() {
    let trial = Trial::start(LONG).await;
    trial.world.lock().rule = Rule::Password;
    let error = trial.set_wired().await.unwrap_err();
    assert!(error.is("org.freedesktop.DBus.Error.InteractiveAuthorizationRequired"));
    assert!(trial.names().is_empty());

    let () = call(&trial.caller, "SetWired", &wired(), true)
        .await
        .unwrap();
    let asked = trial.world.lock().asked.clone();
    let caller = trial.caller.unique_name().unwrap().to_string();
    assert!(asked.iter().all(|asked| asked.caller == caller));
    assert_eq!(
        asked
            .iter()
            .map(|asked| asked.may_prompt)
            .collect::<Vec<_>>(),
        [false, true]
    );
}

#[tokio::test]
async fn polkit_learns_the_name_and_never_a_key() {
    let trial = Trial::start(LONG).await;
    trial.set_wired().await.unwrap();
    let () = trial.call("SetHotspot", &("wlan0",)).await.unwrap();
    trial.add_vpn(KEY).await.unwrap();
    let asked = trial.world.lock().asked.clone();
    let details = |key: &str, value: &str| HashMap::from([(key.to_owned(), value.to_owned())]);
    assert_eq!(asked[0].details, details("interface", "eth0"));
    assert_eq!(asked[1].details, details("interface", "wlan0"));
    assert_eq!(asked[2].details, details("vpn", "home"));
}

#[tokio::test]
async fn a_hostile_value_stops_before_polkit_and_is_not_repeated() {
    let trial = Trial::start(LONG).await;
    let none: Vec<&str> = vec![];
    let auto = ("auto", none.clone(), "");
    let mut errors = Vec::new();
    for hostile in ["../../passwd", "eth0\n[Match]", "eth0/", ".", ""] {
        let arguments = (hostile, &auto, &auto, &none);
        errors.push(trial.call::<_, ()>("SetWired", &arguments).await);
        errors.push(trial.call("RemoveWired", &(hostile,)).await);
        errors.push(trial.call("RemoveWireGuard", &(hostile,)).await);
        if !hostile.is_empty() {
            errors.push(trial.call("SetHotspot", &(hostile,)).await);
        }
    }
    let line = "192.0.2.53\nDomains=~.";
    let arguments = ("eth0", &auto, &auto, vec![line]);
    errors.push(trial.call("SetWired", &arguments).await);
    let manual = ("manual", vec!["192.0.2.5/24"], "192.0.2.1\n[Route]");
    errors.push(
        trial
            .call("SetWired", &("eth0", manual, &auto, &none))
            .await,
    );
    let off = ("off", none.clone(), "");
    errors.push(trial.call("SetWired", &("eth0", &off, &off, &none)).await);

    for secret in ["my-secret", &format!("{KEY}\n"), &format!("@{}", &KEY[1..])] {
        errors.push(trial.add_vpn(secret).await.map(drop));
        let mut arguments = vpn(KEY);
        arguments.5[0].1 = secret;
        errors.push(
            trial
                .call::<_, String>("AddWireGuard", &arguments)
                .await
                .map(drop),
        );
    }
    let mut arguments = vpn(KEY);
    arguments.5[0].2 = "vpn.example.org\n[WireGuardPeer]:1";
    errors.push(
        trial
            .call::<_, String>("AddWireGuard", &arguments)
            .await
            .map(drop),
    );

    for error in errors {
        let error = error.unwrap_err();
        assert!(error.is("InvalidValue"), "{error:?}");
        for part in ["passwd", "\n", "secret", &KEY[1..20], "Domains"] {
            assert!(!error.1.contains(part), "{error:?}");
        }
    }
    // Arguments of the wrong type.
    let error = trial
        .call::<_, String>("AddWireGuard", &("home", KEY))
        .await
        .unwrap_err();
    assert!(!error.1.contains(KEY));

    assert!(trial.asked().is_empty());
    assert!(trial.names().is_empty());
}

#[tokio::test]
async fn a_connection_with_an_open_prompt_is_busy() {
    let trial = Trial::start(LONG).await;
    let answered = Arc::new(Notify::new());
    trial.world.lock().rule = Rule::Wait(Arc::clone(&answered));
    let caller = trial.caller.clone();
    let first =
        tokio::spawn(async move { call::<_, ()>(&caller, "SetWired", &wired(), true).await });
    trial.wait_for_questions(1).await;

    // Also for a call that only reads.
    let error = trial.call::<_, Saved>("List", &()).await.unwrap_err();
    assert!(error.is("Busy"));
    // Another connection gets its turn.
    trial.world.lock().rule = Rule::Allow;
    let other = connect(&trial.bus).await;
    let _: Saved = call(&other, "List", &(), false).await.unwrap();

    answered.notify_one();
    first.await.unwrap().unwrap();
    let _: Saved = trial.call("List", &()).await.unwrap();
}

#[tokio::test]
async fn one_user_can_only_fill_four_places() {
    let trial = Trial::start(LONG).await;
    trial.world.lock().rule = Rule::Wait(Arc::new(Notify::new()));
    let mut waiting = Vec::new();
    for count in 1..=4 {
        let caller = connect(&trial.bus).await;
        waiting.push(tokio::spawn(async move {
            call::<_, Saved>(&caller, "List", &(), true).await
        }));
        trial.wait_for_questions(count).await;
    }
    let error = trial.call::<_, Saved>("List", &()).await.unwrap_err();
    assert!(error.is("Busy"));
    for call in waiting {
        call.abort();
    }
}

#[tokio::test]
async fn a_caller_that_leaves_during_the_prompt_changes_nothing() {
    let trial = Trial::start(LONG).await;
    let answered = Arc::new(Notify::new());
    trial.world.lock().rule = Rule::Wait(Arc::clone(&answered));
    let caller = connect(&trial.bus).await;
    let leaving = caller.clone();
    let open = tokio::spawn(async move {
        let _ = leaving
            .call_method(
                Some(MIDGARD),
                "/io/nodetwo/Midgard/Network1",
                Some(MIDGARD),
                "SetWired",
                &wired(),
            )
            .await;
    });
    trial.wait_for_questions(1).await;
    open.abort();
    caller.close().await.unwrap();
    for _ in 0..500 {
        if trial.world.lock().cancelled == 1 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(trial.world.lock().cancelled, 1);

    // The password comes too late.
    answered.notify_one();
    trial.world.lock().rule = Rule::Allow;
    let saved: Saved = trial.call("List", &()).await.unwrap();
    assert_eq!(saved, Saved::default());
    assert!(trial.names().is_empty());
}

#[tokio::test]
async fn a_caller_that_is_gone_already_gets_a_no() {
    let trial = Trial::start(LONG).await;
    let polkit = Polkit::new(connect(&trial.bus).await);
    let ask = async |caller: &str| {
        polkit
            .ask(Question {
                caller: caller.try_into().unwrap(),
                action: Action::Read,
                detail: None,
                may_prompt: false,
            })
            .await
    };
    assert_eq!(ask(":1.99999").await, Answer::No);
    assert!(trial.asked().is_empty());
    let there = trial.caller.unique_name().unwrap();
    assert_eq!(ask(there.as_str()).await, Answer::Yes);
}

#[tokio::test]
async fn networkd_is_needed_for_a_change_and_is_not_started() {
    let trial = Trial::start(LONG).await;
    let Trial {
        networkd, caller, ..
    } = &trial;
    networkd.clone().close().await.unwrap();
    let error = call::<_, ()>(caller, "SetWired", &wired(), false)
        .await
        .unwrap_err();
    assert!(error.is("NetworkdUnavailable"), "{error:?}");
    assert!(trial.names().is_empty());
    let _: Saved = trial.call("List", &()).await.unwrap();
}

#[tokio::test]
async fn the_helper_exits_early_only_after_an_allowed_key() {
    let mut trial = Trial::start(LONG).await;
    // None of these may end the helper: any local user can send them.
    for _ in 0..20 {
        assert!(trial.add_vpn("bad").await.unwrap_err().is("InvalidValue"));
    }
    trial.world.lock().rule = Rule::Refuse;
    assert!(trial.add_vpn(KEY).await.unwrap_err().is(DENIED));
    trial.world.lock().rule = Rule::Password;
    trial.add_vpn(KEY).await.unwrap_err();
    trial.world.lock().rule = Rule::Allow;
    trial.set_wired().await.unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!trial.helper.is_finished());

    // This one had a key in memory, whether it worked or not.
    fs::write(trial.folder.join("50-midgard-wg-home.netdev"), "mine").unwrap();
    assert!(trial.add_vpn(KEY).await.unwrap_err().is("NotOurs"));
    assert!(trial.exits().await);
    assert!(!trial.is_on_the_bus().await);
}

#[tokio::test]
async fn an_early_exit_waits_for_the_other_calls() {
    let mut trial = Trial::start(LONG).await;
    let answered = Arc::new(Notify::new());
    trial.world.lock().rule = Rule::Wait(Arc::clone(&answered));
    let other = connect(&trial.bus).await;
    let open = tokio::spawn(async move { call::<_, ()>(&other, "SetWired", &wired(), true).await });
    trial.wait_for_questions(1).await;

    trial.world.lock().rule = Rule::Allow;
    trial.add_vpn(KEY).await.unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!trial.helper.is_finished());
    answered.notify_one();
    open.await.unwrap().unwrap();
    assert!(trial.exits().await);
}

#[tokio::test]
async fn the_helper_exits_when_it_is_idle() {
    let mut trial = Trial::start(Duration::from_millis(300)).await;
    let _: Saved = trial.call("List", &()).await.unwrap();
    assert!(trial.exits().await);
    assert!(!trial.is_on_the_bus().await);
}

/// Under systemd the service is told to stop when the helper gives up its name, so this is
/// the usual order: the name goes, a last call is still there, and then the stop.
#[tokio::test]
async fn a_call_in_the_last_wait_is_answered_when_the_helper_is_told_to_stop() {
    let (mut trial, stop) =
        Trial::start_stoppable(Duration::from_millis(200), Duration::from_secs(2)).await;
    trial.world.lock().rule = Rule::Wait(Arc::new(Notify::new()));
    let bus = zbus::fdo::DBusProxy::new(&trial.caller).await.unwrap();
    let helper = bus
        .get_name_owner(MIDGARD.try_into().unwrap())
        .await
        .unwrap();
    timeout(Duration::from_secs(5), async {
        while trial.is_on_the_bus().await {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the helper kept its name");

    // It was sent while the helper had the name, as far as the caller knows.
    let caller = trial.caller.clone();
    let last = tokio::spawn(async move {
        call_to::<_, ()>(&caller, &helper, "SetWired", &wired(), true).await
    });
    trial.wait_for_questions(1).await;
    stop.send(()).unwrap();

    assert!(last.await.unwrap().unwrap_err().is("Busy"));
    assert!(trial.exits().await);
    assert!(trial.names().is_empty());
}

#[tokio::test]
async fn an_open_prompt_is_answered_when_the_helper_is_told_to_stop() {
    let (mut trial, stop) = Trial::start_stoppable(LONG, LAST_CALLS).await;
    trial.world.lock().rule = Rule::Wait(Arc::new(Notify::new()));
    let caller = trial.caller.clone();
    let prompted =
        tokio::spawn(async move { call::<_, ()>(&caller, "SetWired", &wired(), true).await });
    trial.wait_for_questions(1).await;
    stop.send(()).unwrap();

    assert!(prompted.await.unwrap().unwrap_err().is("Busy"));
    assert!(trial.exits().await);
    assert!(trial.names().is_empty());
}

#[tokio::test]
async fn a_change_that_runs_is_finished_and_answered_when_the_helper_is_told_to_stop() {
    let (mut trial, stop) = Trial::start_stoppable(LONG, LAST_CALLS).await;
    // networkd is not there yet, so the change runs until the test says so.
    trial.world.lock().networkd.state_after_reload = "pending".into();
    let caller = trial.caller.clone();
    let running =
        tokio::spawn(async move { call::<_, ()>(&caller, "SetWired", &wired(), false).await });
    timeout(Duration::from_secs(5), async {
        while trial.names().is_empty() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the change did not start");
    // A second call waits for the lock.
    let other = connect(&trial.bus).await;
    let waiting =
        tokio::spawn(async move { call::<_, ()>(&other, "SetHotspot", &("wlan0",), false).await });
    trial.wait_for_questions(2).await;
    stop.send(()).unwrap();
    // The name goes once the helper has taken note, and only then may the change end.
    timeout(Duration::from_secs(5), async {
        while trial.is_on_the_bus().await {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the helper kept its name");
    trial
        .world
        .lock()
        .networkd
        .devices
        .get_mut("eth0")
        .unwrap()
        .state = "configured".into();
    assert!(waiting.await.unwrap().unwrap_err().is("Busy"));

    running.await.unwrap().unwrap();
    assert!(trial.exits().await);
    assert_eq!(trial.names(), ["50-midgard-wired-eth0.network"]);
}
