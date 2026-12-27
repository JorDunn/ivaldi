//! Runs the helper for a trial: on a private bus, in a scratch folder, with stand-ins for
//! systemd-networkd and polkit. Every change is allowed, and no real interface changes.
//!
//! ```bash
//! mkdir -p /path/to/scratch
//! dbus-run-session -- sh -c 'cargo run -p ivaldi-network-helper --example dev-helper -- \
//!   --root /path/to/scratch --bus "$DBUS_SESSION_BUS_ADDRESS"'
//! ```
//!
//! It is not part of the installed program, which has no such options.

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

use network_helper::changes::Place;
use network_helper::service::{Setup, run};
use tokio::signal::unix::{SignalKind, signal};

use simulated::bus::{Shared, serve_networkd, serve_polkit};
use simulated::networkd::Simulation;

#[path = "../../simulated/mod.rs"]
#[allow(dead_code, reason = "the tests use more of it")]
mod simulated;

const USAGE: &str = "Usage: dev-helper --root FOLDER --bus ADDRESS";

#[derive(Debug, PartialEq, Eq)]
struct Options {
    root: PathBuf,
    bus: String,
}

fn parse(arguments: &[String], user: u32) -> Result<Options, String> {
    if user == 0 {
        return Err("This is for trials and does not run as root".into());
    }
    let [first, root, second, bus] = arguments else {
        return Err(USAGE.into());
    };
    if first != "--root" || second != "--bus" {
        return Err(USAGE.into());
    }
    let root = Path::new(root)
        .canonicalize()
        .map_err(|error| format!("Cannot use this root folder: {error}"))?;
    if root == Path::new("/") {
        return Err("The root folder must be a scratch folder, not /".into());
    }
    if bus.contains("system_bus_socket") {
        return Err("Use a private bus, not the system bus".into());
    }
    Ok(Options {
        root,
        bus: bus.clone(),
    })
}

async fn serve(options: Options) -> Result<(), Box<dyn std::error::Error>> {
    let folder = options.root.join("etc/systemd/network");
    std::fs::create_dir_all(&folder)?;

    let mut simulation = Simulation::new(folder.clone());
    simulation.add("eth0", "ether", None);
    simulation.add("wlan0", "wlan", None).access_point = true;
    simulation.reload();
    let world = Shared::new(simulation);
    let _networkd = serve_networkd(&options.bus, &world).await?;
    let _polkit = serve_polkit(&options.bus, &world).await?;

    let setup = Setup {
        bus: options.bus,
        place: Place {
            folder,
            owner: rustix::process::geteuid().as_raw(),
            key_group: Some(rustix::process::getegid().as_raw()),
            patience: Duration::from_secs(10),
        },
        idle: Duration::from_secs(60),
        last_calls: Duration::from_millis(50),
    };
    println!("Ready, with the interfaces eth0 and wlan0. Stop it with Ctrl+C.");
    let mut terminate = signal(SignalKind::terminate())?;
    loop {
        run(setup.clone(), world.clone()).await?;
        // The helper takes this signal too, so it has ended by now.
        let stop = tokio::time::timeout(Duration::from_millis(10), terminate.recv()).await;
        if stop.is_ok() {
            return Ok(());
        }
        // The system bus would start the helper again for the next call.
        println!("The helper exited and starts again.");
    }
}

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let user = rustix::process::geteuid().as_raw();
    let result = parse(&arguments, user).and_then(|options| {
        tokio::runtime::Runtime::new()
            .map_err(|error| error.to_string())?
            .block_on(serve(options))
            .map_err(|error| error.to_string())
    });
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::from(2)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn try_with(root: &str, bus: &str, user: u32) -> Result<Options, String> {
        parse(&["--root", root, "--bus", bus].map(String::from), user)
    }

    #[test]
    fn it_takes_a_scratch_folder_and_a_private_bus() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let options = try_with(root.to_str().unwrap(), "unix:path=/run/user/1/x", 1000);
        assert_eq!(options.unwrap().root, root);
    }

    #[test]
    fn it_refuses_the_real_system() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().to_str().unwrap();
        let bus = "unix:path=/run/user/1/x";
        assert!(try_with(root, bus, 0).is_err());
        assert!(try_with("/", bus, 1000).is_err());
        assert!(try_with("/tmp/..", bus, 1000).is_err());
        assert!(try_with(root, "unix:path=/run/dbus/system_bus_socket", 1000).is_err());
        assert!(parse(&[], 1000).is_err());
    }
}
