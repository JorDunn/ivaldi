//! The Key bindings page in the whole window: what it saves, what it says about the user's
//! niri config, and the keyboard, on folders of its own. niri itself is never asked: a
//! stand-in knows the names of keys.

use std::fs;
use std::sync::{Arc, Mutex};

use iced::keyboard::Event as Keyboard;
use iced_test::selector::Candidate;
use ivaldi::niri::key_names::Judge;
use midgard_config::Config;
use midgard_config::niri::{Arg, KeyBindings as Shared};
use tempfile::TempDir;

use super::page_files::{LIMIT, Trial};
use super::*;
use crate::pages::KeyBindings;

const ADD: &str = "keys-add";
const EDITOR: &str = "keys-edit";
const NOTE: &str = "keys-edit-note";
const CAPTURE: &str = "keys-edit-capture";
/// The stops of the editor: the keys, the button that waits for a press, the menu of
/// actions and the name of the action. Then the arguments, where the action takes some, and
/// the buttons.
const KEYS: usize = 0;
const ACTION: usize = 3;
const ARGS: usize = 4;

const INCLUDE: &str = "include optional=true \"midgard.kdl\"\n";

fn row(at: usize) -> String {
    format!("keys-row-{at}")
}

/// Knows two names of one key, and no name with `foo` in it.
fn judge() -> Judge {
    Judge::new(|names| {
        let mut seen = Vec::new();
        Ok(names.iter().all(|name| {
            let key = match name.to_lowercase().as_str() {
                "prior" => "page_up".to_owned(),
                name => name.to_owned(),
            };
            let new = !seen.contains(&key) && !key.contains("foo");
            seen.push(key);
            new
        }))
    })
}

fn open_with(config: &str, niri: &str, judge: Judge) -> Trial {
    let dir: TempDir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("config.toml"), config).unwrap();
    fs::create_dir_all(dir.path().join("config/niri")).unwrap();
    fs::write(dir.path().join("config/niri/config.kdl"), niri).unwrap();
    let places = Places::in_dir(dir.path());
    let mut trial = Trial::with(dir, |store| {
        entry(KeyBindings::with_judge(store, &places, judge))
    });
    trial.open(0);
    trial.until("the settings", |trial| trial.shows("Add binding"));
    trial
}

pub(super) fn open(config: &str) -> Trial {
    open_with(config, INCLUDE, judge())
}

/// With these bindings in the user's niri config before Midgard's line. The page has read
/// them when it says `what`.
fn beside(config: &str, niri: &str, what: &str) -> Trial {
    let mut trial = open_with(config, &format!("{niri}\n{INCLUDE}"), judge());
    trial.until(what, |trial| says(trial, what));
    trial
}

fn says(trial: &Trial, part: &str) -> bool {
    trial
        .ui()
        .find(|target: Candidate<'_>| match target {
            Candidate::Text { content, .. } => content.contains(part).then_some(()),
            _ => None,
        })
        .is_ok()
}

fn loaded(trial: &Trial) -> Shared {
    assert!(trial.store.finish(LIMIT));
    let loaded = Config::in_dir(trial.dir.path()).load::<Shared>(Shared::TABLE);
    assert!(loaded.error.is_none(), "{:?}", loaded.error);
    loaded.settings
}

/// The bindings in the file: the keys, the action and its arguments.
fn bound(trial: &Trial) -> Vec<(String, &'static str, Vec<Arg>)> {
    let bindings = loaded(trial);
    assert_eq!(bindings.warnings, []);
    let list = bindings.list.into_iter();
    list.map(|each| {
        (
            each.written,
            each.action.name(),
            each.action.args().to_vec(),
        )
    })
    .collect()
}

fn one(keys: &str, action: &'static str) -> (String, &'static str, Vec<Arg>) {
    (keys.to_owned(), action, Vec::new())
}

/// Goes to the stop that is `tabs` after the first one of the container.
fn go(trial: &mut Trial, id: &str, tabs: usize) {
    trial.focus(id.to_owned());
    trial.redraw();
    for _ in 0..tabs {
        trial.tab();
    }
}

fn press(trial: &mut Trial, id: &str, tabs: usize) {
    go(trial, id, tabs);
    trial.window.key(Named::Enter);
    trial.redraw();
}

/// Replaces the text in a field of the editor, without leaving it.
fn write(trial: &mut Trial, tabs: usize, text: &str) {
    go(trial, EDITOR, tabs);
    let all = Key::Character("a".into());
    trial.window.key_with(all, Modifiers::CTRL);
    trial.window.key(Named::Backspace);
    trial.window.write(text);
    trial.redraw();
}

