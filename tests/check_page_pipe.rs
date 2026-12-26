//! `ivaldi check-page` on a pipe, such as a named pipe or the `<(command)>` of a shell.
//! Every run here has a time limit, because the fault under test is a wait without end.

use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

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

const LIMIT: Duration = Duration::from_secs(30);

/// Longer than the command waits for a writer to open a pipe.
const SLOW: Duration = Duration::from_millis(2500);

fn named_pipe(dir: &Path) -> PathBuf {
    let pipe = dir.join("page.toml");
    let status = Command::new("mkfifo").arg(&pipe).status().unwrap();
    assert!(status.success());
    pipe
}

fn check_page(file: &Path) -> Child {
    Command::new(env!("CARGO_BIN_EXE_ivaldi"))
        .arg("check-page")
        .arg(file)
        .stdin(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap()
}

/// Waits for `child` to end, and returns its exit code and stderr.
fn finish(mut child: Child) -> (Option<i32>, String) {
    let start = Instant::now();
    while child.try_wait().unwrap().is_none() {
        if start.elapsed() > LIMIT {
            child.kill().unwrap();
            child.wait().unwrap();
            panic!("check-page did not end in {LIMIT:?}");
        }
        thread::sleep(Duration::from_millis(10));
    }
    let mut stderr = String::new();
    child
        .stderr
        .take()
        .unwrap()
        .read_to_string(&mut stderr)
        .unwrap();
    (child.wait().unwrap().code(), stderr)
}

/// Writes `VALID` in two parts, with a pause before each.
fn write_slowly(mut to: impl Write, pause: Duration) {
    let (first, rest) = VALID.split_at(VALID.len() / 2);
    for part in [first, rest] {
        thread::sleep(pause);
        to.write_all(part.as_bytes()).unwrap();
    }
}

#[test]
fn a_named_pipe_that_nothing_writes_to_exits_2_with_a_message() {
    let dir = tempfile::tempdir().unwrap();
    let pipe = named_pipe(dir.path());
    let (code, stderr) = finish(check_page(&pipe));
    assert_eq!(code, Some(2), "{stderr}");
    assert_eq!(stderr.lines().count(), 1, "{stderr}");
    assert!(stderr.contains(pipe.to_str().unwrap()), "{stderr}");
}

#[test]
fn a_named_pipe_with_a_slow_writer_is_read_to_its_end() {
    let dir = tempfile::tempdir().unwrap();
    let pipe = named_pipe(dir.path());
    let child = check_page(&pipe);
    // Opening to write waits until the command has the pipe open.
    let writer = thread::spawn(move || {
        let to = OpenOptions::new().write(true).open(pipe).unwrap();
        write_slowly(to, SLOW);
    });
    assert_eq!(finish(child), (Some(0), String::new()));
    writer.join().unwrap();
}

#[test]
fn a_writer_that_opens_the_named_pipe_a_little_later_is_waited_for() {
    let dir = tempfile::tempdir().unwrap();
    let pipe = named_pipe(dir.path());
    let child = check_page(&pipe);
    thread::sleep(Duration::from_millis(200));
    // The command may already have given up, and then this thread never ends. The
    // assertion below fails first in that case.
    let writer = thread::spawn(move || fs::write(pipe, VALID).unwrap());
    assert_eq!(finish(child), (Some(0), String::new()));
    writer.join().unwrap();
}

#[test]
fn an_unnamed_pipe_with_a_slow_writer_is_read_to_its_end() {
    let mut child = check_page(Path::new("/dev/stdin"));
    let to = child.stdin.take().unwrap();
    let writer = thread::spawn(move || write_slowly(to, SLOW));
    assert_eq!(finish(child), (Some(0), String::new()));
    writer.join().unwrap();
}

#[test]
fn an_unnamed_pipe_whose_writer_has_ended_is_still_read() {
    let mut child = check_page(Path::new("/dev/stdin"));
    child
        .stdin
        .take()
        .unwrap()
        .write_all(VALID.as_bytes())
        .unwrap();
    assert_eq!(finish(child), (Some(0), String::new()));
}

/// An empty file is invalid, and each of its problems names it.
#[track_caller]
fn assert_read_as_empty(file: &Path, (code, stderr): (Option<i32>, String)) {
    assert_eq!(code, Some(1), "{stderr}");
    let start = format!("{}:", file.display());
    assert!(!stderr.is_empty(), "no problem");
    assert!(
        stderr.lines().all(|line| line.starts_with(&start)),
        "{stderr}"
    );
}

#[test]
fn a_named_pipe_whose_writer_sends_nothing_is_an_empty_file() {
    for held in [Duration::ZERO, SLOW] {
        let dir = tempfile::tempdir().unwrap();
        let pipe = named_pipe(dir.path());
        let child = check_page(&pipe);
        let to = pipe.clone();
        let writer = thread::spawn(move || {
            let to = OpenOptions::new().write(true).open(to).unwrap();
            thread::sleep(held);
            drop(to);
        });
        assert_read_as_empty(&pipe, finish(child));
        writer.join().unwrap();
    }
}

#[test]
fn an_unnamed_pipe_whose_writer_sends_nothing_is_an_empty_file() {
    let file = Path::new("/dev/stdin");
    for held in [Duration::ZERO, SLOW] {
        let mut child = check_page(file);
        let to = child.stdin.take().unwrap();
        let writer = thread::spawn(move || {
            thread::sleep(held);
            drop(to);
        });
        assert_read_as_empty(file, finish(child));
        writer.join().unwrap();
    }
}
