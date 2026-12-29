//! The Displays page in the whole window: the keyboard and the focus, closing and leaving,
//! with a niri of its own that only answers what the test says.

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixListener;
use std::sync::{Arc, Mutex};

use iced_test::selector::Candidate;
use midgard_config::Config;
use midgard_config::niri::{Displays as Shared, Transform};

use super::page_files::{LIMIT, Trial};
use super::*;
use crate::pages::{Clock, Displays};

const INCLUDE: &str = "include optional=true \"midgard-outputs.kdl\"\n";
const QUESTION: &str = "displays-question";
/// Longer than the countdown.
const LONG: Duration = Duration::from_secs(60);

const KEYS: [&str; 5] = ["off", "mode", "scale", "position", "transform"];

fn id(connector: &str, key: &str) -> String {
    format!("displays-{connector}-{key}")
}

/// What niri says about a monitor that is on, with two modes.
fn monitor(connector: &str) -> String {
    format!(
        r#""{connector}":{{"name":"{connector}","make":"Acme","model":"M1","serial":null,
"physical_size":null,"modes":[
{{"width":1920,"height":1080,"refresh_rate":60000,"is_preferred":true}},
{{"width":1280,"height":720,"refresh_rate":60000,"is_preferred":false}}],
"current_mode":0,"is_custom_mode":false,"vrr_supported":false,"vrr_enabled":false,
"logical":{{"x":0,"y":0,"width":1920,"height":1080,"scale":1.0,"transform":"Normal"}}}}"#
    )
}

fn report(connectors: &[&str]) -> String {
    let monitors: Vec<_> = connectors.iter().map(|each| monitor(each)).collect();
    format!(r#"{{"Ok":{{"Outputs":{{{}}}}}}}"#, monitors.join(",")).replace('\n', "")
}

pub(super) struct Open {
    pub(super) trial: Trial,
    /// What niri answers.
    niri: Arc<Mutex<String>>,
    /// How much later it is than the real time.
    later: Arc<Mutex<Duration>>,
}

impl Open {
    /// The page with the monitors DP-1 and DP-2, as in the window.
    pub(super) fn new(config: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("config.toml"), config).unwrap();
        fs::create_dir_all(dir.path().join("config/niri")).unwrap();
        fs::write(dir.path().join("config/niri/config.kdl"), INCLUDE).unwrap();
        let listener = UnixListener::bind(dir.path().join("niri.sock")).unwrap();
        let niri = Arc::new(Mutex::new(report(&["DP-1", "DP-2"])));
        let answer = niri.clone();
        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let mut question = String::new();
                let _ = BufReader::new(&stream).read_line(&mut question);
                let _ = writeln!(&stream, "{}", answer.lock().unwrap());
            }
        });
        let later = Arc::new(Mutex::new(Duration::ZERO));
        let shift = later.clone();
        let clock = Clock::new(move || Instant::now() + *shift.lock().unwrap());
        let places = Places::in_dir(dir.path());
        let page = |store: &Store| entry(Displays::with_clock(store, &places, clock));
        let mut trial = Trial::with(dir, page);
        trial.open(0);
        trial.until("the monitors", |trial| trial.shows("Rotation"));
        trial.redraw();
        Self { trial, niri, later }
    }

    fn says(&self, part: &str) -> bool {
        says(&self.trial, part)
    }

    fn asks(&self) -> bool {
        self.says("Keep the new display settings?")
    }

    fn saved(&self) -> Shared {
        saved(&self.trial)
    }

    /// Turns DP-1 with the keyboard, which brings up the question.
    fn turn(&mut self) {
        self.trial.focus(id("DP-1", "transform"));
        self.key(Named::ArrowDown);
        self.key(Named::ArrowDown);
        self.key(Named::Enter);
        assert!(self.asks());
        let turned = self.saved().get("DP-1").unwrap().transform;
        assert_eq!(turned, Some(Transform::Rotate90));
    }

    fn key(&mut self, key: Named) {
        self.trial.window.key(key);
        self.trial.redraw();
    }

    fn write(&mut self, text: &str) {
        self.trial.window.write(text);
        self.trial.redraw();
    }

    /// How the part of the page with this id is drawn.
    fn look(&mut self, id: &str) -> Vec<u8> {
        let (place, _) = self.trial.part(id).expect("it is on the page");
        let width = ROOM.width as usize;
        let pixels = self.trial.whole_page();
        let rows = place.y.max(0.0) as usize..(place.y + place.height).min(ROOM.height) as usize;
        let (from, to) = (place.x as usize, (place.x + place.width) as usize);
        let row = |y: usize| &pixels[(y * width + from) * 4..(y * width + to) * 4];
        rows.flat_map(row).copied().collect()
    }

    /// Nothing is set.
    fn is_unset(&self) -> bool {
        self.saved().list.is_empty()
    }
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

