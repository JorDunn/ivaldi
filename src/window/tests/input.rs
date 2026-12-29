//! The Input page in the whole window: what each control saves, what the page says about
//! niri, and the keyboard, on folders of its own.

use std::fs;

use iced_test::selector::Candidate;
use midgard_config::Config;
use midgard_config::niri::{AccelProfile, ScrollMethod};
use tempfile::TempDir;

use super::page_files::{LIMIT, Trial};
use super::*;
use crate::pages::Input;

/// The places of the controls on the page.
const LAYOUT: usize = 0;
const VARIANT: usize = 1;
const OPTIONS: usize = 2;
const NUMLOCK: usize = 3;
const DELAY: usize = 4;
const RATE: usize = 5;
const TAP: usize = 6;
const DWT: usize = 7;
const TOUCH_NATURAL: usize = 8;
const TOUCH_SPEED: usize = 9;
const TOUCH_PROFILE: usize = 10;
const TOUCH_SCROLL: usize = 11;
const MOUSE_NATURAL: usize = 12;
const MOUSE_SPEED: usize = 13;
const MOUSE_PROFILE: usize = 14;
const MOUSE_SCROLL: usize = 15;

const INCLUDE: &str = "include optional=true \"midgard.kdl\"\n";

/// A part of an XKB rules list.
const RULES: &str = "! model\n  pc86 Generic\n\n! layout\n  al              Albanian\n  \
    de              German\n  us              English (US)\n  custom          A user-defined \
    custom Layout\n\n! variant\n  plisi           al: Albanian (Plisi)\n";

fn id(control: usize) -> String {
    format!("input-control-{control}")
}

fn note(control: usize) -> String {
    format!("input-control-{control}-note")
}

/// The window with the Input page, open and loaded.
fn open_in(dir: TempDir, config: &str, niri: &str, rules: Option<&str>) -> Trial {
    fs::write(dir.path().join("config.toml"), config).unwrap();
    fs::create_dir_all(dir.path().join("config/niri")).unwrap();
    fs::write(dir.path().join("config/niri/config.kdl"), niri).unwrap();
    let list = dir.path().join("evdev.lst");
    if let Some(rules) = rules {
        fs::write(&list, rules).unwrap();
    }
    let places = Places::in_dir(dir.path());
    let mut trial = Trial::with(dir, |store| entry(Input::with_rules(store, &places, list)));
    trial.open(0);
    trial.until("the settings", |trial| trial.shows("Touchpad"));
    trial
}

