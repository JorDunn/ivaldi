//! The Layout page in the whole window: what each control saves, what the page says about
//! the user's niri config, and the keyboard, on folders of its own.

use std::fs;

use iced_test::selector::Candidate;
use midgard_config::Config;
use midgard_config::niri::{CenterFocusedColumn, ColumnWidth, DefaultColumnWidth};
use tempfile::TempDir;

use super::page_files::{LIMIT, Trial};
use super::*;
use crate::pages::Layout;

const GAPS: &str = "layout-control-0";
const CENTER: &str = "layout-control-1";
/// The width of a new window.
const NEW: &str = "layout-new";
/// The button that adds a preset width.
const ADD: &str = "layout-add";

const INCLUDE: &str = "include optional=true \"midgard.kdl\"\n";

fn preset(at: usize) -> String {
    format!("layout-width-{at}")
}

fn open_in(dir: TempDir, config: &str, niri: &str) -> Trial {
    fs::write(dir.path().join("config.toml"), config).unwrap();
    fs::create_dir_all(dir.path().join("config/niri")).unwrap();
    fs::write(dir.path().join("config/niri/config.kdl"), niri).unwrap();
    let places = Places::in_dir(dir.path());
    let mut trial = Trial::with(dir, |store| entry(Layout::new(store, &places)));
    trial.open(0);
    trial.until("the settings", |trial| trial.shows("Preset widths"));
    trial
}