fn saved(trial: &Trial) -> Shared {
    assert!(trial.store.finish(LIMIT));
    let loaded = Config::in_dir(trial.dir.path()).load::<Shared>(Shared::TABLE);
    assert!(loaded.error.is_none(), "{:?}", loaded.error);
    loaded.settings
}

#[test]
fn the_arrows_only_go_to_a_value_and_enter_uses_it() {
    let mut open = Open::new("");
    let turn = id("DP-1", "transform");
    open.trial.focus(turn.clone());
    let unset = open.look(&turn);
    open.key(Named::ArrowDown);
    assert!(open.look(&turn) != unset, "the menu shows the value");
    assert!(open.says("Press Enter to use it"));
    assert!(open.is_unset() && !open.asks());
    // Escape goes back, and so does Tab.
    open.key(Named::Escape);
    assert!(open.look(&turn) == unset);
    assert!(!open.says("Press Enter to use it"));
    open.key(Named::ArrowDown);
    open.trial.tab();
    assert!(!open.says("Press Enter to use it"));
    assert!(open.is_unset() && !open.asks());
    // Enter without a choice is nothing.
    open.trial.press(turn, Named::Enter);
    assert!(open.is_unset() && !open.asks());
    open.turn();
}

#[test]
fn a_menu_shows_the_value_of_the_file() {
    let look = |key: &str, value: &str| {
        let mut open = Open::new(&format!("[displays.DP-1]\n{value}\n"));
        let menu = id("DP-1", key);
        open.trial.focus(menu.clone());
        open.look(&menu)
    };
    let turned = ["", "transform = \"90\"", "transform = \"180\""];
    let turned = turned.map(|value| look("transform", value));
    // None of these but the first is in the menu.
    let modes = ["", "mode = \"1280x720\"", "mode = \"800x600\"", "mode = 7"];
    let modes = modes.map(|value| look("mode", value));
    for looks in [&turned[..], &modes[..]] {
        for (at, look) in looks.iter().enumerate() {
            assert!(!looks[..at].contains(look), "{at}");
        }
    }
}

#[test]
fn the_question_has_the_focus_at_once_and_revert_is_first() {
    let mut open = Open::new("");
    open.turn();
    open.trial.assert_focus_in(QUESTION);
    open.key(Named::Enter);
    assert!(!open.asks());
    assert!(open.is_unset());
    // Back where the user was, and Tab goes on from there.
    open.trial.assert_focus_in(&id("DP-1", "transform"));
    open.trial.tab();
    open.trial.assert_focus_in(&id("DP-2", "off"));
}

#[test]
fn keep_is_the_next_stop() {
    let mut open = Open::new("");
    open.turn();
    open.trial.tab();
    open.trial.assert_focus_in(QUESTION);
    open.key(Named::Space);
    assert!(!open.asks());
    open.trial.assert_focus_in(&id("DP-1", "transform"));
    let turned = open.saved().get("DP-1").unwrap().transform;
    assert_eq!(turned, Some(Transform::Rotate90));
}

#[test]
fn after_the_question_come_the_controls() {
    let mut open = Open::new("");
    open.turn();
    open.trial.tab();
    open.trial.tab();
    open.trial.assert_focus_in(&id("DP-1", "off"));
}