pub(super) fn open(config: &str) -> Trial {
    open_in(tempfile::tempdir().unwrap(), config, INCLUDE, Some(RULES))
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

fn loaded(trial: &Trial) -> midgard_config::niri::Input {
    assert!(trial.store.finish(LIMIT));
    let loaded = Config::in_dir(trial.dir.path()).load::<midgard_config::niri::Input>("input");
    assert!(loaded.error.is_none(), "{:?}", loaded.error);
    loaded.settings
}

/// Presses `key` on the menu of the control, `times`.
fn choose(trial: &mut Trial, control: usize, key: Named, times: usize) {
    trial.focus(id(control));
    for _ in 0..times {
        trial.window.key(key);
        trial.redraw();
    }
}

/// Replaces the text in the field of the control and presses Enter. `tabs` go from the
/// first stop of the control to the field.
fn write(trial: &mut Trial, control: usize, tabs: usize, text: &str) {
    trial.focus(id(control));
    for _ in 0..tabs {
        trial.tab();
    }
    let all = Key::Character("a".into());
    trial.window.key_with(all, Modifiers::CTRL);
    trial.window.key(Named::Backspace);
    trial.window.write(text);
    trial.window.key(Named::Enter);
    trial.redraw();
}

#[test]
fn nothing_is_written_until_a_setting_changes_and_each_shows_as_unset() {
    let trial = open("# mine\n");
    assert!(trial.shows("Not set"));
    assert_eq!(trial.config(), "# mine\n");
}

#[test]
fn every_control_saves_a_value_that_the_shared_types_take() {
    let mut trial = open("# mine\n[panel]\nheight = 30 # tall\n\n[input.mouse]\nextra = 1\n");
    write(&mut trial, LAYOUT, 1, "us,de");
    write(&mut trial, VARIANT, 0, ",nodeadkeys");
    write(&mut trial, OPTIONS, 0, "compose:ralt,ctrl:nocaps");
    // Unset, then on.
    choose(&mut trial, NUMLOCK, Named::ArrowDown, 1);
    write(&mut trial, DELAY, 0, "300");
    write(&mut trial, RATE, 0, "40");
    choose(&mut trial, TAP, Named::ArrowDown, 1);
    // Then off.
    choose(&mut trial, DWT, Named::ArrowDown, 2);
    choose(&mut trial, TOUCH_NATURAL, Named::ArrowDown, 1);
    write(&mut trial, TOUCH_SPEED, 0, "-0.3");
    choose(&mut trial, TOUCH_PROFILE, Named::ArrowDown, 2);
    choose(&mut trial, TOUCH_SCROLL, Named::ArrowDown, 2);
    choose(&mut trial, MOUSE_NATURAL, Named::ArrowDown, 2);
    write(&mut trial, MOUSE_SPEED, 0, "1");
    choose(&mut trial, MOUSE_PROFILE, Named::ArrowDown, 1);
    choose(&mut trial, MOUSE_SCROLL, Named::ArrowDown, 4);

    let input = loaded(&trial);
    assert_eq!(input.warnings, []);
    let keyboard = input.keyboard;
    assert_eq!(keyboard.xkb.layout.as_deref(), Some("us,de"));
    assert_eq!(keyboard.xkb.variant.as_deref(), Some(",nodeadkeys"));
    assert_eq!(
        keyboard.xkb.options.as_deref(),
        Some("compose:ralt,ctrl:nocaps")
    );
    assert_eq!(keyboard.numlock, Some(true));
    assert_eq!(keyboard.repeat_delay, Some(300));
    assert_eq!(keyboard.repeat_rate, Some(40));
    let touchpad = input.touchpad;
    assert_eq!(
        (touchpad.tap, touchpad.dwt, touchpad.natural_scroll),
        (Some(true), Some(false), Some(true))
    );
    assert_eq!(touchpad.accel_speed, Some(-0.3));
    assert_eq!(touchpad.accel_profile, Some(AccelProfile::Flat));
    assert_eq!(touchpad.scroll_method, Some(ScrollMethod::TwoFinger));
    let mouse = input.mouse;
    assert_eq!(mouse.natural_scroll, Some(false));
    assert_eq!(mouse.accel_speed, Some(1.0));
    assert_eq!(mouse.accel_profile, Some(AccelProfile::Adaptive));
    assert_eq!(mouse.scroll_method, Some(ScrollMethod::OnButtonDown));

    // A flag has "not set" in its menu, and no button for it.
    assert!(!trial.shows("Reset"));
    let config = trial.config();
    for kept in ["# mine\n", "[panel]\nheight = 30 # tall\n", "extra = 1"] {
        assert!(config.contains(kept), "{kept} is not in {config}");
    }
}

#[test]
fn every_kind_of_value_can_be_unset_again() {
    let config = "[input.keyboard]\n# why\nrepeat-rate = 40 # fast\nnumlock = false\n\
        xkb = { layout = \"de\", variant = \"nodeadkeys\" }\n\n[input.touchpad]\ntap = true\n\
        accel-speed = 0.5\nscroll-method = \"edge\"\n\n[input.mouse]\nother = 1\n";
    let mut trial = open(config);
    // The layout in the menu: `de` is the third of unset, `us`, `al`, `de`.
    choose(&mut trial, LAYOUT, Named::ArrowUp, 3);
    write(&mut trial, VARIANT, 0, "");
    write(&mut trial, RATE, 0, "");
    write(&mut trial, TOUCH_SPEED, 0, "");
    choose(&mut trial, NUMLOCK, Named::ArrowUp, 2);
    choose(&mut trial, TAP, Named::ArrowUp, 1);
    choose(&mut trial, TOUCH_SCROLL, Named::ArrowUp, 3);
    let input = loaded(&trial);
    assert_eq!(input.keyboard, Default::default());
    assert!(input.touchpad.is_unset(), "{:?}", input.touchpad);
    let config = trial.config();
    for gone in [
        "layout",
        "variant",
        "repeat-rate",
        "numlock",
        "tap",
        "accel",
        "scroll",
    ] {
        assert!(!config.contains(gone), "{gone} is in {config}");
    }
    assert!(config.contains("other = 1"), "{config}");
}

#[test]
fn a_number_is_held_to_the_range_that_niri_accepts() {
    let mut trial = open("");
    for (control, text, reason) in [
        (DELAY, "65536", "the highest value is 65535"),
        (DELAY, "-1", "the lowest value is 0"),
        (RATE, "256", "the highest value is 255"),
        (TOUCH_SPEED, "1.1", "the highest value is 1"),
        (MOUSE_SPEED, "-1.1", "the lowest value is -1"),
    ] {
        write(&mut trial, control, 0, text);
        assert!(says(&trial, reason), "{text}: {reason}");
        write(&mut trial, control, 0, "");
    }
    assert_eq!(trial.config(), "");
    // The buttons stop at the ends.
    let mut trial = open("[input.mouse]\naccel-speed = 0.95\n");
    trial.focus(id(MOUSE_SPEED));
    trial.tab();
    trial.tab();
    trial.window.key(Named::Enter);
    trial.window.key(Named::Enter);
    assert_eq!(loaded(&trial).mouse.accel_speed, Some(1.0));
}

#[test]
fn a_step_from_unset_starts_at_the_value_of_niri() {
    let mut trial = open("");
    // The field, then the button for less, then the one for more.
    trial.focus(id(DELAY));
    trial.tab();
    trial.tab();
    trial.window.key(Named::Enter);
    trial.focus(id(RATE));
    trial.tab();
    trial.window.key(Named::Enter);
    let keyboard = loaded(&trial).keyboard;
    assert_eq!(keyboard.repeat_delay, Some(650));
    assert_eq!(keyboard.repeat_rate, Some(20));
}

#[test]
fn the_arrows_of_a_menu_stop_at_what_niri_accepts() {
    let mut trial = open("");
    for control in [NUMLOCK, TOUCH_PROFILE, MOUSE_SCROLL] {
        choose(&mut trial, control, Named::ArrowDown, 12);
    }
    let input = loaded(&trial);
    assert_eq!(input.warnings, []);
    assert_eq!(input.keyboard.numlock, Some(false));
    assert_eq!(input.touchpad.accel_profile, Some(AccelProfile::Flat));
    assert_eq!(input.mouse.scroll_method, Some(ScrollMethod::OnButtonDown));
}

#[test]
fn the_arrows_reach_the_installed_layouts_with_us_first() {
    let mut trial = open("");
    choose(&mut trial, LAYOUT, Named::ArrowDown, 1);
    assert_eq!(loaded(&trial).keyboard.xkb.layout.as_deref(), Some("us"));
    choose(&mut trial, LAYOUT, Named::ArrowDown, 12);
    assert_eq!(loaded(&trial).keyboard.xkb.layout.as_deref(), Some("de"));
}

#[test]
fn without_a_list_of_layouts_a_typed_one_is_saved() {
    let dir = tempfile::tempdir().unwrap();
    let mut trial = open_in(dir, "", INCLUDE, None);
    write(&mut trial, LAYOUT, 1, "fr");
    assert_eq!(loaded(&trial).keyboard.xkb.layout.as_deref(), Some("fr"));
}

#[test]
fn each_block_says_that_niri_takes_it_whole() {
    let trial = open("");
    for words in [
        "your niri config's xkb block",
        "your niri config's touchpad block",
        "your niri config's mouse block",
    ] {
        assert!(says(&trial, words), "{words}");
    }
    assert!(!says(&trial, "has such a block"));
}

#[test]
fn the_page_says_when_the_users_config_has_a_block_that_is_dropped() {
    let has = "Your niri config has such a block";
    let count = |trial: &Trial| {
        [("xkb", 0), ("touchpad", 1), ("mouse", 2)]
            .map(|(name, _)| says(trial, &format!("has such a block ({name})")))
    };
    for (niri, found) in [
        ("input { touchpad { tap; }; }\n", [false, true, false]),
        (
            "input { keyboard { xkb { layout \"de\"; }; }; mouse { natural-scroll; }; }\n",
            [true, false, true],
        ),
        // Nothing is lost with an empty block, or without one.
        (
            "input { touchpad; keyboard { repeat-rate 3; }; }\n",
            [false; 3],
        ),
    ] {
        let niri = format!("{niri}{INCLUDE}");
        let mut trial = open_in(tempfile::tempdir().unwrap(), "", &niri, None);
        if found == [false; 3] {
            assert!(!says(&trial, has));
        } else {
            trial.until(has, |trial| says(trial, has));
            assert_eq!(count(&trial), found, "{niri}");
        }
    }
    // After the line, the user's block wins and nothing of it is lost.
    let niri = format!("{INCLUDE}input {{ touchpad {{ tap; }}; }}\n");
    let mut trial = open_in(tempfile::tempdir().unwrap(), "", &niri, None);
    trial.until("the notice", |trial| says(trial, "come after the line"));
    assert!(says(&trial, "input: touchpad"));
    assert!(!says(&trial, has));
}

#[test]
fn the_page_says_when_niri_does_not_follow_its_settings() {
    let none = "on this page have no effect";
    let mut trial = open_in(tempfile::tempdir().unwrap(), "", "", None);
    trial.until(none, |trial| says(trial, none));
    assert!(says(&trial, "niri page"));

    // Another program adds the line.
    fs::write(trial.dir.path().join("config/niri/config.kdl"), INCLUDE).unwrap();
    trial.until("the line", |trial| !says(trial, none));

    let mut trial = open_in(tempfile::tempdir().unwrap(), "", "input {", None);
    trial.until("unknown", |trial| says(trial, "cannot be told"));
    assert!(!says(&trial, none));

    // Settings of another kind after the line are not this page's. The sentence about the
    // block before it shows that the config was read.
    let niri = format!("input {{ touchpad {{ tap; }}; }}\n{INCLUDE}layout {{ gaps 3; }}\n");
    let mut trial = open_in(tempfile::tempdir().unwrap(), "", &niri, None);
    trial.until("the config", |trial| says(trial, "has such a block"));
    assert!(!says(&trial, "come after the line"));
    assert!(!says(&trial, none));
}

#[test]
fn a_failed_save_says_so_and_the_control_shows_the_value_of_the_file() {
    let mut trial = open("[input.keyboard]\nrepeat-rate = 30\n");
    trial.without_access(|trial| {
        write(trial, RATE, 0, "40");
        choose(trial, TAP, Named::ArrowDown, 1);
    });
    assert!(says(&trial, "The change was not saved"));
    assert!(trial.shows("30"));
    assert!(!trial.shows("40"));
    assert!(!trial.shows("On"));
    trial.assert_in_view(&note(TAP));
    assert_eq!(trial.config(), "[input.keyboard]\nrepeat-rate = 30\n");
}

#[test]
fn a_change_from_outside_shows_and_the_focus_stays() {
    let mut trial = open("[input.keyboard]\nnumlock = \"yes\"\n");
    assert!(says(&trial, "does not fit"));
    // The button beside the wrong value goes away.
    trial.focus(note(NUMLOCK));
    trial.outside("[input.keyboard]\nrepeat-rate = 77\n", |trial| {
        trial.shows("77")
    });
    trial.assert_focus_in(&id(NUMLOCK));
    trial.window.key(Named::ArrowDown);
    assert_eq!(loaded(&trial).keyboard.numlock, Some(true));
}

#[test]
fn reset_beside_a_wrong_value_keeps_the_focus() {
    let mut trial = open("[input.touchpad]\ntap = \"yes\"\n");
    trial.press(note(TAP), Named::Enter);
    trial.assert_focus_in(&id(TAP));
    assert_eq!(trial.config(), "[input.touchpad]\n");
}

#[test]
fn the_keyboard_reaches_every_control_in_order() {
    let mut trial = open("");
    trial.focus(id(LAYOUT));
    for control in 0..=MOUSE_SCROLL {
        trial.assert_focus_in(&id(control));
        // A field and two buttons for a number, a menu and a field for the layout.
        let stops = match control {
            LAYOUT => 2,
            DELAY | RATE | TOUCH_SPEED | MOUSE_SPEED => 3,
            _ => 1,
        };
        for _ in 0..stops {
            trial.tab();
        }
    }
}

#[test]
fn text_that_was_typed_is_saved_when_the_page_is_left() {
    let mut trial = open("");
    trial.focus(id(OPTIONS));
    trial.window.write("ctrl:nocaps");
    let left = trial.window.app.leave();
    trial.window.run(left);
    assert_eq!(
        loaded(&trial).keyboard.xkb.options.as_deref(),
        Some("ctrl:nocaps")
    );
}

#[test]
fn the_search_finds_the_page_by_title_and_keyword() {
    let mut trial = open("");
    for search in [
        "inpu",
        "touchpad",
        "numlock",
        "num lock",
        "keyboard layout",
        "Scroll",
    ] {
        trial.window.send(Message::Search(search.to_owned()));
        assert_eq!(trial.window.listed(), ["Input"], "{search}");
    }
}

#[test]
fn the_window_has_the_page() {
    let dir = tempfile::tempdir().unwrap();
    let pages = pages::registry(&Store::in_dir(dir.path()), &Places::in_dir(dir.path()));
    assert!(pages.iter().any(|page| page.title() == "Input"));
}

#[test]
fn a_typed_layout_is_not_lost_by_one_key_press() {
    let mut trial = open("[input.keyboard]\nxkb.layout = \"us,de\"\n");
    let layout = |trial: &Trial| loaded(trial).keyboard.xkb.layout;
    choose(&mut trial, LAYOUT, Named::ArrowDown, 1);
    assert_eq!(layout(&trial).as_deref(), Some("us"));
    // The arrow back brings the typed one again.
    choose(&mut trial, LAYOUT, Named::ArrowUp, 1);
    assert_eq!(layout(&trial).as_deref(), Some("us,de"));
    // Also by way of "not set".
    choose(&mut trial, LAYOUT, Named::ArrowUp, 1);
    assert_eq!(layout(&trial), None);
    choose(&mut trial, LAYOUT, Named::ArrowDown, 1);
    assert_eq!(layout(&trial).as_deref(), Some("us,de"));
    // It stays in its field as text.
    assert!(trial.shows("us,de"));
}

#[test]
fn only_the_settings_of_the_page_are_said_to_win() {
    let after = "come after the line";
    let not_offered = "input { focus-follows-mouse; trackpoint { natural-scroll; }; \
        keyboard { track-layout \"window\"; }; mod-key \"Alt\"; }\n";
    // A section can be in each file only once, so the one before the line has its own.
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join("config/niri")).unwrap();
    let before = "input { touchpad { tap; }; }\n";
    fs::write(dir.path().join("config/niri/before.kdl"), before).unwrap();
    let niri = format!("include \"before.kdl\"\n{INCLUDE}{not_offered}");
    let mut trial = open_in(dir, "", &niri, None);
    trial.until("the config", |trial| says(trial, "has such a block"));
    assert!(!says(&trial, after));

    let niri = format!(
        "{INCLUDE}input {{ focus-follows-mouse; keyboard {{ repeat-rate 3; track-layout \
         \"window\"; numlock; }}; mouse; }}\n"
    );
    let mut trial = open_in(tempfile::tempdir().unwrap(), "", &niri, None);
    trial.until(after, |trial| says(trial, after));
    for named in [
        "input: keyboard repeat-rate",
        "input: keyboard numlock",
        "input: mouse",
    ] {
        assert!(says(&trial, named), "{named}");
    }
    for unnamed in ["focus-follows-mouse", "track-layout", "touchpad,"] {
        assert!(!says(&trial, unnamed), "{unnamed}");
    }
}

