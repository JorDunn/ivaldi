use std::process::{Command, Output};

fn ivaldi(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_ivaldi"))
        .args(args)
        .output()
        .expect("ivaldi runs")
}

#[test]
fn version_prints_name_and_version() {
    let out = ivaldi(&["--version"]);
    assert!(out.status.success());
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        concat!("ivaldi ", env!("CARGO_PKG_VERSION"), "\n")
    );
}

#[test]
fn anything_else_fails_and_says_why() {
    for args in [&[][..], &["wallpaper"][..]] {
        let out = ivaldi(args);
        assert!(!out.status.success());
        assert!(out.stdout.is_empty());
        assert!(String::from_utf8_lossy(&out.stderr).contains("no settings are implemented yet"));
    }
}