#[test]
fn the_end_of_the_countdown_gives_the_focus_back_or_leaves_it_where_it_is() {
    for elsewhere in [false, true] {
        let mut open = Open::new("");
        open.turn();
        if elsewhere {
            open.trial.focus(id("DP-2", "scale"));
        }
        *open.later.lock().unwrap() += LONG;
        // The clock is one of the subscriptions now.
        open.trial.listen();
        open.trial
            .until("the end", |trial| says(trial, "Nobody confirmed"));
        assert!(open.is_unset());
        let place = if elsewhere {
            id("DP-2", "scale")
        } else {
            id("DP-1", "transform")
        };
        open.trial.assert_focus_in(&place);
    }
}

/// Types in this field of DP-1 while the question is open, and presses the button.
fn press_with_a_draft(key: &str, text: &str, button: &str) -> (Open, Point) {
    let mut open = Open::new("");
    open.turn();
    open.trial.focus(id("DP-1", key));
    open.write(text);
    let place = open.trial.place_of(button);
    open.trial.window.button(place, true);
    (open, place)
}

#[test]
fn a_click_on_keep_does_not_keep_what_the_press_itself_saved() {
    for (key, text) in [("scale", "9"), ("position", "100")] {
        let (mut open, place) = press_with_a_draft(key, text, "Keep");
        open.trial.redraw();
        open.trial.window.button(place, false);
        let saved = open.saved();
        let saved = saved.get("DP-1").unwrap();
        assert!(saved.scale == Some(9.0) || saved.position.is_some());
        // It has to be confirmed like any other change, and the page says why.
        assert!(open.asks());
        assert!(open.says("nothing is kept yet"));
        open.trial.assert_focus_in(QUESTION);
        *open.later.lock().unwrap() += LONG;
        open.trial.listen();
        open.trial
            .until("the end", |trial| says(trial, "Nobody confirmed"));
        assert!(open.is_unset());
    }
}

#[test]
fn a_second_click_on_keep_keeps_all() {
    let (mut open, place) = press_with_a_draft("scale", "9", "Keep");
    open.trial.window.button(place, false);
    let place = open.trial.place_of("Keep");
    open.trial.window.button(place, true);
    open.trial.window.button(place, false);
    assert!(!open.asks());
    let saved = open.saved();
    let saved = saved.get("DP-1").unwrap();
    assert_eq!(saved.scale, Some(9.0));
    assert_eq!(saved.transform, Some(Transform::Rotate90));
}

#[test]
fn after_such_a_click_the_keyboard_keeps_all() {
    let (mut open, place) = press_with_a_draft("scale", "9", "Keep");
    open.trial.window.button(place, false);
    open.trial.tab();
    open.key(Named::Enter);
    assert!(!open.asks());
    assert_eq!(open.saved().get("DP-1").unwrap().scale, Some(9.0));
}

#[test]
fn a_click_on_revert_also_undoes_what_the_press_saved() {
    let (mut open, place) = press_with_a_draft("scale", "9", "Revert");
    open.trial.window.button(place, false);
    assert!(!open.asks());
    assert!(open.is_unset());
}

#[test]
fn a_click_on_keep_drops_the_line_that_the_arrows_went_to() {
    let mut open = Open::new("");
    open.turn();
    open.trial.focus(id("DP-2", "transform"));
    open.key(Named::ArrowDown);
    let place = open.trial.place_of("Keep");
    open.trial.window.button(place, true);
    open.trial.window.button(place, false);
    open.trial.redraw();
    assert!(!open.asks() && !open.says("Press Enter to use it"));
    let names: Vec<_> = open
        .saved()
        .list
        .into_iter()
        .map(|each| each.name)
        .collect();
    assert_eq!(names, ["DP-1"]);
}

#[test]
fn a_press_that_ends_on_another_button_answers_nothing() {
    let mut open = Open::new("");
    open.turn();
    let (revert, keep) = (open.trial.place_of("Revert"), open.trial.place_of("Keep"));
    for (from, to) in [(revert, keep), (keep, revert)] {
        open.trial.window.button(from, true);
        open.trial.window.button(to, false);
        assert!(open.asks());
    }
}

#[test]
fn closing_the_window_undoes_the_change() {
    let mut open = Open::new("# mine\n");
    open.turn();
    open.trial.window.send(Message::Close);
    assert!(open.trial.window.closed);
    assert!(open.is_unset());
}