/// Presses the button of the editor with this label, with the keyboard.
fn button(trial: &mut Trial, label: &str) {
    let tabs = match (label, says(trial, "his action takes")) {
        ("Save", false) => ARGS,
        ("Save", true) | ("Cancel", false) => ARGS + 1,
        _ => ARGS + 2,
    };
    press(trial, EDITOR, tabs);
}

fn fill(trial: &mut Trial, keys: &str, action: &str) {
    write(trial, KEYS, keys);
    write(trial, ACTION, action);
}

fn add(trial: &mut Trial, keys: &str, action: &str) {
    press(trial, ADD, 0);
    fill(trial, keys, action);
    button(trial, "Save");
}

const CHANGE: usize = 0;
const REMOVE: usize = 1;

#[test]
fn bindings_are_listed_with_their_keys_and_action_and_none_are_said_to_be_unset() {
    let config = "[key-bindings]\n\"Mod+Q\" = { action = \"close-window\" }\n\
        \"Mod+T\" = { action = \"spawn\", args = [\"alacritty\", \"--title\", \"a b\"] }\n\
        \"Mod+3\" = { action = \"focus-workspace\", args = [3] }\n";
    let trial = open(config);
    for shown in [
        "Mod+Q",
        "close-window",
        "Mod+T",
        "spawn alacritty --title \"a b\"",
        "Mod+3",
        "focus-workspace 3",
    ] {
        assert!(trial.shows(shown), "{shown}");
    }
    assert!(!says(&trial, "No key bindings are set here"));
    assert_eq!(trial.config(), config);

    let trial = open("# mine\n");
    assert!(says(&trial, "No key bindings are set here"));
    assert_eq!(trial.config(), "# mine\n");
}

#[test]
fn a_binding_is_added_and_everything_else_in_the_file_stays() {
    let before = "# mine\n[panel]\nheight = 30 # tall\n\n[key-bindings]\n# why\n\
        \"Mod+Q\" = { action = \"close-window\" } # quit\n";
    let mut trial = open(before);
    add(&mut trial, "Mod+Shift+Slash", "toggle-overview");
    trial.assert_focus_in(&row(1));
    assert!(!trial.shows("Cancel"));
    press(&mut trial, ADD, 0);
    fill(&mut trial, "Mod+T", "spawn");
    write(&mut trial, ARGS, "alacritty -e \"a b\"");
    button(&mut trial, "Save");
    let spawn = vec!["alacritty".into(), "-e".into(), "a b".into()];
    assert_eq!(
        bound(&trial),
        [
            one("Mod+Q", "close-window"),
            one("Mod+Shift+Slash", "toggle-overview"),
            ("Mod+T".to_owned(), "spawn", spawn),
        ]
    );
    assert!(trial.config().starts_with(before), "{}", trial.config());
    // The focus is on the row of the new one.
    trial.assert_focus_in(&row(2));
}

#[test]
fn actions_get_the_arguments_that_they_take() {
    let mut trial = open("");
    for (keys, action, args, expected) in [
        ("A", "focus-workspace", "3", Arg::Number(3)),
        ("B", "focus-workspace", "\"3\"", "3".into()),
        ("C", "set-column-width", "+10%", "+10%".into()),
        ("D", "spawn-sh", "a | b \"c\"", "a | b \"c\"".into()),
    ] {
        press(&mut trial, ADD, 0);
        fill(&mut trial, keys, action);
        write(&mut trial, ARGS, args);
        button(&mut trial, "Save");
        let last = bound(&trial).pop().unwrap();
        assert_eq!(last, (keys.to_owned(), action, vec![expected]));
    }
    // An action without any has no field for them.
    press(&mut trial, ADD, 0);
    write(&mut trial, ACTION, "screenshot");
    assert!(!trial.shows("Arguments"));
}

#[test]
fn the_action_can_be_chosen_with_the_arrow_keys() {
    let mut trial = open("");
    press(&mut trial, ADD, 0);
    write(&mut trial, KEYS, "Mod+E");
    go(&mut trial, EDITOR, 2);
    trial.window.key(Named::ArrowDown);
    trial.window.key(Named::ArrowDown);
    trial.redraw();
    button(&mut trial, "Save");
    let second = midgard_config::niri::Action::names().nth(1).unwrap();
    assert_eq!(bound(&trial), [one("Mod+E", second)]);
}

