//! The contract of `ivaldi check-page <file>`: exit codes and the form of the messages.
//! Other repos' tests rely on it. `page_format.rs` tests the rules of the format.

use std::fs;
use std::path::Path;

use assert_cmd::Command;
use tempfile::TempDir;

const VALID: &str = r#"schema = 1
title = "Example"
table = "example"

[[section]]

[[section.control]]
type = "toggle"
key = "sounds"
label = "Play sounds"
default = true
"#;

/// A temporary folder with `contents` in `page.toml`.
fn folder_with(contents: impl AsRef<[u8]>) -> TempDir {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("page.toml"), contents).unwrap();
    dir
}

/// Runs `ivaldi check-page <args>` in `dir`, and returns the exit code and stderr.
fn check_page(dir: &Path, args: &[&str]) -> (Option<i32>, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_ivaldi"))
        .current_dir(dir)
        .arg("check-page")
        .args(args)
        .output()
        .unwrap();
    (out.status.code(), String::from_utf8(out.stderr).unwrap())
}

/// Splits `<file>:<line>: <message>` or `<file>: <message>`.
fn split_problem<'a>(file: &str, problem: &'a str) -> (Option<usize>, &'a str) {
    let rest = problem
        .strip_prefix(file)
        .and_then(|rest| rest.strip_prefix(':'))
        .unwrap_or_else(|| panic!("does not start with `{file}:`: {problem:?}"));
    let (line, message) = match rest.strip_prefix(' ') {
        Some(message) => (None, message),
        None => {
            let (line, message) = rest
                .split_once(": ")
                .unwrap_or_else(|| panic!("no message: {problem:?}"));
            let line = line
                .parse()
                .unwrap_or_else(|_| panic!("no line number: {problem:?}"));
            (Some(line), message)
        }
    };
    assert!(!message.trim().is_empty(), "empty message: {problem:?}");
    (line, message)
}

#[test]
fn a_valid_file_exits_0_and_writes_nothing_to_stderr() {
    let dir = folder_with(VALID);
    assert_eq!(
        check_page(dir.path(), &["page.toml"]),
        (Some(0), String::new())
    );
}

#[test]
fn the_complete_example_in_the_document_exits_0() {
    let document = include_str!("../docs/PAGE-FORMAT.md");
    let (_, rest) = document.split_once("\n## Complete example\n").unwrap();
    let (_, rest) = rest.split_once("```toml\n").unwrap();
    let (example, _) = rest.split_once("```").unwrap();
    let dir = folder_with(example);
    assert_eq!(
        check_page(dir.path(), &["page.toml"]),
        (Some(0), String::new())
    );
}

#[test]
fn an_invalid_file_exits_1_with_one_line_per_problem() {
    // No `title`, which has no line; a bad `table` on line 2; no `label` in the control
    // that starts on line 6.
    let dir = folder_with(
        r#"schema = 1
table = "a.b"

[[section]]

[[section.control]]
type = "toggle"
key = "sounds"
default = true
"#,
    );
    let (code, stderr) = check_page(dir.path(), &["page.toml"]);
    assert_eq!(code, Some(1), "{stderr}");
    assert!(stderr.ends_with('\n'), "{stderr:?}");

    let mut problems: Vec<_> = stderr
        .lines()
        .map(|problem| split_problem("page.toml", problem))
        .collect();
    problems.sort_unstable();
    let lines: Vec<_> = problems.iter().map(|(line, _)| *line).collect();
    assert_eq!(lines, [None, Some(2), Some(6)], "{stderr}");
    for ((_, message), key) in problems.iter().zip(["`title`", "`table`", "`label`"]) {
        assert!(message.contains(key), "{message:?} does not name {key}");
    }
}

#[test]
fn a_problem_names_the_file_as_it_was_given() {
    let dir = folder_with(VALID.replace("schema = 1", "schema = 0"));
    let absolute = dir.path().join("page.toml");
    for file in ["page.toml", "./page.toml", absolute.to_str().unwrap()] {
        let (code, stderr) = check_page(dir.path(), &[file]);
        assert_eq!(code, Some(1), "{stderr}");
        assert_eq!(stderr.lines().count(), 1, "{stderr}");
        assert_eq!(split_problem(file, stderr.trim_end()).0, Some(1));
    }
}

#[test]
fn a_file_that_is_not_toml_exits_1_with_a_line_number() {
    let dir = folder_with(VALID.replace("table = ", "table = = "));
    let (code, stderr) = check_page(dir.path(), &["page.toml"]);
    assert_eq!(code, Some(1), "{stderr}");
    assert_eq!(stderr.lines().count(), 1, "{stderr}");
    assert_eq!(
        split_problem("page.toml", stderr.trim_end()).0,
        Some(3),
        "{stderr}"
    );
}

#[test]
fn a_file_that_is_not_utf8_exits_1() {
    let mut contents = VALID.as_bytes().to_vec();
    contents.extend_from_slice(b"# \xff\n");
    let dir = folder_with(contents);
    let (code, stderr) = check_page(dir.path(), &["page.toml"]);
    assert_eq!(code, Some(1), "{stderr}");
    assert_eq!(stderr.lines().count(), 1, "{stderr}");
    split_problem("page.toml", stderr.trim_end());
}

