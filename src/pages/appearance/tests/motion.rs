//! The motion of the theme editor.

use midgard::theme::schema::Easing;
use midgard::theme::{CLASSIC_TOML, Motion, ResolveOptions, ThemeFile};

use super::colors::{TALL, choose_value, reset, saved, send, texts};
use super::editor::{Keyboard, at, choose, isolated, user_theme};
use super::*;
use crate::pages::appearance::editor;

/// A theme of the user's own on Index, with a comment.
const OWN: &str = "\
# my theme
schema = 2
id = \"mine\"
extends = \"index\"
name = \"My theme\"
";

const TRANSITIONS: [(&str, &[&str]); 6] = [
    ("hover", &["duration", "easing"]),
    ("popover", &["duration", "easing", "travel", "scale"]),
    ("wake", &["duration", "easing", "scale"]),
    ("toast_in", &["duration", "easing"]),
    ("toast_out", &["duration", "easing"]),
    ("flash", &["duration", "easing"]),
];

const NOTE: &str = "Reduced motion is on, so these values are saved but not played.";

fn paths() -> impl Iterator<Item = String> {
    TRANSITIONS.into_iter().flat_map(|(name, fields)| {
        fields
            .iter()
            .map(move |field| format!("motion.{name}.{field}"))
    })
}

fn with(dir: &Path, own: &str) -> Open {
    let choice = choose("mine");
    at(dir, &[("theme.toml", &choice), ("themes/mine.toml", own)])
}

fn mine(dir: &Path) -> Open {
    with(dir, OWN)
}

fn part(open: &mut Open, name: &'static str) {
    send(open, editor::Message::ToggleMotion(name));
}

fn all_parts(open: &mut Open) {
    for (name, _) in TRANSITIONS {
        part(open, name);
    }
}

#[track_caller]
fn row(open: &Open, path: &str) -> String {
    texts(open, &format!("theme-motion:{path}")).unwrap_or_else(|| panic!("{path} has no row"))
}

#[track_caller]
fn assert_row(open: &Open, path: &str, has: &[&str]) {
    let row = row(open, path);
    for has in has {
        assert!(row.contains(has), "{path} lacks `{has}`:\n{row}");
    }
}

fn written(open: &Open, path: &str) -> Option<toml::Value> {
    let table: toml::Table = user_theme(open, "mine").parse().unwrap();
    let mut names = path.split('.');
    let first = table.get(names.next()?)?;
    names
        .try_fold(first, |value, name| value.as_table()?.get(name))
        .cloned()
}

/// The motion that the apps draw with reduced motion off.
fn drawn(open: &Open) -> Motion {
    let themes = open.page.themes.value().unwrap();
    let mine = themes.iter().find(|theme| theme.id == "mine").unwrap();
    mine.looks.as_ref().unwrap().in_mode(Mode::Light).motion
}

fn read_only(dir: &Path) {
    let file = dir.join("themes/mine.toml");
    fs::set_permissions(&file, Permissions::from_mode(0o400)).unwrap();
}

/// A value for `field` that Index does not have.
fn other(field: &str) -> toml::Value {
    match field {
        "duration" => 700.into(),
        "easing" => "ease-in".into(),
        "travel" => 12.into(),
        _ => 0.9.into(),
    }
}

/// The theme that the page is drawn in while reduced motion is on.
fn reduced() -> Theme {
    let file = ThemeFile::from_toml_str(CLASSIC_TOML).unwrap();
    let options = ResolveOptions {
        mode: Mode::Dark,
        reduce_motion: true,
    };
    Theme::resolve(&file, options).unwrap()
}

/// Presses Tab until the focus is in the row of `path`, on its first control.
#[track_caller]
fn tab_to(keys: &mut Keyboard, open: &Open, path: &str) {
    for _ in 0..600 {
        keys.tab(open, 1);
        if keys.in_id(open, &format!("theme-motion:{path}")) {
            return;
        }
    }
    panic!("Tab never reaches {path}");
}