#[test]
fn a_change_of_the_action_writes_only_that() {
    // The three ways to write a table.
    for (before, after) in [
        (
            "[key-bindings]\n\"Mod+Q\" = { action = \"spawn\", args = [\"a\"], extra = 1 } # keep\n",
            "[key-bindings]\n\"Mod+Q\" = { action = \"close-window\", extra = 1 } # keep\n",
        ),
        (
            "[key-bindings.\"Mod+Q\"]\n# mine\naction = \"spawn\" # why\nargs = [\"a\"]\nextra = 1\n",
            "[key-bindings.\"Mod+Q\"]\n# mine\naction = \"close-window\" # why\nextra = 1\n",
        ),
        (
            "[key-bindings]\n\"Mod+Q\".action = \"spawn\" # why\n\"Mod+Q\".args = [\"a\"]\n",
            "[key-bindings]\n\"Mod+Q\".action = \"close-window\" # why\n",
        ),
        (
            "key-bindings = { \"Mod+Q\" = { action = \"spawn\", args = [\"a\"] } } # all\n",
            "key-bindings = { \"Mod+Q\" = { action = \"close-window\" } } # all\n",
        ),
    ] {
        let mut trial = open(before);
        press(&mut trial, &row(0), CHANGE);
        write(&mut trial, ACTION, "close-window");
        button(&mut trial, "Save");
        assert!(!says(&trial, "not saved"), "{before}");
        assert_eq!(trial.config(), after);
        trial.assert_focus_in(&row(0));
    }
}

#[test]
fn arguments_that_were_not_changed_keep_their_comments() {
    let before = "[key-bindings]\n\"Mod+Q\" = { action = \"spawn\", args = [\n  \"a\", # first\n  \
        \"3\",\n] }\n";
    let mut trial = open(before);
    press(&mut trial, &row(0), CHANGE);
    button(&mut trial, "Save");
    assert_eq!(trial.config(), before);
}

#[test]
fn a_change_of_the_keys_moves_the_binding_with_all_that_it_holds() {
    let before = "[key-bindings]\n# why\n\"Mod+Q\" = { action = \"spawn\", args = [\"a\"], \
        extra = 1 } # keep\n\"Mod+W\" = { action = \"quit\" }\n";
    let mut trial = open(before);
    press(&mut trial, &row(0), CHANGE);
    write(&mut trial, KEYS, "Mod+X");
    button(&mut trial, "Save");
    assert_eq!(
        bound(&trial),
        [
            one("Mod+W", "quit"),
            ("Mod+X".to_owned(), "spawn", vec!["a".into()])
        ]
    );
    let config = trial.config();
    for kept in ["# why", "# keep", "extra = 1"] {
        assert!(config.contains(kept), "{kept} is not in {config}");
    }
    trial.assert_focus_in(&row(1));
}

#[test]
fn another_spelling_of_its_own_keys_keeps_the_one_in_the_file() {
    let before = "[key-bindings]\n\"Shift+Mod+a\" = { action = \"quit\" }\n";
    let mut trial = open(before);
    press(&mut trial, &row(0), CHANGE);
    write(&mut trial, KEYS, "Mod + Shift + A");
    write(&mut trial, ACTION, "close-window");
    button(&mut trial, "Save");
    assert_eq!(bound(&trial), [one("Shift+Mod+a", "close-window")]);
}

#[test]
fn bindings_are_removed_down_to_none_and_their_comments_stay() {
    let config = "[key-bindings]\n# first\n\"Mod+A\" = { action = \"quit\" } # a\n\
        \"Mod+B\" = { action = \"quit\" }\n\"Mod+C\" = { action = \"quit\" }\n";
    let mut trial = open(config);
    press(&mut trial, &row(1), REMOVE);
    assert_eq!(bound(&trial), [one("Mod+A", "quit"), one("Mod+C", "quit")]);
    trial.assert_focus_in(&row(1));
    press(&mut trial, &row(1), REMOVE);
    trial.assert_focus_in(&row(0));
    press(&mut trial, &row(0), REMOVE);
    trial.assert_focus_in(ADD);
    assert_eq!(trial.config(), "[key-bindings]\n# first\n# a\n");
    // It claims nothing about bindings that are not Midgard's.
    assert!(says(&trial, "cannot remove a binding of niri"));
}

#[test]
fn the_page_says_which_binding_applies_after_a_removal() {
    let config = "[key-bindings]\n\"Mod+Q\" = { action = \"quit\" }\n";
    let theirs = "binds { Mod+Q { close-window; }; }";
    let mut trial = beside(config, theirs, "Takes the place");
    assert!(says(&trial, "Mod+Q (close-window). Without this one"));
    press(&mut trial, &row(0), REMOVE);
    assert!(says(
        &trial,
        "still binds these keys, so Mod+Q (close-window) applies"
    ));
}

const DOUBLE: &str = "has the same keys on this page";