#[test]
fn a_key_with_a_line_break_does_not_split_a_problem() {
    let dir = folder_with(format!("\"a\\nb\" = 1\n{VALID}"));
    let (code, stderr) = check_page(dir.path(), &["page.toml"]);
    assert_eq!(code, Some(1), "{stderr}");
    assert_eq!(stderr.lines().count(), 1, "{stderr}");
    assert_eq!(split_problem("page.toml", stderr.trim_end()).0, Some(1));
}

#[test]
fn a_missing_file_exits_2_with_a_message() {
    let dir = tempfile::tempdir().unwrap();
    let (code, stderr) = check_page(dir.path(), &["absent.toml"]);
    assert_eq!(code, Some(2), "{stderr}");
    assert!(stderr.contains("absent.toml"), "{stderr}");
}

#[test]
fn an_unreadable_file_exits_2_with_a_message() {
    // A folder cannot be read as a file, whatever user runs the test.
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir(dir.path().join("folder.toml")).unwrap();
    let (code, stderr) = check_page(dir.path(), &["folder.toml"]);
    assert_eq!(code, Some(2), "{stderr}");
    assert!(stderr.contains("folder.toml"), "{stderr}");
}

#[test]
fn no_file_or_extra_arguments_exit_2_with_a_message() {
    let dir = folder_with(VALID);
    for args in [
        &[][..],
        &["page.toml", "page.toml"][..],
        &["page.toml", "--extra"][..],
    ] {
        let (code, stderr) = check_page(dir.path(), args);
        assert_eq!(code, Some(2), "{args:?}: {stderr}");
        assert!(!stderr.trim().is_empty(), "{args:?}");
    }
}

#[test]
fn the_check_needs_no_display_and_leaves_user_settings_alone() {
    let dir = folder_with(VALID);
    let home = tempfile::tempdir().unwrap();
    let config = home.path().join("midgard");
    fs::create_dir(&config).unwrap();
    // A program that reads these files reports an error, because they are not TOML.
    for name in ["config.toml", "theme.toml"] {
        fs::write(config.join(name), "not = = toml").unwrap();
    }

    let out = Command::new(env!("CARGO_BIN_EXE_ivaldi"))
        .env_clear()
        .env("HOME", home.path())
        .env("XDG_CONFIG_HOME", home.path())
        .env("XDG_DATA_HOME", home.path())
        .env("XDG_STATE_HOME", home.path())
        .env("XDG_CACHE_HOME", home.path())
        .env("MIDGARD_CONFIG_DIR", &config)
        .current_dir(dir.path())
        .args(["check-page", "page.toml"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(String::from_utf8(out.stderr).unwrap(), "");

    let names = |folder: &Path| {
        let mut names: Vec<_> = fs::read_dir(folder)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        names.sort();
        names
    };
    assert_eq!(names(home.path()), ["midgard"]);
    assert_eq!(names(&config), ["config.toml", "theme.toml"]);
    for name in ["config.toml", "theme.toml"] {
        assert_eq!(
            fs::read_to_string(config.join(name)).unwrap(),
            "not = = toml"
        );
    }
}

#[test]
fn a_file_name_with_a_line_break_still_gives_one_line_per_problem() {
    let name = "a\nb\rc\u{2028}d.toml";
    let shown = r"a\nb\rc\u{2028}d.toml";
    let dir = tempfile::tempdir().unwrap();
    // Two problems: no `title`, and a bad `schema` on line 1.
    let source = VALID
        .replace("schema = 1", "schema = 0")
        .replace("title = \"Example\"\n", "");
    fs::write(dir.path().join(name), source).unwrap();

    let (code, stderr) = check_page(dir.path(), &[name]);
    assert_eq!(code, Some(1), "{stderr:?}");
    assert!(!stderr.contains(['\r', '\u{2028}']), "{stderr:?}");
    let lines: Vec<_> = stderr
        .lines()
        .map(|problem| split_problem(shown, problem).0)
        .collect();
    assert_eq!(lines, [None, Some(1)], "{stderr:?}");
}

#[test]
fn a_missing_file_with_a_line_break_in_its_name_gives_one_line() {
    let dir = tempfile::tempdir().unwrap();
    let (code, stderr) = check_page(dir.path(), &["a\nb\r.toml"]);
    assert_eq!(code, Some(2), "{stderr:?}");
    assert_eq!(stderr.lines().count(), 1, "{stderr:?}");
    assert!(!stderr.contains('\r'), "{stderr:?}");
    assert!(stderr.contains(r"a\nb\r.toml"), "{stderr:?}");
}

#[test]
fn a_bad_step_start_exits_1_and_is_named() {
    let dir = folder_with(
        r#"schema = 2
title = "Example"
table = "example"

[[section]]

[[section.control]]
type = "integer"
key = "height"
label = "Height"
default = 48
step-start = 48
"#,
    );
    let (code, stderr) = check_page(dir.path(), &["page.toml"]);
    assert_eq!(code, Some(1), "{stderr}");
    assert_eq!(stderr.lines().count(), 1, "{stderr}");
    let (line, message) = split_problem("page.toml", stderr.trim_end());
    assert_eq!(line, Some(12), "{stderr}");
    assert!(message.contains("`step-start`"), "{stderr}");
}