#[test]
fn a_theme_of_your_own_has_every_value_of_every_transition() {
    isolated(|dir| {
        let mut open = mine(dir);
        assert!(open.shows("Motion"));
        assert_eq!(texts(&open, "theme-motion:motion.popover.duration"), None);
        all_parts(&mut open);
        for path in paths() {
            assert_row(&open, &path, &[&path, "From Index"]);
        }
        assert_row(&open, "motion.popover.duration", &["120 ms"]);
        assert_row(&open, "motion.popover.travel", &["4 px"]);
        assert_row(&open, "motion.wake.scale", &["1"]);
        for path in [
            "motion.hover.travel",
            "motion.hover.scale",
            "motion.wake.travel",
            "motion.toast_in.scale",
        ] {
            assert_eq!(texts(&open, &format!("theme-motion:{path}")), None);
        }
        // What Midgard fixes.
        for word in ["breathe", "marquee", "indeterminate", "toast_idle"] {
            let path = format!("theme-motion:motion.{word}.duration");
            assert_eq!(texts(&open, &path), None);
        }
    });
}

#[test]
fn a_built_in_theme_has_no_motion_to_edit() {
    isolated(|dir| {
        let open = at(dir, &[]);
        assert!(!open.shows("Motion"));
    });
}

#[test]
fn a_value_is_set_and_reset_and_only_it_is_written() {
    isolated(|dir| {
        let mut open = mine(dir);
        all_parts(&mut open);
        for path in paths() {
            let value = other(path.rsplit('.').next().unwrap());
            choose_value(&mut open, &path, value.clone());
            saved(&mut open);
            assert!(open.page.themes.error().is_none(), "{path}");
            assert_eq!(written(&open, &path), Some(value), "{path}");
            assert_row(&open, &path, &["Set in your theme"]);
            reset(&mut open, &path);
            saved(&mut open);
            assert_eq!(written(&open, &path), None, "{path}");
            assert_row(&open, &path, &["From Index"]);
        }
        let file = user_theme(&open, "mine");
        assert!(file.starts_with(OWN.trim_end()), "{file}");
    });
}

#[test]
fn one_change_writes_one_key_and_the_apps_draw_it() {
    isolated(|dir| {
        let mut open = mine(dir);
        choose_value(&mut open, "motion.popover.duration", 800);
        saved(&mut open);
        assert_eq!(
            user_theme(&open, "mine"),
            format!("{OWN}\n[motion.popover]\nduration = 800\n")
        );
        let popover = drawn(&open).popover;
        assert_eq!((popover.duration, popover.easing), (800, Easing::EaseOut));
        assert_eq!(popover.travel, 4.0);
    });
}

#[test]
fn a_change_leaves_what_is_past_a_slider_as_the_file_has_it() {
    isolated(|dir| {
        let own = format!("{OWN}\n[motion]\npopover = {{ duration = 5000, travel = -4 }} # mine\n");
        let mut open = with(dir, &own);
        part(&mut open, "popover");
        assert_row(&open, "motion.popover.duration", &["5000 ms"]);
        assert_row(&open, "motion.popover.travel", &["-4 px"]);
        choose_value(&mut open, "motion.popover.easing", "linear");
        saved(&mut open);
        assert!(open.page.themes.error().is_none());
        let now = own.replace("travel = -4 }", "travel = -4, easing = \"linear\" }");
        assert_eq!(user_theme(&open, "mine"), now);
    });
}

#[test]
fn a_value_stays_within_its_limits() {
    isolated(|dir| {
        let mut open = mine(dir);
        for (path, chosen, saved_as) in [
            ("motion.popover.duration", 100_000.into(), 2000.into()),
            // Away from the floor first.
            ("motion.hover.duration", 500.into(), 500.into()),
            ("motion.hover.duration", (-5).into(), 0.into()),
            ("motion.popover.travel", 500.into(), 32.into()),
            ("motion.popover.travel", (-5).into(), 0.into()),
            ("motion.popover.scale", 20.into(), toml::Value::from(1.5)),
            ("motion.wake.scale", 0.into(), toml::Value::from(0.5)),
        ] {
            choose_value(&mut open, path, toml::Value::clone(&chosen));
            saved(&mut open);
            assert_eq!(written(&open, path), Some(saved_as), "{path}");
        }
        choose_value(&mut open, "motion.wake.duration", f64::NAN);
        saved(&mut open);
        assert_eq!(written(&open, "motion.wake.duration"), None);
    });
}

#[test]
fn a_key_that_the_editor_does_not_offer_is_not_written() {
    isolated(|dir| {
        let mut open = mine(dir);
        for path in [
            "motion.hover.travel",
            "motion.toast_in.scale",
            "motion.wake.travel",
            "motion.breathe.period",
            "motion.toast_idle.duration",
        ] {
            choose_value(&mut open, path, 7);
            saved(&mut open);
        }
        assert_eq!(user_theme(&open, "mine"), OWN);
    });
}