#[test]
fn the_same_keys_cannot_be_saved_twice_in_any_spelling() {
    let config = "[key-bindings]\n\"Mod+Shift+Page_Up\" = { action = \"quit\" }\n";
    for keys in [
        "Mod+Shift+Page_Up",
        "shift+mod+page_up",
        "Super+Shift+Page_Up",
        "Win+Shift+Prior",
    ] {
        let mut trial = open(config);
        add(&mut trial, keys, "close-window");
        assert!(says(&trial, &format!("Mod+Shift+Page_Up (quit) {DOUBLE}")));
        assert!(says(&trial, "Not saved"));
        trial.assert_in_view(NOTE);
        assert_eq!(trial.config(), config, "{keys}");
        // Other keys can.
        write(&mut trial, KEYS, "Mod+Page_Up");
        assert!(!says(&trial, DOUBLE));
        button(&mut trial, "Save");
        assert_eq!(bound(&trial).len(), 2, "{keys}");
    }
}

#[test]
fn a_change_cannot_take_the_keys_of_another_binding() {
    let config = "[key-bindings]\n\"Mod+A\" = { action = \"quit\" }\n\"Mod+B\" = 3\n";
    let mut trial = open(config);
    press(&mut trial, &row(0), CHANGE);
    write(&mut trial, KEYS, "Super+b");
    button(&mut trial, "Save");
    // Also not those of an entry that is no binding.
    assert!(says(&trial, &format!("Mod+B {DOUBLE}")));
    assert_eq!(trial.config(), config);
}

#[test]
fn two_spellings_that_are_in_the_file_are_said() {
    let config = "[key-bindings]\n\"Mod+A\" = { action = \"quit\" }\n\
        \"Super+A\" = { action = \"close-window\" }\n\"mod+a\" = { action = \"suspend\" }\n";
    let mut trial = open(config);
    assert!(says(
        &trial,
        "Has no effect: Mod+A (quit) is pressed with the same keys"
    ));
    assert!(says(&trial, "is the same keys as \"Mod+A\", which is used"));
    press(&mut trial, &row(2), REMOVE);
    assert!(says(&trial, "mod+a was removed. Mod+A"));
}

#[test]
fn a_binding_of_the_user_that_is_replaced_is_named_before_the_save() {
    let theirs = "binds { Mod+Q { spawn \"a\" \"b c\"; }; }";
    let mut trial = open_with("", &format!("{theirs}\n{INCLUDE}"), judge());
    press(&mut trial, ADD, 0);
    fill(&mut trial, "Mod+Q", "close-window");
    let replaced = "Takes the place of a binding in your niri config: Mod+Q (spawn a \"b c\")";
    trial.until("the user's binding", |trial| says(trial, replaced));
    assert_eq!(trial.config(), "");
    button(&mut trial, "Save");
    assert_eq!(bound(&trial), [one("Mod+Q", "close-window")]);
    // It stays with the binding.
    assert!(says(&trial, replaced));
}

#[test]
fn a_binding_of_the_user_in_another_spelling_is_said_to_be_in_charge() {
    let theirs = "binds { Super+Q { quit; }; }";
    let config = "[key-bindings]\n\"Mod+Q\" = { action = \"close-window\" }\n";
    let charge = "its binding is in charge: Super+Q (quit)";
    let mut trial = beside(config, theirs, charge);
    // Also before a save.
    press(&mut trial, &row(0), REMOVE);
    assert!(!says(&trial, charge));
    press(&mut trial, ADD, 0);
    write(&mut trial, KEYS, "Mod+Q");
    assert!(says(&trial, charge));
    write(&mut trial, KEYS, "Super+Q");
    assert!(!says(&trial, charge));
    assert!(says(&trial, "Takes the place"));
}

#[test]
fn mod_is_the_key_that_the_users_config_names() {
    let theirs = "input { mod-key \"Alt\"; }\nbinds { Alt+Q { quit; }; Super+W { quit; }; }";
    let config = "[key-bindings]\n\"Mod+Q\" = { action = \"close-window\" }\n\
        \"Mod+W\" = { action = \"close-window\" }\n";
    let mut trial = beside(config, theirs, "is in charge: Alt+Q (quit)");
    assert!(!says(&trial, "Super+W (quit)"));
    // Now the same keys, and `Super+Q` not.
    add(&mut trial, "Alt+Q", "suspend");
    assert!(says(&trial, &format!("Mod+Q (close-window) {DOUBLE}")));
    write(&mut trial, KEYS, "Super+Q");
    button(&mut trial, "Save");
    assert_eq!(bound(&trial).len(), 3);
    // A press is written with the key that `Mod` is.
    press(&mut trial, ADD, 0);
    assert!(says(&trial, "Mod is Alt here"));
    take(&mut trial, "e", Modifiers::ALT | Modifiers::LOGO);
    assert!(trial.shows("Mod+Super+E"));
}

