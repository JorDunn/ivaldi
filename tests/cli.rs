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
fn an_unknown_argument_fails_and_shows_the_usage() {
    for args in [&["wallpaper"][..], &["--version", "wallpaper"][..]] {
        let out = ivaldi(args);
        assert!(!out.status.success());
        assert!(out.stdout.is_empty());
        assert!(String::from_utf8_lossy(&out.stderr).contains("usage: ivaldi"));
    }
}

#[test]
fn without_a_display_the_window_fails_and_says_why() {
    // Without these variables the program cannot reach the session that runs the test.
    let out = Command::new(env!("CARGO_BIN_EXE_ivaldi"))
        .env_clear()
        .output()
        .expect("ivaldi runs");
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("needs a Wayland display"));
}
