//! What the menus say. A menu draws its words itself, so no search of the window finds them;
//! the window's tests use the page with the keyboard.

use std::fs;
use std::time::Duration;

use iced::advanced::subscription::into_recipes;
use iced::futures::executor::block_on;
use iced::futures::{StreamExt, stream};
use iced_test::runtime::{Action, task};
use tempfile::TempDir;

use super::*;

const LIMIT: Duration = Duration::from_secs(20);

const LAYOUT: usize = 0;
const TAP: usize = 6;
const DWT: usize = 7;
const SPEED: usize = 9;
const PROFILE: usize = 10;
const MOUSE_NATURAL: usize = 12;
const NUMLOCK: usize = 3;

/// The page with its settings, on a folder of its own.
fn open(config: &str, rules: Option<&str>) -> (TempDir, Store, Input) {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("config.toml"), config).unwrap();
    let list = dir.path().join("evdev.lst");
    if let Some(rules) = rules {
        fs::write(&list, rules).unwrap();
    }
    let store = Store::in_dir(dir.path());
    let mut page = Input::with_rules(&store, &Places::in_dir(dir.path()), list);
    for recipe in into_recipes(Page::subscription(&page.form)) {
        let mut events = recipe.stream(stream::pending().boxed());
        let first = block_on(events.next()).unwrap();
        let _ = page.update(Message::Form(first));
    }
    let opened = page.opened();
    finish(&mut page, opened);
    (dir, store, page)
}

fn finish(page: &mut Input, task: Task<Message>) {
    let actions = task::into_stream(task).expect("there is something to do");
    for action in block_on(actions.collect::<Vec<_>>()) {
        if let Action::Output(message) = action {
            let _ = page.update(message);
        }
    }
}

fn set_to(page: &mut Input, index: usize, value: Option<Value>) {
    let save = page.update(Message::Form(form::Message::Set(index, value)));
    finish(page, save);
}

#[test]
fn a_flag_is_on_off_or_not_set() {
    let (_dir, store, page) = open("[input.touchpad]\ntap = false\n", None);
    assert_eq!(
        page.form.menu(TAP),
        // Choosing "not set" would leave no block, so it is not off.
        (vec!["Not set", "On", "Off"], Some("Off"))
    );
    assert_eq!(page.form.menu(NUMLOCK).1, Some("Not set"));
    assert!(store.finish(LIMIT));
}

#[test]
fn not_set_says_what_it_does_while_the_block_has_another_value() {
    let (_dir, store, mut page) = open("", None);
    let said = |page: &Input| {
        [TAP, DWT, PROFILE, MOUSE_NATURAL].map(|at| page.form.menu(at).1.unwrap().to_owned())
    };
    assert_eq!(said(&page), ["Not set"; 4]);
    // A change that the page makes counts at once.
    set_to(&mut page, SPEED, Some(Value::Float(0.1)));
    assert_eq!(
        said(&page),
        [
            "Not set (off)",
            "Not set (off)",
            "Not set (niri's default)",
            "Not set"
        ]
    );
    // The one value of a block does not count against itself.
    set_to(&mut page, SPEED, None);
    set_to(&mut page, TAP, Some(Value::Boolean(true)));
    set_to(&mut page, TAP, None);
    assert_eq!(said(&page), ["Not set"; 4]);
    assert!(store.finish(LIMIT));
}

#[test]
fn the_installed_layouts_are_listed_by_name_with_us_first() {
    let rules = "! model\n  pc86 Generic\n\n! layout\n  al              Albanian\n  \
        de              German\n  us              English (US)\n  custom          A \
        user-defined custom Layout\n\n! variant\n  plisi           al: Albanian (Plisi)\n";
    let (_dir, store, page) = open("[input.keyboard]\nxkb.layout = \"de\"\n", Some(rules));
    assert_eq!(
        page.form.menu(LAYOUT),
        (
            vec![
                "Not set",
                "English (US) (us)",
                "Albanian (al)",
                "German (de)"
            ],
            Some("German (de)")
        )
    );
    assert!(store.finish(LIMIT));
}

#[test]
fn a_missing_or_strange_list_of_layouts_gives_none() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(layouts(&dir.path().join("none")), []);
    // Not a file.
    assert_eq!(layouts(dir.path()), []);
    let (_dir, store, page) = open("", None);
    assert_eq!(page.form.menu(LAYOUT), (vec!["Not set"], Some("Not set")));
    assert!(store.finish(LIMIT));
}

#[test]
fn the_list_is_read_once() {
    let (_dir, store, mut page) = open("", None);
    assert!(task::into_stream(page.opened()).is_none());
    assert!(store.finish(LIMIT));
}

#[test]
fn the_menus_list_the_words_of_niri_in_plain_language() {
    let (_dir, store, page) = open("", None);
    for (profile, scroll) in [(PROFILE, 11), (14, 15)] {
        assert_eq!(page.form.menu(profile).0, ["Not set", "Adaptive", "Flat"]);
        assert_eq!(
            page.form.menu(scroll).0,
            [
                "Not set",
                "No scrolling",
                "Two fingers",
                "Edge",
                "While a button is held"
            ]
        );
    }
    assert!(store.finish(LIMIT));
}

#[test]
fn a_list_of_layouts_that_is_a_pipe_is_not_opened() {
    let dir = tempfile::tempdir().unwrap();
    let pipe = dir.path().join("evdev.lst");
    let made = std::process::Command::new("mkfifo").arg(&pipe).status();
    assert!(made.unwrap().success());
    let (answer, wait) = std::sync::mpsc::channel();
    thread::spawn(move || answer.send(layouts(&pipe)));
    // Opening a pipe waits for a writer, which never comes.
    assert_eq!(wait.recv_timeout(LIMIT).expect("it does not wait"), []);
}

#[test]
fn only_the_first_part_of_a_very_large_list_of_layouts_is_read() {
    let dir = tempfile::tempdir().unwrap();
    let list = dir.path().join("evdev.lst");
    let filler = "! layout\n".len();
    let line = "  aa First\n";
    // Blank lines up to the limit, and one layout after it.
    let blank = "\n".repeat(MOST as usize - filler - line.len());
    fs::write(&list, format!("! layout\n{line}{blank}  zz Last\n")).unwrap();
    let found: Vec<_> = layouts(&list)
        .into_iter()
        .map(|layout| layout.value)
        .collect();
    assert_eq!(found, ["aa"]);
}