#[test]
fn choosing_another_page_undoes_the_change_and_the_page_says_so_later() {
    let mut open = Open::new("");
    let other = entry(TestPage {
        title: "Other",
        keywords: &[],
        log: Log::default(),
    });
    open.trial.window.app.pages.push(other);
    open.turn();
    open.trial.window.send(Message::Open(1));
    assert!(open.is_unset());
    open.trial.window.send(Message::Open(0));
    assert!(open.says("Nobody confirmed"));
    assert!(!open.asks());
}

#[test]
fn a_scale_is_typed_and_saved_with_enter_or_by_leaving_the_field() {
    for key in [Named::Enter, Named::Tab] {
        let mut open = Open::new("");
        open.trial.focus(id("DP-1", "scale"));
        open.write("1.25");
        assert!(open.is_unset());
        open.key(key);
        assert_eq!(open.saved().get("DP-1").unwrap().scale, Some(1.25));
        open.trial.assert_focus_in(QUESTION);
    }
}

#[test]
fn a_position_is_saved_when_both_fields_are_left() {
    let mut open = Open::new("");
    open.trial.focus(id("DP-1", "position"));
    open.write("100");
    open.trial.tab();
    open.trial.assert_focus_in(&id("DP-1", "position"));
    assert!(open.is_unset() && !open.asks());
    open.write("-20");
    open.trial.tab();
    let position = open.saved().get("DP-1").unwrap().position.unwrap();
    assert_eq!((position.x, position.y), (100, -20));
    open.trial.assert_focus_in(QUESTION);
}

#[test]
fn an_emptied_field_unsets_the_value() {
    let mut open = Open::new("[displays.DP-1]\nscale = 2.0 # big\nmode = \"1280x720\"\n");
    open.trial.focus(id("DP-1", "scale"));
    let all = Key::Character("a".into());
    open.trial.window.key_with(all, Modifiers::CTRL);
    open.key(Named::Backspace);
    open.key(Named::Enter);
    open.trial.tab();
    open.key(Named::Enter);
    let saved = open.saved();
    let saved = saved.get("DP-1").unwrap();
    assert_eq!((saved.scale, saved.mode.is_some()), (None, true));
}

#[test]
fn a_click_on_a_line_of_a_menu_saves_it() {
    let mut open = Open::new("[displays.DP-1]\nmode = \"1920x1080@60.000\"\n");
    let menu = Id::from(id("DP-1", "mode"));
    let two = |open: &Open| {
        let mode = open.saved().get("DP-1").and_then(|each| each.mode);
        mode.is_some_and(|mode| mode.width == 1280)
    };
    // The lines are under the menu, and it depends on the font how far. The list is open
    // for one interface only.
    for below in 1..100 {
        let mut ui = open.trial.ui();
        let place = ui.find(menu.clone()).unwrap().bounds();
        ui.point_at(place.center());
        ui.simulate(simulator::click());
        let position = place.center() + Vector::new(0.0, below as f32 * 4.0);
        ui.point_at(position);
        // The list takes the line from the move.
        ui.simulate([Event::Mouse(mouse::Event::CursorMoved { position })]);
        ui.simulate(simulator::click());
        for message in ui.into_messages().collect::<Vec<_>>() {
            open.trial.window.send(message);
        }
        if two(&open) {
            break;
        }
    }
    let mode = open.saved().get("DP-1").unwrap().mode.unwrap();
    assert_eq!(mode.to_string(), "1280x720@60.000");
    open.trial.assert_focus_in(QUESTION);
}

#[test]
fn a_failed_save_says_so_at_the_control_and_keeps_the_focus() {
    let mut open = Open::new("");
    open.trial.without_access(|trial| {
        trial.focus(id("DP-2", "scale"));
        trial.window.write("2");
        trial.window.key(Named::Enter);
        trial.redraw();
    });
    assert!(!open.asks());
    assert!(open.says("The change was not saved"));
    open.trial.assert_focus_in(&id("DP-2", "scale"));
    let note = format!("{}-note", id("DP-2", "scale"));
    open.trial.assert_in_view(&note);
    // The button that closes the message is before the first control.
    open.trial.focus(id("DP-1", "off"));
    open.trial.window.shift_tab();
    open.key(Named::Enter);
    assert!(!open.says("The change was not saved"));
    open.trial.assert_focus_in(&id("DP-2", "scale"));
}