#[test]
fn a_block_after_the_line_is_not_said_to_be_dropped() {
    let niri = format!(
        "{INCLUDE}input {{ touchpad {{ tap; }}; keyboard {{ xkb {{ layout \"de\"; }}; }}; }}\n"
    );
    let mut trial = open_in(tempfile::tempdir().unwrap(), "", &niri, None);
    trial.until("the notice", |trial| says(trial, "come after the line"));
    for name in ["xkb", "touchpad"] {
        let words = format!("has a block ({name}), which wins over this page");
        assert!(says(&trial, &words), "{name}");
    }
    assert!(!says(
        &trial,
        "your niri config's xkb block no longer counts"
    ));
    assert!(!says(
        &trial,
        "your niri config's touchpad block no longer counts"
    ));
    // There is no such block for the mouse.
    assert!(says(
        &trial,
        "your niri config's mouse block no longer counts"
    ));
}

#[test]
fn the_page_says_what_niri_does_with_a_layout_that_does_not_exist() {
    let trial = open("");
    assert!(says(&trial, "a reload keeps the keymap that it has"));
    assert!(says(
        &trial,
        "at its start niri falls back to the default one"
    ));
}

#[test]
fn a_step_from_a_wrong_value_starts_at_the_value_of_niri() {
    let mut trial = open("[input.keyboard]\nrepeat-delay = \"slow\"\nrepeat-rate = 999\n");
    for control in [DELAY, RATE] {
        trial.focus(id(control));
        trial.tab();
        trial.window.key(Named::Enter);
        trial.redraw();
    }
    let keyboard = loaded(&trial).keyboard;
    assert_eq!(keyboard.repeat_delay, Some(550));
    assert_eq!(keyboard.repeat_rate, Some(20));
}
