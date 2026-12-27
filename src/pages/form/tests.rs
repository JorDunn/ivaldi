use std::fs;
use std::time::Duration;

use iced::advanced::subscription::into_recipes;
use iced::futures::executor::block_on;
use iced::futures::{StreamExt, stream};
use iced_test::simulator;
use midgard::theme::Mode;

use super::*;

const LIMIT: Duration = Duration::from_secs(20);

const PAGE: &str = "schema = 1\ntitle = \"T\"\ntable = \"t\"\n[[section]]\n\
    [[section.control]]\ntype = \"file\"\nkey = \"image\"\nlabel = \"Image\"\n\
    extensions = [\"png\"]\n";

/// The window's tests use the forms as a user does. These are for the file picker, which no
/// test may open.
#[test]
fn the_choice_of_the_file_picker_is_saved_and_a_picker_that_fails_says_why() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("config.toml");
    fs::write(&config, "").unwrap();
    let store = Store::in_dir(dir.path());
    let mut form = Form::new(&store, page::parse(PAGE.as_bytes()).unwrap());
    for recipe in into_recipes(form.subscription()) {
        let mut events = recipe.stream(stream::pending().boxed());
        let first = block_on(events.next()).unwrap();
        let _ = form.update(first);
    }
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
    let saved = fs::read_to_string(config).unwrap();
    assert_eq!(saved, "[t]\nimage = \"/a b.png\"\n");
}