#[test]
fn a_failed_undoing_can_be_answered_from_the_keyboard() {
    let mut open = Open::new("");
    open.turn();
    open.trial.without_access(|trial| {
        trial.window.key(Named::Enter);
        trial.redraw();
    });
    assert!(open.says("could not be put back"));
    open.trial.assert_focus_in(QUESTION);
    // The same button tries again.
    open.key(Named::Enter);
    assert!(open.is_unset());
    open.trial.assert_focus_in(&id("DP-1", "transform"));
}

#[test]
fn a_monitor_that_goes_leaves_the_focus_on_the_page() {
    let mut open = Open::new("");
    open.trial.focus(id("DP-2", "scale"));
    open.trial.redraw();
    *open.niri.lock().unwrap() = report(&["DP-1"]);
    open.trial
        .until("one monitor", |trial| !says(trial, "DP-2"));
    open.trial.redraw();
    open.trial.assert_focus_in(&id("DP-1", "off"));
    // A monitor that comes takes nothing from the one with the focus.
    open.trial.focus(id("DP-1", "scale"));
    *open.niri.lock().unwrap() = report(&["AA-1", "DP-1"]);
    open.trial.until("another", |trial| says(trial, "AA-1"));
    open.trial.assert_focus_in(&id("DP-1", "scale"));
}

#[test]
fn a_monitor_that_goes_during_the_countdown_leaves_the_question() {
    let mut open = Open::new("");
    open.turn();
    open.trial.focus(id("DP-2", "scale"));
    open.trial.redraw();
    *open.niri.lock().unwrap() = report(&["DP-1"]);
    open.trial
        .until("one monitor", |trial| !says(trial, "DP-2"));
    open.trial.redraw();
    open.trial.assert_focus_in(QUESTION);
    // The changed one goes too: its control cannot get the focus.
    *open.niri.lock().unwrap() = report(&["DP-3"]);
    open.trial.until("DP-3", |trial| says(trial, "DP-3 ("));
    open.key(Named::Enter);
    assert!(open.is_unset());
    open.trial.assert_focus_in(&id("DP-3", "off"));
}

#[test]
fn a_change_from_outside_shows_and_the_focus_stays() {
    let mut open = Open::new("");
    open.trial.focus(id("DP-1", "position"));
    open.trial
        .outside("[displays.DP-1]\nscale = 1.75\n", |trial| {
            trial.shows("1.75")
        });
    open.trial.assert_focus_in(&id("DP-1", "position"));
}

#[test]
fn a_niri_that_goes_is_said_and_the_page_goes_on() {
    let mut open = Open::new("");
    *open.niri.lock().unwrap() = "{".to_owned();
    open.trial.until("the message", |trial| {
        says(trial, "niri cannot be asked for the monitors")
    });
    open.turn();
}

#[test]
fn the_keyboard_reaches_every_control_in_order() {
    let mut open = Open::new("");
    open.trial.focus(id("DP-1", "off"));
    for connector in ["DP-1", "DP-2"] {
        for key in KEYS {
            open.trial.assert_focus_in(&id(connector, key));
            for _ in 0..if key == "position" { 2 } else { 1 } {
                open.trial.tab();
            }
        }
    }
}

#[test]
fn the_search_finds_the_page_by_title_and_keyword() {
    let mut open = Open::new("");
    for search in [
        "displ",
        "monitor",
        "screen",
        "resolution",
        "scale",
        "rotation",
        "refresh",
    ] {
        open.trial.window.send(Message::Search(search.to_owned()));
        assert_eq!(open.trial.window.listed(), ["Displays"], "{search}");
    }
}

#[test]
fn the_window_has_the_page() {
    let dir = tempfile::tempdir().unwrap();
    let pages = pages::registry(&Store::in_dir(dir.path()), &Places::in_dir(dir.path()));
    assert!(pages.iter().any(|page| page.title() == "Displays"));
}