#[test]
fn easing_is_chosen_from_the_five_that_a_theme_file_accepts() {
    isolated(|dir| {
        let mut open = mine(dir);
        part(&mut open, "flash");
        let path = "motion.flash.easing";
        let mut keys = Keyboard::sized(TALL);
        tab_to(&mut keys, &open, path);
        let mut walk = |open: &mut Open, key| {
            let mut found = Vec::new();
            for _ in 0..7 {
                keys.key(open, key);
                saved(open);
                let now = written(open, path);
                let now = now.and_then(|now| now.as_str().map(str::to_owned));
                if let Some(now) = now
                    && found.last() != Some(&now)
                {
                    found.push(now);
                }
            }
            found
        };
        // Index has `linear` here, the first of them.
        let down = walk(&mut open, Named::ArrowDown);
        assert_eq!(down, ["ease", "ease-in", "ease-out", "ease-in-out"]);
        assert_eq!(drawn(&open).flash.easing, Easing::EaseInOut);
        let up = walk(&mut open, Named::ArrowUp);
        assert_eq!(up, ["ease-out", "ease-in", "ease", "linear"]);
        assert!(open.page.themes.error().is_none());
    });
}

#[test]
fn reduced_motion_says_that_the_values_are_saved_but_not_played() {
    isolated(|dir| {
        let mut open = mine(dir);
        part(&mut open, "popover");
        let says = |open: &Open, theme: &Theme| {
            let mut ui = simulator::simulator(open.page.view(theme));
            ui.find(NOTE).is_ok()
        };
        let reduced = reduced();
        assert!(!says(&open, &Theme::classic(Mode::Dark)));
        assert!(says(&open, &reduced));
        // The values are still the file's, and are saved.
        choose_value(&mut open, "motion.popover.duration", 900);
        saved(&mut open);
        assert_eq!(written(&open, "motion.popover.duration"), Some(900.into()));
        assert_row(&open, "motion.popover.duration", &["900 ms"]);
        assert!(says(&open, &reduced));
    });
}

#[test]
fn reduced_motion_that_comes_on_does_not_move_the_focus() {
    isolated(|dir| {
        let mut open = mine(dir);
        part(&mut open, "popover");
        let mut keys = Keyboard::sized(TALL);
        tab_to(&mut keys, &open, "motion.popover.duration");
        keys.look(&mut open);
        let stop = keys.stop(&open);
        keys.theme = reduced();
        keys.look(&mut open);
        assert_eq!(keys.stop(&open), stop);
    });
}

#[test]
fn a_theme_on_no_other_can_lose_only_what_may_be_left_out() {
    isolated(|dir| {
        let index = midgard::theme::Catalog::builtin().load("index").unwrap();
        let text = index.to_toml_string().unwrap();
        let text = text
            .replace("id = \"index\"", "id = \"mine\"")
            .replace("name = \"Index\"", "name = \"My theme\"");
        let mut open = with(dir, &text);
        all_parts(&mut open);
        for path in ["motion.popover.duration", "motion.popover.easing"] {
            reset(&mut open, path);
            saved(&mut open);
            assert_eq!(user_theme(&open, "mine"), text, "{path}");
        }
        for path in ["motion.popover.travel", "motion.popover.scale"] {
            reset(&mut open, path);
            saved(&mut open);
            assert!(open.page.themes.error().is_none(), "{path}");
            assert_eq!(written(&open, path), None, "{path}");
            assert_row(&open, path, &["Midgard's own value"]);
        }
    });
}

#[test]
fn leaving_the_page_saves_a_motion_value_that_waits() {
    isolated(|dir| {
        let mut open = mine(dir);
        choose_value(&mut open, "motion.popover.duration", 640);
        assert!(!open.page.themes.is_saving());
        let task = Page::left(&mut open.page);
        assert!(task.units() > 0);
        assert!(open.page.themes.is_saving());
        assert!(open.store.finish(LIMIT));
        assert_eq!(written(&open, "motion.popover.duration"), Some(640.into()));
    });
}

#[test]
fn a_failed_save_shows_at_its_row_and_the_value_goes_back() {
    isolated(|dir| {
        let mut open = mine(dir);
        part(&mut open, "popover");
        read_only(dir);
        let path = "motion.popover.duration";
        choose_value(&mut open, path, 900);
        saved(&mut open);
        let error = open.page.themes.error().unwrap().to_string();
        assert!(error.starts_with("The change was not saved: "), "{error}");
        assert_row(&open, path, &["120 ms", &error]);
        assert!(!row(&open, path).contains("900 ms"));
        assert!(
            texts(&open, "theme-value-failure")
                .unwrap()
                .contains(&error)
        );
        assert_eq!(user_theme(&open, "mine"), OWN);
        // With the part closed, the top of the page has it.
        part(&mut open, "popover");
        assert!(open.shows(&error));
    });
}