pub(super) fn open(config: &str) -> Trial {
    open_in(tempfile::tempdir().unwrap(), config, INCLUDE)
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

fn loaded(trial: &Trial) -> midgard_config::niri::Layout {
    assert!(trial.store.finish(LIMIT));
    let loaded = Config::in_dir(trial.dir.path()).load::<midgard_config::niri::Layout>("layout");
    assert!(loaded.error.is_none(), "{:?}", loaded.error);
    loaded.settings
}

/// Presses `key` on the menu in `id`, `times`.
fn choose(trial: &mut Trial, id: &str, key: Named, times: usize) {
    trial.focus(id.to_owned());
    for _ in 0..times {
        trial.window.key(key);
        trial.redraw();
    }
}

/// Replaces the text in the field and presses Enter. `tabs` go from the first stop of the
/// container to the field.
fn write(trial: &mut Trial, id: &str, tabs: usize, text: &str) {
    trial.focus(id.to_owned());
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

/// Presses Enter on the stop that is `tabs` after the first one of the container.
fn press(trial: &mut Trial, id: &str, tabs: usize) {
    trial.focus(id.to_owned());
    for _ in 0..tabs {
        trial.tab();
    }
    trial.window.key(Named::Enter);
    trial.redraw();
}

/// The stops of a width with a field: its menu, the field, less, more and, for a preset,
/// Remove.
const FIELD: usize = 1;
const LESS: usize = 2;
const MORE: usize = 3;
const REMOVE: usize = 4;

#[test]
fn nothing_is_written_until_a_setting_changes_and_each_shows_as_unset() {
    let trial = open("# mine\n");
    assert!(trial.shows("Not set"));
    assert!(says(&trial, "No widths are set here"));
    assert!(!trial.shows("Reset"));
    assert_eq!(trial.config(), "# mine\n");
}

#[test]
fn every_control_saves_a_value_that_the_shared_types_take() {
    let mut trial = open("# mine\n[panel]\nheight = 30 # tall\n\n[layout]\nextra = 1 # keep\n");
    write(&mut trial, GAPS, 0, "12");
    choose(&mut trial, CENTER, Named::ArrowDown, 3);
    // Part of the screen.
    choose(&mut trial, NEW, Named::ArrowDown, 1);
    write(&mut trial, NEW, FIELD, "0.4");
    press(&mut trial, ADD, 0);
    press(&mut trial, ADD, 0);
    write(&mut trial, &preset(0), FIELD, "0.25");
    // A fixed width.
    choose(&mut trial, &preset(1), Named::ArrowDown, 1);
    write(&mut trial, &preset(1), FIELD, "1000");

    let layout = loaded(&trial);
    assert_eq!(layout.warnings, []);
    assert_eq!(layout.gaps, Some(12.0));
    assert_eq!(
        layout.center_focused_column,
        Some(CenterFocusedColumn::OnOverflow)
    );
    assert_eq!(
        layout.default_column_width,
        Some(DefaultColumnWidth::Width(ColumnWidth::Proportion(0.4)))
    );
    assert_eq!(
        layout.preset_column_widths,
        Some(vec![
            ColumnWidth::Proportion(0.25),
            ColumnWidth::Fixed(1000)
        ])
    );
    let config = trial.config();
    for kept in [
        "# mine\n",
        "[panel]\nheight = 30 # tall\n",
        "extra = 1 # keep",
    ] {
        assert!(config.contains(kept), "{kept} is not in {config}");
    }
}

#[test]
fn a_new_window_can_be_a_part_a_fixed_width_or_left_to_the_window() {
    let mut trial = open("");
    let new = |trial: &Trial| loaded(trial).default_column_width;
    let part = |part| Some(DefaultColumnWidth::Width(ColumnWidth::Proportion(part)));
    let fixed = |wide| Some(DefaultColumnWidth::Width(ColumnWidth::Fixed(wide)));
    choose(&mut trial, NEW, Named::ArrowDown, 1);
    assert_eq!(new(&trial), part(0.5));
    choose(&mut trial, NEW, Named::ArrowDown, 1);
    assert_eq!(new(&trial), fixed(1280));
    write(&mut trial, NEW, FIELD, "900");
    choose(&mut trial, NEW, Named::ArrowDown, 1);
    assert_eq!(new(&trial), Some(DefaultColumnWidth::Window));
    // Also past the end, nothing changes.
    choose(&mut trial, NEW, Named::ArrowDown, 2);
    assert_eq!(new(&trial), Some(DefaultColumnWidth::Window));
    // Back again, what was typed is there.
    choose(&mut trial, NEW, Named::ArrowUp, 1);
    assert_eq!(new(&trial), fixed(900));
    write(&mut trial, NEW, FIELD, "700");
    choose(&mut trial, NEW, Named::ArrowUp, 1);
    write(&mut trial, NEW, FIELD, "0.33333");
    choose(&mut trial, NEW, Named::ArrowDown, 1);
    assert_eq!(new(&trial), fixed(700));
    choose(&mut trial, NEW, Named::ArrowUp, 1);
    assert_eq!(new(&trial), part(0.33333));
}

#[test]
fn preset_widths_are_added_changed_and_removed_down_to_an_empty_list() {
    let config = "[layout]\npreset-column-widths = [{ proportion = 0.5 }, { fixed = 800 }, \
        { proportion = 0.75 }]\n";
    let mut trial = open(config);
    press(&mut trial, &preset(1), REMOVE);
    assert_eq!(
        loaded(&trial).preset_column_widths,
        Some(vec![
            ColumnWidth::Proportion(0.5),
            ColumnWidth::Proportion(0.75)
        ])
    );
    // The focus is on what took its place.
    trial.assert_focus_in(&preset(1));
    press(&mut trial, &preset(1), REMOVE);
    trial.assert_focus_in(&preset(0));
    press(&mut trial, &preset(0), REMOVE);
    trial.assert_focus_in(ADD);
    assert_eq!(loaded(&trial).preset_column_widths, Some(Vec::new()));
    assert!(trial.config().contains("preset-column-widths = []"));
    assert!(says(&trial, "niri uses its own three"));
    // "Reset" is beside the button that adds, and makes the list unset.
    press(&mut trial, "layout-list", 0);
    trial.assert_focus_in(ADD);
    assert_eq!(loaded(&trial).preset_column_widths, None);
}

#[test]
fn every_setting_can_be_unset_again() {
    let config = "[layout]\n# why\ngaps = 8 # tight\ncenter-focused-column = \"never\"\n\
        default-column-width = \"window\"\npreset-column-widths = []\nother = 1\n";
    let mut trial = open(config);
    write(&mut trial, GAPS, 0, "");
    choose(&mut trial, CENTER, Named::ArrowUp, 1);
    choose(&mut trial, NEW, Named::ArrowUp, 3);
    // "Reset" is before the button that adds.
    press(&mut trial, "layout-list", 0);
    let layout = loaded(&trial);
    assert_eq!(layout, Default::default());
    let config = trial.config();
    for gone in ["gaps", "center", "default-column", "preset"] {
        assert!(!config.contains(gone), "{gone} is in {config}");
    }
    assert!(config.contains("other = 1"), "{config}");
    assert!(says(&trial, "No widths are set here"));
}

#[test]
fn a_change_of_a_width_keeps_what_else_its_table_holds() {
    let config = "[layout.default-column-width]\n# mine\nproportion = 0.5\nextra = 2 # keep\n";
    let mut trial = open(config);
    press(&mut trial, NEW, MORE);
    assert_eq!(
        trial.config(),
        "[layout.default-column-width]\n# mine\nproportion = 0.55\nextra = 2 # keep\n"
    );
    choose(&mut trial, NEW, Named::ArrowDown, 1);
    assert_eq!(
        loaded(&trial).default_column_width,
        Some(DefaultColumnWidth::Width(ColumnWidth::Fixed(1280)))
    );
    assert!(trial.config().contains("extra = 2 # keep"));
}

#[test]
fn values_are_held_to_the_range_that_niri_accepts() {
    let mut trial = open("");
    for (text, reason) in [
        ("-1", "the lowest value is 0"),
        ("65536", "the highest value is 65535"),
        ("wide", "a number belongs here"),
    ] {
        write(&mut trial, GAPS, 0, text);
        assert!(says(&trial, reason), "{text}: {reason}");
        write(&mut trial, GAPS, 0, "");
    }
    choose(&mut trial, NEW, Named::ArrowDown, 1);
    press(&mut trial, ADD, 0);
    let saved = trial.config();
    let preset = preset(0);
    for id in [NEW, &preset] {
        for text in ["0", "-0.5", "10001", "nan", "half"] {
            write(&mut trial, id, FIELD, text);
            assert!(says(&trial, "Not saved"), "{id}: {text}");
        }
    }
    assert_eq!(trial.config(), saved);
    choose(&mut trial, NEW, Named::ArrowDown, 1);
    let saved = trial.config();
    for text in ["0", "100001", "1.5"] {
        write(&mut trial, NEW, FIELD, text);
        assert!(
            says(&trial, "from 1 to 100000") || says(&trial, "a whole number"),
            "{text}"
        );
    }
    assert_eq!(trial.config(), saved);
    // The buttons stop at the ends.
    write(&mut trial, NEW, FIELD, "1");
    press(&mut trial, NEW, LESS);
    write(&mut trial, &preset, FIELD, "0.05");
    press(&mut trial, &preset, LESS);
    let layout = loaded(&trial);
    assert_eq!(layout.warnings, []);
    assert_eq!(
        layout.default_column_width,
        Some(DefaultColumnWidth::Width(ColumnWidth::Fixed(1)))
    );
    assert_eq!(
        layout.preset_column_widths,
        Some(vec![ColumnWidth::Proportion(0.05)])
    );
}

#[test]
fn a_step_starts_at_the_value_of_niri_from_unset_and_from_a_wrong_value() {
    let mut trial = open("");
    // The field, then the button for more.
    press(&mut trial, GAPS, 2);
    assert_eq!(loaded(&trial).gaps, Some(17.0));

    let config = "[layout]\ngaps = \"wide\"\ndefault-column-width = { proportion = -2 }\n\
        preset-column-widths = [{ fixed = 0 }]\n";
    let mut trial = open(config);
    press(&mut trial, GAPS, 1);
    press(&mut trial, NEW, LESS);
    press(&mut trial, &preset(0), MORE);
    let layout = loaded(&trial);
    assert_eq!(layout.gaps, Some(15.0));
    assert_eq!(
        layout.default_column_width,
        Some(DefaultColumnWidth::Width(ColumnWidth::Proportion(0.45)))
    );
    assert_eq!(
        layout.preset_column_widths,
        Some(vec![ColumnWidth::Fixed(1290)])
    );
}

#[test]
fn a_wrong_value_written_by_hand_is_said_and_can_be_mended() {
    let config = "[layout]\npreset-column-widths = [{ proportion = 0.5 }, \"wide\"]\n\
        default-column-width = \"tiny\"\n";
    let mut trial = open(config);
    assert!(says(&trial, "does not fit"));
    assert_eq!(trial.config(), config);
    // The wrong entry has a menu and Remove.
    press(&mut trial, &preset(1), 1);
    choose(&mut trial, NEW, Named::ArrowDown, 1);
    let layout = loaded(&trial);
    assert_eq!(layout.warnings, []);
    assert!(!says(&trial, "does not fit"));

    let mut trial = open("[layout]\npreset-column-widths = 3\n");
    assert!(says(&trial, "does not fit"));
    // Adding would replace what is there; Reset is the only stop.
    press(&mut trial, "layout-list", 0);
    assert_eq!(trial.config(), "[layout]\n");
}

#[test]
fn a_failed_save_says_so_and_the_controls_show_the_values_of_the_file() {
    let config = "[layout]\ngaps = 30\ndefault-column-width = { fixed = 600 }\n\
        preset-column-widths = [{ fixed = 700 }]\n";
    let mut trial = open(config);
    let preset = preset(0);
    for (id, tabs) in [(GAPS, 0), (NEW, FIELD), (preset.as_str(), FIELD)] {
        trial.without_access(|trial| write(trial, id, tabs, "44"));
        assert!(says(&trial, "The change was not saved"), "{id}");
        assert!(trial.shows("30") && trial.shows("600") && trial.shows("700"));
        assert!(!trial.shows("44"), "{id}");
        trial.assert_in_view(&format!("{id}-note"));
    }
    trial.without_access(|trial| press(trial, &preset, REMOVE));
    assert!(says(&trial, "The change was not saved"));
    assert!(trial.shows("700"));
    assert_eq!(trial.config(), config);
    // The note goes with the next save.
    write(&mut trial, GAPS, 0, "31");
    assert!(!says(&trial, "Not saved"));
}

#[test]
fn a_change_from_outside_shows_on_the_open_page() {
    let mut trial = open("[layout]\npreset-column-widths = [{ fixed = 700 }]\n");
    trial.focus(preset(0));
    trial.outside(
        "[layout]\ngaps = 77\ndefault-column-width = { fixed = 901 }\n\
         preset-column-widths = []\n",
        |trial| trial.shows("77"),
    );
    assert!(trial.shows("901"));
    assert!(!trial.shows("700"));
    // The row with the focus went away.
    trial.assert_focus_in(ADD);
}

#[test]
fn text_that_was_typed_is_saved_when_the_page_is_left() {
    let mut trial = open("[layout]\ndefault-column-width = { fixed = 600 }\n");
    trial.focus(NEW.to_owned());
    trial.tab();
    trial.window.write("1");
    let left = trial.window.app.leave();
    trial.window.run(left);
    assert_eq!(
        loaded(&trial).default_column_width,
        Some(DefaultColumnWidth::Width(ColumnWidth::Fixed(6001)))
    );
}

/// A folder with `before.kdl` for a config to include. A section can be in each file only
/// once, so what is on the two sides of Midgard's line needs two files.
fn before(settings: &str) -> TempDir {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join("config/niri")).unwrap();
    fs::write(dir.path().join("config/niri/before.kdl"), settings).unwrap();
    dir
}

const BEFORE: &str = "include \"before.kdl\"\n";

/// The notice of the page for a niri config.
fn noticed(niri: &str, what: &str) -> Trial {
    let dir = before("layout { gaps 1; }\n");
    let mut trial = open_in(dir, "", niri);
    trial.until(what, |trial| says(trial, what));
    trial
}

const BEATEN: &str = "win over this page";

#[test]
fn a_layout_of_an_output_or_a_named_workspace_is_named() {
    for (block, name) in [
        ("output \"DP-1\"", "output \"DP-1\""),
        ("workspace \"web\"", "workspace \"web\""),
    ] {
        let niri = format!(
            "{block} {{ layout {{ gaps 4; preset-column-widths {{ fixed 5; }}; \
             focus-ring {{ off; }}; }}; }}\n{INCLUDE}"
        );
        let mut trial = noticed(&niri, BEATEN);
        for named in ["gaps", "preset-column-widths"] {
            assert!(says(&trial, &format!("{named} in {name}")), "{named}");
        }
        assert!(!says(&trial, "focus-ring"));
        // The controls stay usable.
        choose(&mut trial, CENTER, Named::ArrowDown, 1);
        assert_eq!(
            loaded(&trial).center_focused_column,
            Some(CenterFocusedColumn::Never)
        );
    }
}

#[test]
fn a_window_rule_that_sets_a_column_width_is_named() {
    let niri = format!(
        "{INCLUDE}window-rule {{ match app-id=\"term\"; default-column-width {{}}; }}\n\
         window-rule {{ default-column-width {{ fixed 500; }}; }}\n\
         window-rule {{ match title=\"other\"; opacity 0.5; }}\n"
    );
    let trial = noticed(&niri, BEATEN);
    assert!(says(
        &trial,
        "default-column-width in a window rule for app-id \"term\""
    ));
    assert!(says(
        &trial,
        "default-column-width in a window rule for all windows"
    ));
    assert!(!says(&trial, "\"other\""));
}

#[test]
fn a_layout_setting_after_the_line_is_named() {
    let niri = format!(
        "{BEFORE}{INCLUDE}layout {{ center-focused-column \"never\"; focus-ring {{ off; }}; }}\n"
    );
    let trial = noticed(&niri, BEATEN);
    assert!(says(&trial, "layout: center-focused-column"));
    assert!(says(&trial, "after the line that includes midgard.kdl"));
    assert!(!says(&trial, "gaps,"));
    assert!(!says(&trial, "focus-ring"));
}

#[test]
fn what_does_not_beat_the_page_is_not_named() {
    let niri = format!(
        "{BEFORE}output \"DP-1\" {{ scale 2; }}\n\
         window-rule {{ match app-id=\"a\"; open-floating true; }}\n{INCLUDE}\
         layout {{ focus-ring {{ off; }}; }}\ninput {{ touchpad {{ tap; }}; }}\n"
    );
    let mut trial = open_in(before("layout { gaps 1; }\n"), "", "");
    trial.until("the first look", |trial| says(trial, "have no effect"));
    fs::write(trial.dir.path().join("config/niri/config.kdl"), niri).unwrap();
    trial.until("the line", |trial| !says(trial, "have no effect"));
    assert!(!says(&trial, BEATEN));
}

#[test]
fn the_page_says_when_niri_does_not_follow_its_settings() {
    let none = "on this page have no effect";
    let mut trial = noticed("", none);
    assert!(says(&trial, "niri page"));
    fs::write(trial.dir.path().join("config/niri/config.kdl"), INCLUDE).unwrap();
    trial.until("the line", |trial| !says(trial, none));

    let trial = noticed("layout {", "cannot be told");
    assert!(!says(&trial, none));

    // Without the line, a block of an output would still win.
    let niri = "output \"DP-1\" { layout { gaps 4; }; }\n";
    let trial = noticed(niri, BEATEN);
    assert!(says(&trial, none));
}

#[test]
fn the_keyboard_reaches_every_control_in_order() {
    let config = "[layout]\ngaps = 8\ndefault-column-width = { fixed = 600 }\n\
        preset-column-widths = [{ fixed = 700 }]\n";
    let mut trial = open(config);
    trial.focus(GAPS.to_owned());
    let preset = preset(0);
    // A field and two buttons; a menu; a menu, a field and two buttons; "Reset" and "Add";
    // then as before with "Remove".
    for (id, stops) in [
        (GAPS, 3),
        (CENTER, 1),
        (NEW, 4),
        ("layout-list", 2),
        (preset.as_str(), 5),
    ] {
        for _ in 0..stops {
            trial.assert_focus_in(id);
            trial.tab();
        }
    }
}

#[test]
fn the_search_finds_the_page_by_title_and_keyword() {
    let mut trial = open("");
    for search in ["layo", "gaps", "column width", "center", "preset"] {
        trial.window.send(Message::Search(search.to_owned()));
        assert_eq!(trial.window.listed(), ["Layout"], "{search}");
    }
}

#[test]
fn the_window_has_the_page() {
    let dir = tempfile::tempdir().unwrap();
    let pages = pages::registry(&Store::in_dir(dir.path()), &Places::in_dir(dir.path()));
    assert!(pages.iter().any(|page| page.title() == "Layout"));
}

#[test]
fn the_dismissed_message_gives_the_focus_to_the_width_that_was_not_saved() {
    let mut trial = open("[layout]\npreset-column-widths = [{ fixed = 700 }]\n");
    let preset = preset(0);
    trial.without_access(|trial| write(trial, &preset, FIELD, "44"));
    // The button of the message is the stop before the first control.
    trial.focus(GAPS.to_owned());
    let back = Key::Named(Named::Tab);
    trial.window.key_with(back, Modifiers::SHIFT);
    trial.redraw();
    trial.window.key(Named::Enter);
    trial.redraw();
    assert!(!says(&trial, "The change was not saved"));
    trial.assert_focus_in(&preset);
}