#[test]
fn a_user_binding_with_another_name_of_the_key_is_said_before_the_save() {
    let theirs = "binds { Super+Prior { quit; }; Mod+A { quit; }; }";
    let config = "[key-bindings]\n\"Mod+A\" = { action = \"close-window\" }\n";
    let mut trial = beside(config, theirs, "Takes the place");
    press(&mut trial, ADD, 0);
    // The field keeps the focus, so niri was not asked about the name yet.
    write(&mut trial, ACTION, "close-window");
    write(&mut trial, KEYS, "Mod+Page_Up");
    let charge = "is in charge: Super+Prior (quit)";
    assert!(!says(&trial, charge));
    trial.click("Save");
    assert!(says(&trial, charge));
    assert!(says(&trial, "Press Save again"));
    assert_eq!(trial.config(), config);
    trial.click("Save");
    assert_eq!(bound(&trial).len(), 2);
}

#[test]
fn a_name_that_niri_does_not_know_cannot_be_saved() {
    let mut trial = open("");
    add(&mut trial, "Mod+Foo", "quit");
    assert!(says(
        &trial,
        "niri does not know a key with the name \"Foo\""
    ));
    trial.assert_in_view(NOTE);
    assert_eq!(trial.config(), "");
    // Neither can what is no name at all, or no action.
    for (keys, action, reason) in [
        ("Mod+/", "quit", "such as \"Slash\""),
        ("Hyper+A", "quit", "is not a modifier"),
        ("", "quit", "press or type the keys first"),
        ("Mod+A", "", "choose an action first"),
        ("Mod+A", "close-windw", "is not a niri action"),
        ("Mod+A", "spawn", "a program and its arguments"),
    ] {
        fill(&mut trial, keys, action);
        button(&mut trial, "Save");
        assert!(says(&trial, "Not saved: "), "{keys} {action}");
        assert!(says(&trial, reason), "{keys} {action}: {reason}");
    }
    assert_eq!(trial.config(), "");
    // One that is in the file already is said.
    let config = "[key-bindings]\n\"Mod+Foo\" = { action = \"quit\" }\n";
    assert!(says(&open(config), "niri does not know a key"));
}

#[test]
fn a_name_that_cannot_be_checked_is_saved_after_the_user_was_told() {
    let silent = Judge::new(|_| Err("niri is not installed".to_owned()));
    let mut trial = open_with("", INCLUDE, silent);
    assert!(!says(&trial, "not checked"));
    press(&mut trial, ADD, 0);
    write(&mut trial, ACTION, "quit");
    write(&mut trial, KEYS, "Mod+Foo");
    trial.click("Save");
    assert!(says(&trial, "could not be asked"));
    assert!(says(&trial, "not checked, because niri is not installed"));
    assert_eq!(trial.config(), "");
    trial.click("Save");
    assert_eq!(bound(&trial), [one("Mod+Foo", "quit")]);
}

/// Fails the first question, and each later one about `hangs`. Else as [`judge`]. It counts
/// the questions about `Foo`.
fn flaky(hangs: &'static str) -> (Judge, Arc<Mutex<usize>>) {
    let asked = Arc::new(Mutex::new((0, 0)));
    let foo = Arc::new(Mutex::new(0));
    let count = foo.clone();
    let judge = Judge::new(move |names| {
        let mut asked = asked.lock().unwrap();
        asked.0 += 1;
        if names.iter().any(|name| name == "Foo") {
            *count.lock().unwrap() += 1;
        }
        if asked.0 == 1 || names.iter().any(|name| name == hangs) {
            return Err("niri validate did not end in time".to_owned());
        }
        Ok(names.iter().all(|name| name != "Foo"))
    });
    (judge, foo)
}

const UNCHECKED: &str = "The names of the keys are not checked";

#[test]
fn a_name_that_niri_could_not_be_asked_about_is_asked_about_after_a_later_answer() {
    let config = "[key-bindings]\n\"Mod+Foo\" = { action = \"quit\" }\n";
    let (judge, _) = flaky("");
    let mut trial = open_with(config, INCLUDE, judge);
    trial.until("the failed question", |trial| says(trial, UNCHECKED));
    add(&mut trial, "Mod+B", "quit");
    assert!(says(
        &trial,
        "niri does not know a key with the name \"Foo\""
    ));
    assert!(!says(&trial, UNCHECKED));
}

