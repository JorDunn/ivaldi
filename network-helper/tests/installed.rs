//! The installed program, and the files that install it.

use std::fs;
use std::path::Path;
use std::process::Command;

use network_helper::interface::BUS_NAME;
use network_helper::polkit::Action;

fn repo(path: &str) -> String {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    fs::read_to_string(root.join(path)).unwrap()
}

#[test]
fn the_program_takes_no_arguments() {
    for arguments in [&["--root", "/tmp"][..], &["--bus=x"], &["--help"], &[""]] {
        let output = Command::new(env!("CARGO_BIN_EXE_ivaldi-network-helper"))
            .args(arguments)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(2));
        let text = String::from_utf8(output.stderr).unwrap();
        assert!(text.contains("takes no arguments"), "{text}");
    }
}

#[test]
fn the_program_reads_no_environment_variable() {
    // It cannot run here to show this, because it would use the real system bus.
    fn check(folder: &Path) {
        for entry in fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                check(&path);
                continue;
            }
            let text = fs::read_to_string(&path).unwrap();
            // zbus reads the address of a bus from the environment in these.
            for call in [
                "env::var",
                "Builder::system",
                "Connection::system",
                "::session(",
            ] {
                assert!(!text.contains(call), "{call} in {}", path.display());
            }
        }
    }
    check(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"));
}

#[test]
fn the_package_installs_the_helper_and_not_the_example() {
    let package = repo("contrib/aur/PKGBUILD");
    for path in [
        "target/release/ivaldi-network-helper",
        "contrib/network-helper/midgard-network.service",
        "contrib/network-helper/io.nodetwo.Midgard.Network1.service",
        "contrib/network-helper/io.nodetwo.Midgard.Network1.conf",
        "contrib/network-helper/io.nodetwo.Midgard.Network1.policy",
    ] {
        assert!(package.contains(path), "{path}");
    }
    assert!(!package.contains("dev-helper") && !package.contains("examples"));
}

#[test]
fn the_files_agree_with_the_program() {
    let unit = repo("contrib/network-helper/midgard-network.service");
    assert!(unit.contains(&format!("\nBusName={BUS_NAME}\n")));
    assert!(unit.contains("\nExecStart=/usr/lib/ivaldi/ivaldi-network-helper\n"));
    // Without these, any local user could keep the helper from starting, and a missing
    // folder would give no `UnsafeFolder`.
    assert!(unit.contains("\nStartLimitIntervalSec=0\n"));
    assert!(unit.contains("\nReadWritePaths=-/etc/systemd/network\n"));

    let service = repo("contrib/network-helper/io.nodetwo.Midgard.Network1.service");
    assert!(service.contains(&format!("\nName={BUS_NAME}\n")));
    assert!(service.contains("\nSystemdService=midgard-network.service\n"));
    let bus = repo("contrib/network-helper/io.nodetwo.Midgard.Network1.conf");
    assert!(bus.contains(&format!("own=\"{BUS_NAME}\"")));
}

#[test]
fn the_policy_has_each_action_with_the_approved_answers() {
    let policy = repo("contrib/network-helper/io.nodetwo.Midgard.Network1.policy");
    let actions = [
        (Action::Read, "yes"),
        (Action::SetWired, "auth_admin_keep"),
        (Action::SetWireGuard, "auth_admin_keep"),
        (Action::SetHotspot, "auth_admin_keep"),
    ];
    assert_eq!(policy.matches("<action id=").count(), actions.len());
    for (action, active) in actions {
        let start = format!("<action id=\"{}\">", action.id());
        let rest = policy.split(&start).nth(1).unwrap();
        let entry = rest.split("</action>").next().unwrap();
        assert!(entry.contains("<allow_any>no</allow_any>"));
        assert!(entry.contains("<allow_inactive>no</allow_inactive>"));
        assert!(entry.contains(&format!("<allow_active>{active}</allow_active>")));
    }
}