#[test]
fn closing_a_failure_puts_the_focus_on_its_control() {
    isolated(|dir| {
        let mut open = mine(dir);
        part(&mut open, "popover");
        read_only(dir);
        let path = "motion.popover.duration";
        let mut keys = Keyboard::sized(TALL);
        tab_to(&mut keys, &open, path);
        let slider = keys.stop(&open);
        keys.press(&mut open, Named::ArrowRight);
        saved(&mut open);
        assert!(open.page.themes.error().is_some());
        // Reset, and then the button of the message.
        keys.tab(&open, 2);
        keys.press(&mut open, Named::Enter);
        assert!(open.page.themes.error().is_none());
        assert_eq!(keys.stop(&open), slider);
    });
}

#[test]
fn closing_a_failure_of_a_part_that_is_closed_leaves_the_focus_alone() {
    isolated(|dir| {
        let mut open = mine(dir);
        read_only(dir);
        part(&mut open, "wake");
        choose_value(&mut open, "motion.wake.duration", 900);
        saved(&mut open);
        assert!(open.page.themes.error().is_some());
        part(&mut open, "wake");
        let task = open
            .page
            .update(Message::Editor(editor::Message::DismissFailure));
        assert!(open.page.themes.error().is_none());
        assert_eq!(task.units(), 0);
    });
}

#[test]
fn the_motion_controls_work_from_the_keyboard() {
    isolated(|dir| {
        let mut open = mine(dir);
        part(&mut open, "popover");
        let mut keys = Keyboard::sized(TALL);
        let duration = "motion.popover.duration";
        tab_to(&mut keys, &open, duration);
        keys.press(&mut open, Named::End);
        assert_row(&open, duration, &["2000 ms"]);
        keys.press(&mut open, Named::Home);
        assert_row(&open, duration, &["0 ms"]);
        keys.press(&mut open, Named::ArrowRight);
        saved(&mut open);
        assert_eq!(written(&open, duration), Some(10.into()));
        keys.tab(&open, 1);
        keys.press(&mut open, Named::Enter);
        saved(&mut open);
        assert_eq!(written(&open, duration), None);

        let scale = "motion.popover.scale";
        tab_to(&mut keys, &open, scale);
        keys.press(&mut open, Named::ArrowLeft);
        saved(&mut open);
        assert_eq!(written(&open, scale), Some(0.99.into()));
    });
}

#[test]
fn reset_stands_beside_its_control_in_a_wide_window() {
    isolated(|dir| {
        let mut open = mine(dir);
        part(&mut open, "popover");
        for field in ["duration", "easing"] {
            let path = format!("motion.popover.{field}");
            let mut keys = Keyboard::sized(TALL);
            tab_to(&mut keys, &open, &path);
            let control = keys.focused(&open);
            keys.tab(&open, 1);
            let reset = keys.focused(&open);
            assert!(reset.x > control.x, "{path}: {reset:?} and {control:?}");
            assert!(
                (reset.center().y - control.center().y).abs() < 1.0,
                "{path}: {reset:?} and {control:?}"
            );
        }
    });
}

#[test]
fn the_motion_rows_fit_the_narrowest_window() {
    isolated(|dir| {
        let mut open = mine(dir);
        part(&mut open, "popover");
        let width = SIZES.pane_min_width - SIZES.progress_girth - SIZES.gap_tight;
        let size = Size::new(width, 200_000.0);
        for field in ["duration", "easing", "travel", "scale"] {
            let path = format!("motion.popover.{field}");
            let mut keys = Keyboard::sized(size);
            tab_to(&mut keys, &open, &path);
            keys.tab(&open, 1);
            let reset = keys.focused(&open);
            assert!(
                reset.x + reset.width <= width + 0.5,
                "{path}: {reset:?} in {width}"
            );
            assert!(
                reset.width > SIZES.hit_target_bar,
                "{path}: {reset:?} is squeezed"
            );
        }
    });
}

#[test]
fn the_search_finds_the_page_by_the_words_for_motion() {
    let open = Open::new(&[]);
    let keywords = Page::keywords(&open.page);
    for word in ["motion", "duration", "easing", "travel", "scale"] {
        assert!(keywords.contains(&word), "{word}: {keywords:?}");
    }
}