#[test]
fn a_name_stays_said_to_be_unchecked_while_niri_keeps_failing_on_it() {
    let config = "[key-bindings]\n\"Mod+Foo\" = { action = \"quit\" }\n";
    let (judge, asked) = flaky("Foo");
    let mut trial = open_with(config, INCLUDE, judge);
    trial.until("the failed question", |trial| says(trial, UNCHECKED));
    add(&mut trial, "Mod+B", "quit");
    assert!(says(&trial, UNCHECKED));
    // Once more after the answer about `B`, and not without end.
    assert_eq!(*asked.lock().unwrap(), 2);
    assert_eq!(bound(&trial).len(), 2);
}

#[test]
fn the_line_about_a_removal_follows_a_binding_that_comes_back_from_outside() {
    let config = "[key-bindings]\n\"Mod+Q\" = { action = \"quit\" }\n";
    let gone = "no longer binds Mod+Q";
    let mut trial = open(config);
    press(&mut trial, &row(0), REMOVE);
    assert!(says(&trial, gone));
    trial.outside(config, |trial| trial.shows("Mod+Q"));
    assert!(!says(&trial, gone));
    // The same keys in another spelling.
    press(&mut trial, &row(0), REMOVE);
    let other = "[key-bindings]\n\"Super+Q\" = { action = \"quit\" }\n";
    trial.outside(other, |trial| trial.shows("Super+Q"));
    assert!(!says(&trial, gone));
    assert!(says(
        &trial,
        "Mod+Q was removed. Super+Q, which has the same keys, stays."
    ));
}

#[test]
fn a_binding_that_waits_for_niri_is_saved_when_the_page_is_left() {
    // The first question about the new name gets no answer in time: the page is left first.
    let asked = Arc::new(Mutex::new(0));
    let count = asked.clone();
    let judge = Judge::new(move |_| {
        *count.lock().unwrap() += 1;
        Ok(true)
    });
    let mut trial = open_with("", INCLUDE, judge);
    press(&mut trial, ADD, 0);
    write(&mut trial, ACTION, "quit");
    write(&mut trial, KEYS, "Mod+A");
    // The messages without their tasks, as while niri is slow.
    let mut ui = trial.ui();
    ui.click("Save").unwrap();
    let messages: Vec<_> = ui.into_messages().collect();
    for message in messages {
        drop(trial.window.app.update(message));
    }
    assert_eq!(*asked.lock().unwrap(), 0);
    let left = trial.window.app.leave();
    trial.window.run(left);
    assert_eq!(bound(&trial), [one("Mod+A", "quit")]);
}

#[test]
fn wrong_entries_are_shown_with_the_reason_and_can_be_mended_or_removed() {
    let config = "[key-bindings]\n\"Mod+/\" = { action = \"quit\" }\n\"Mod+A\" = 3\n\
        \"Mod+B\" = { action = \"spwan\", args = [\"a\"] }\n\"Mod+C\" = {}\n";
    let mut trial = open(config);
    for reason in [
        "is not the name of a key",
        "must be a table",
        "\"spwan\" is not a niri action",
        "action is missing",
    ] {
        assert!(says(&trial, reason), "{reason}");
    }
    assert_eq!(trial.config(), config);
    press(&mut trial, &row(0), CHANGE);
    write(&mut trial, KEYS, "Mod+Slash");
    button(&mut trial, "Save");
    // It is now the last one.
    press(&mut trial, &row(0), CHANGE);
    write(&mut trial, ACTION, "close-window");
    button(&mut trial, "Save");
    press(&mut trial, &row(1), CHANGE);
    write(&mut trial, ACTION, "spawn");
    button(&mut trial, "Save");
    press(&mut trial, &row(2), REMOVE);
    assert_eq!(
        bound(&trial),
        [
            one("Mod+A", "close-window"),
            ("Mod+B".to_owned(), "spawn", vec!["a".into()]),
            one("Mod+Slash", "quit"),
        ]
    );
}

