use std::fs;
use std::time::Duration;

use iced::advanced::subscription::into_recipes;
use iced::futures::executor::block_on;
use iced::futures::{StreamExt, stream};
use iced_test::runtime::{Action, task};
use iced_test::simulator;
use midgard::theme::Mode;
use tempfile::TempDir;

use super::*;

const LIMIT: Duration = Duration::from_secs(20);

const PAGE: &str = "schema = 1\ntitle = \"T\"\ntable = \"t\"\n[[section]]\n\
    [[section.control]]\ntype = \"file\"\nkey = \"image\"\nlabel = \"Image\"\n\
    extensions = [\"png\"]\n";

/// The page of this file with its settings, on a folder of its own.
fn open(page: &str, config: &str) -> (TempDir, Store, Form) {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("config.toml"), config).unwrap();
    let store = Store::in_dir(dir.path());
    let mut form = Form::new(&store, page::parse(page.as_bytes()).unwrap(), 0);
    for recipe in into_recipes(form.subscription()) {
        let mut events = recipe.stream(stream::pending().boxed());
        let first = block_on(events.next()).unwrap();
        let _ = form.update(first);
    }
    (dir, store, form)
}

/// Waits for the task, and gives its messages to the form.
fn finish(form: &mut Form, task: Task<Message>) {
    let actions = task::into_stream(task).expect("there is something to do");
    for action in block_on(actions.collect::<Vec<_>>()) {
        if let Action::Output(message) = action {
            let _ = form.update(message);
        }
    }
}

const TWO: &str = "schema = 1\ntitle = \"T\"\ntable = \"t\"\n[[section]]\n\
    [[section.control]]\ntype = \"text\"\nkey = \"a.b\"\nlabel = \"One\"\n\
    [[section.control]]\ntype = \"integer\"\nkey = \"c\"\nlabel = \"Two\"\n";

#[test]
fn a_failed_save_is_noted_at_its_own_control_when_another_change_came_after() {
    // `a` is no table, so nothing can be saved in it.
    let (dir, store, mut form) = open(TWO, "[t]\na = 3\n");
    let first = form.update(Message::Set(0, Some("x".into())));
    let second = form.update(Message::Set(1, Some(1.into())));
    let not_saved = Some("Not saved. The top of the page says why.".to_owned());
    finish(&mut form, first);
    assert_eq!(form.note(0), not_saved);
    finish(&mut form, second);
    assert_eq!([form.note(0), form.note(1)], [not_saved.clone(), None]);
    assert!(store.finish(LIMIT));
    let saved = fs::read_to_string(dir.path().join("config.toml")).unwrap();
    assert_eq!(saved, "[t]\na = 3\nc = 1\n");

    // The message at the top goes with the next change, and the note with it.
    let third = form.update(Message::Set(1, Some(2.into())));
    assert_ne!(form.note(0), not_saved);
    finish(&mut form, third);
    assert_ne!(form.note(0), not_saved);
    assert_eq!(form.note(1), None);
}

#[test]
fn a_change_shows_before_its_save_has_ended() {
    let (_dir, store, mut form) = open(TWO, "[t]\nc = 1\n");
    let save = form.update(Message::Set(1, Some(2.into())));
    let theme = Theme::classic(Mode::Dark);
    let mut ui = simulator::simulator(form.view(&theme));
    assert!(ui.find("2").is_ok() && ui.find("1").is_err());
    drop(ui);
    finish(&mut form, save);
    assert!(store.finish(LIMIT));
}

/// The window's tests use the forms as a user does. These are for the file picker, which no
/// test may open.
#[test]
fn the_choice_of_the_file_picker_is_saved_and_a_picker_that_fails_says_why() {
    let (dir, store, mut form) = open(PAGE, "");
    let theme = Theme::classic(Mode::Dark);
    let mut ui = simulator::simulator(form.view(&theme));
    ui.click("Browse").expect("the button is on the page");
    let sent: Vec<_> = ui.into_messages().collect();
    assert!(matches!(sent[..], [Message::Browse(0)]), "{sent:?}");

    let _ = form.update(Message::Picked(0, Err("No picker".to_owned())));
    assert!(
        simulator::simulator(form.view(&theme))
            .find("No picker")
            .is_ok()
    );
    let _ = form.update(Message::Picked(0, Ok(None)));
    let _ = form.update(Message::Picked(0, Ok(Some("/a b.png".to_owned()))));
    assert!(
        simulator::simulator(form.view(&theme))
            .find("No picker")
            .is_err()
    );
    assert!(store.finish(LIMIT));
    let saved = fs::read_to_string(dir.path().join("config.toml")).unwrap();
    assert_eq!(saved, "[t]\nimage = \"/a b.png\"\n");
}

#[test]
fn step_start_shows_as_unset_and_is_saved_only_after_a_step() {
    let page = "schema = 2\ntitle = \"T\"\ntable = \"t\"\n[[section]]\n\
        [[section.control]]\ntype = \"integer\"\nkey = \"height\"\nlabel = \"Height\"\n\
        step-start = 48\nunset-label = \"Set by the theme\"\n";
    let (dir, store, mut form) = open(page, "[t]\n");
    let theme = Theme::classic(Mode::Dark);
    let mut ui = simulator::simulator(form.view(&theme));
    assert!(ui.find("48").is_err());
    drop(ui);
    assert_eq!(form.fields[0].text(), "");
    assert!(form.fields[0].reading == Reading::Unset);
    assert!(store.finish(LIMIT));
    let config = dir.path().join("config.toml");
    assert_eq!(fs::read_to_string(&config).unwrap(), "[t]\n");

    let save = form.update(Message::Step(0, true));
    finish(&mut form, save);
    assert!(store.finish(LIMIT));
    assert_eq!(fs::read_to_string(&config).unwrap(), "[t]\nheight = 49\n");
}