#[test]
fn a_failed_save_says_so_and_the_list_shows_what_the_file_says() {
    let config = "[key-bindings]\n\"Mod+Q\" = { action = \"quit\" } # mine\n";
    let mut trial = open(config);
    let failed = |trial: &mut Trial, note: &str| {
        assert!(says(trial, "The change was not saved"));
        assert!(says(trial, "The top of the page says why"));
        assert!(trial.shows("Mod+Q") && trial.shows("quit"));
        assert!(!trial.shows("Mod+W"));
        trial.assert_in_view(note);
        assert_eq!(trial.config(), config);
    };
    trial.without_access(|trial| add(trial, "Mod+W", "suspend"));
    failed(&mut trial, "keys-add-note");
    trial.without_access(|trial| press(trial, &row(0), REMOVE));
    failed(&mut trial, "keys-row-0-note");
    assert!(!says(&trial, "no longer binds"));
    press(&mut trial, &row(0), CHANGE);
    write(&mut trial, KEYS, "Mod+W");
    trial.without_access(|trial| button(trial, "Save"));
    failed(&mut trial, "keys-row-0-note");
    // The dismissed message gives the focus to where the save failed.
    go(&mut trial, ADD, 0);
    let back = Key::Named(Named::Tab);
    trial.window.key_with(back, Modifiers::SHIFT);
    trial.redraw();
    trial.window.key(Named::Enter);
    trial.redraw();
    assert!(!says(&trial, "not saved") && !says(&trial, "Not saved"));
    trial.assert_focus_in(&row(0));
}

#[test]
fn what_the_library_cannot_change_is_refused_and_the_file_stays() {
    for config in [
        "[key-bindings.\"Mod+Q\"]\naction = \"quit\" # mine\n",
        "[key-bindings]\n\"Mod+Q\".action = \"quit\" # mine\n",
    ] {
        let mut trial = open(config);
        press(&mut trial, &row(0), REMOVE);
        assert!(says(&trial, "The change was not saved"), "{config}");
        assert!(trial.shows("Mod+Q"));
        assert_eq!(trial.config(), config);
        press(&mut trial, &row(0), CHANGE);
        write(&mut trial, KEYS, "Mod+W");
        button(&mut trial, "Save");
        assert!(says(&trial, "The change was not saved"), "{config}");
        assert_eq!(trial.config(), config);
        // One more can be added beside it.
        add(&mut trial, "Mod+W", "close-window");
        assert_eq!(bound(&trial).len(), 2);
        assert!(trial.config().contains("action = \"quit\" # mine"));
    }
    let config = "[[key-bindings]]\n\"Mod+Q\" = { action = \"quit\" }\n";
    let mut trial = open(config);
    assert!(says(&trial, "The settings cannot be read"));
    add(&mut trial, "Mod+W", "close-window");
    assert!(says(&trial, "The change was not saved"));
    assert_eq!(trial.config(), config);
}

#[test]
fn a_change_from_outside_shows_on_the_open_page() {
    let mut trial = open("[key-bindings]\n\"Mod+Q\" = { action = \"quit\" }\n");
    trial.focus(row(0));
    trial.outside("[key-bindings]\n", |trial| !trial.shows("Mod+Q"));
    // The row with the focus went away.
    trial.assert_focus_in(ADD);
    trial.outside(
        "[key-bindings]\n\"Mod+W\" = { action = \"suspend\" }\n",
        |trial| trial.shows("Mod+W"),
    );
    // What is typed stays when its entry goes away, and is then a new one.
    press(&mut trial, &row(0), CHANGE);
    write(&mut trial, ACTION, "close-window");
    trial.outside("", |trial| {
        trial.shows("Bindings of Midgard") && !says(trial, "suspend")
    });
    trial.assert_focus_in(EDITOR);
    button(&mut trial, "Save");
    assert_eq!(bound(&trial), [one("Mod+W", "close-window")]);
}

/// Starts the wait for a press and presses `key`.
fn take(trial: &mut Trial, key: &str, modifiers: Modifiers) {
    press(trial, CAPTURE, 0);
    assert!(trial.shows("Press the keys now"));
    trial.window.key_with(Key::Character(key.into()), modifiers);
    trial.redraw();
}

#[test]
fn a_press_of_the_keys_fills_them_in() {
    let mut trial = open("");
    press(&mut trial, ADD, 0);
    // Also keys that the window itself has a use for.
    for (key, modifiers, expected) in [
        ("/", Modifiers::LOGO | Modifiers::SHIFT, "Mod+Shift+Slash"),
        ("f", Modifiers::CTRL, "Ctrl+F"),
    ] {
        take(&mut trial, key, modifiers);
        assert!(trial.shows(expected), "{expected}");
        assert!(trial.shows("Press keys"));
        trial.assert_focus_in(CAPTURE);
    }
    // After a click, Tab can go on from the button too.
    go(&mut trial, EDITOR, 0);
    trial.click("Press keys");
    trial
        .window
        .key_with(Key::Character("g".into()), Modifiers::CTRL);
    trial.redraw();
    assert!(trial.shows("Ctrl+G"));
    trial.assert_focus_in(CAPTURE);
    // One press only: the next key is an ordinary one again.
    trial.tab();
    trial.tab();
    trial.window.write("quit");
    button(&mut trial, "Save");
    assert_eq!(bound(&trial), [one("Ctrl+G", "quit")]);
}

#[test]
fn the_wait_for_a_press_never_holds_the_focus() {
    let mut trial = open("");
    press(&mut trial, ADD, 0);
    let waits = |trial: &Trial| trial.shows("Press the keys now");
    // A modifier alone, or a key that is held down, does not end it.
    press(&mut trial, CAPTURE, 0);
    trial.window.key(Named::Shift);
    let mut held = simulator::press_key(Key::Named(Named::Enter), None);
    if let Event::Keyboard(Keyboard::KeyPressed { repeat, .. }) = &mut held {
        *repeat = true;
    }
    trial.window.events(&[held]);
    assert!(waits(&trial));
    trial.window.key(Named::Escape);
    assert!(!waits(&trial));
    trial.assert_focus_in(CAPTURE);
    // Tab goes on, and Shift+Tab back.
    press(&mut trial, CAPTURE, 0);
    trial.tab();
    assert!(!waits(&trial));
    let (_, inside) = trial.part(CAPTURE).unwrap();
    assert!(!inside);
    trial.assert_focus_in(EDITOR);
    press(&mut trial, CAPTURE, 0);
    trial
        .window
        .key_with(Key::Named(Named::Tab), Modifiers::SHIFT);
    trial.redraw();
    assert!(!waits(&trial));
    trial.window.write("Mod+A");
    assert!(trial.shows("Mod+A"));
    // So does a press elsewhere, and another window.
    press(&mut trial, CAPTURE, 0);
    let title = trial.place_of("Bindings of Midgard");
    trial.window.button(title, true);
    assert!(!waits(&trial));
    press(&mut trial, CAPTURE, 0);
    trial
        .window
        .events(&[Event::Window(window::Event::Unfocused)]);
    assert!(!waits(&trial));
    // A key without a name is said, and the text stays.
    press(&mut trial, CAPTURE, 0);
    trial.window.key_with(Key::Unidentified, Modifiers::LOGO);
    assert!(!waits(&trial));
    assert!(says(&trial, "cannot be told"));
    assert!(trial.shows("Mod+A"));
}

#[test]
fn the_keyboard_reaches_every_control_in_order() {
    let config = "[key-bindings]\n\"Mod+A\" = { action = \"spawn\", args = [\"a\"] }\n\
        \"Mod+B\" = { action = \"quit\" }\n";
    let mut trial = open(config);
    press(&mut trial, &row(0), CHANGE);
    trial.assert_focus_in(EDITOR);
    trial.focus(ADD.to_owned());
    trial.redraw();
    // "Add"; "Change" and "Remove"; the keys, the wait, two for the action, the arguments,
    // "Save" and "Cancel"; and the next row.
    for (id, stops) in [(ADD, 1), (&row(0), 2), (EDITOR, 7), (&row(1), 2)] {
        for _ in 0..stops {
            trial.assert_focus_in(id);
            trial.tab();
        }
    }
    button(&mut trial, "Cancel");
    assert!(!trial.shows("Cancel"));
    trial.assert_focus_in(&row(0));
    assert_eq!(trial.config(), config);
    press(&mut trial, ADD, 0);
    button(&mut trial, "Cancel");
    trial.assert_focus_in(ADD);
}

#[test]
fn the_page_says_when_niri_does_not_follow_it_and_follows_the_users_edits() {
    let config = "[key-bindings]\n\"Mod+Q\" = { action = \"quit\" }\n";
    let mut trial = open_with(config, "", judge());
    let none = "on this page have no effect";
    trial.until("no line", |trial| says(trial, none));
    let path = trial.dir.path().join("config/niri/config.kdl");
    fs::write(
        &path,
        format!("{INCLUDE}binds {{ Mod+Q {{ suspend; }}; }}\n"),
    )
    .unwrap();
    // After the line, theirs comes later.
    trial.until("the binding", |trial| {
        says(trial, "is in charge: Mod+Q (suspend)")
    });
    assert!(!says(&trial, none));
}

#[test]
fn the_search_finds_the_page_by_title_and_keyword() {
    let mut trial = open("");
    for search in ["key bind", "shortcut", "hotkey", "spawn", "keyboard"] {
        trial.window.send(Message::Search(search.to_owned()));
        assert_eq!(trial.window.listed(), ["Key bindings"], "{search}");
    }
}

#[test]
fn the_window_has_the_page() {
    let dir = tempfile::tempdir().unwrap();
    let pages = pages::registry(&Store::in_dir(dir.path()), &Places::in_dir(dir.path()));
    assert!(pages.iter().any(|page| page.title() == "Key bindings"));
}
