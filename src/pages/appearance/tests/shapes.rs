//! The corners, strokes and shadows of the theme editor.

use midgard::theme::{Elevation, Geometry};

use super::colors::{TALL, choose_value, reset, saved, send, texts};
use super::editor::{Keyboard, at, choose, isolated, user_theme};
use super::*;
use crate::pages::appearance::editor::{self, Part};

/// A theme of the user's own on Index, with a comment.
const OWN: &str = "\
# my theme
schema = 2
id = \"mine\"
extends = \"index\"
name = \"My theme\"
";

const RADII: [&str; 13] = [
    "control",
    "row",
    "checkbox",
    "knob",
    "tile",
    "inset",
    "card",
    "popover",
    "popover_wide",
    "window",
    "selection",
    "indicator",
    "avatar",
];

const STROKES: [&str; 8] = [
    "hairline",
    "rule_strong",
    "ring",
    "ring_offset",
    "window_border",
    "control_border",
    "checkbox_border",
    "icon",
];

const OVERLAY: &str = "grounds.light.elevation.overlay.shadow";

fn with(dir: &Path, own: &str) -> Open {
    let choice = choose("mine");
    at(dir, &[("theme.toml", &choice), ("themes/mine.toml", own)])
}

fn mine(dir: &Path) -> Open {
    with(dir, OWN)
}

fn part(open: &mut Open, part: Part) {
    send(open, editor::Message::ToggleShapes(part));
}

fn light(open: &mut Open) {
    part(open, Part::Ground("light".to_owned()));
}

#[track_caller]
fn row(open: &Open, path: &str) -> String {
    texts(open, &format!("theme-shape:{path}")).unwrap_or_else(|| panic!("{path} has no row"))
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

/// The geometry and the light ground's elevation that the apps draw.
fn drawn(open: &Open) -> (Geometry, Elevation) {
    let themes = open.page.themes.value().unwrap();
    let mine = themes.iter().find(|theme| theme.id == "mine").unwrap();
    let looks = mine.looks.as_ref().unwrap().in_mode(Mode::Light);
    (looks.geometry, looks.shell.elevation)
}

fn shadow(color: &str, y: i64, blur: i64) -> toml::Value {
    let mut table = toml::Table::new();
    table.insert("color".into(), color.into());
    table.insert("y".into(), y.into());
    table.insert("blur".into(), blur.into());
    table.into()
}

fn read_only(dir: &Path) {
    let file = dir.join("themes/mine.toml");
    fs::set_permissions(&file, Permissions::from_mode(0o400)).unwrap();
}

#[test]
fn a_theme_of_your_own_has_every_corner_stroke_and_level() {
    isolated(|dir| {
        let mut open = mine(dir);
        assert_eq!(texts(&open, "theme-shape:geometry.radius.control"), None);
        part(&mut open, Part::Corners);
        part(&mut open, Part::Strokes);
        light(&mut open);
        part(&mut open, Part::Ground("dark".to_owned()));
        for name in RADII {
            let path = format!("geometry.radius.{name}");
            assert_row(&open, &path, &[&path, "From Index"]);
        }
        for name in STROKES {
            let path = format!("geometry.stroke.{name}");
            assert_row(&open, &path, &[&path, "From Index"]);
        }
        for ground in ["light", "dark"] {
            for level in ["popover", "overlay", "window"] {
                for of in ["shadow", "outline"] {
                    let path = format!("grounds.{ground}.elevation.{level}.{of}");
                    assert_row(&open, &path, &[&path, "From Index"]);
                }
            }
        }
        let overlay = format!("{OVERLAY}.blur");
        assert_row(&open, OVERLAY, &[&overlay, "32 px", "12 px"]);
        assert!(!row(&open, "grounds.light.elevation.popover.shadow").contains(".blur"));
    });
}

#[test]
fn a_built_in_theme_has_no_shapes_to_edit() {
    isolated(|dir| {
        let open = at(dir, &[]);
        assert!(!open.shows("Corners, strokes and shadows"));
    });
}

#[test]
fn a_value_is_set_and_reset_and_only_it_is_written() {
    isolated(|dir| {
        let mut open = mine(dir);
        part(&mut open, Part::Corners);
        part(&mut open, Part::Strokes);
        light(&mut open);
        let radii = RADII.map(|name| (format!("geometry.radius.{name}"), toml::Value::from(5)));
        let strokes = STROKES.map(|name| (format!("geometry.stroke.{name}"), toml::Value::from(3)));
        let others = [
            (
                "grounds.light.elevation.window.outline".to_owned(),
                "#abcdef".into(),
            ),
            (OVERLAY.to_owned(), shadow("#102030", 4, 8)),
        ];
        for (path, value) in radii.into_iter().chain(strokes).chain(others) {
            choose_value(&mut open, &path, value.clone());
            saved(&mut open);
            assert!(open.page.themes.error().is_none(), "{path}");
            assert_eq!(written(&open, &path), Some(value), "{path}");
            assert_row(&open, &path, &["Set in your theme"]);
            reset(&mut open, &path);
            saved(&mut open);
            assert_eq!(written(&open, &path), None, "{path}");
            assert!(!row(&open, &path).contains("Set in your theme"), "{path}");
        }
        let file = user_theme(&open, "mine");
        assert!(file.starts_with(OWN.trim_end()), "{file}");
    });
}

#[test]
fn one_change_writes_one_key_and_the_theme_that_the_apps_draw_has_it() {
    isolated(|dir| {
        let mut open = mine(dir);
        choose_value(&mut open, "geometry.radius.control", 8);
        saved(&mut open);
        assert_eq!(
            user_theme(&open, "mine"),
            format!("{OWN}\n[geometry.radius]\ncontrol = 8\n")
        );
        assert_eq!(drawn(&open).0.radius.control, 8.0);
    });
}

#[test]
fn a_value_stays_within_its_limits() {
    isolated(|dir| {
        let mut open = mine(dir);
        // Away from the floors first, which Index has these at.
        for path in ["geometry.stroke.ring", "geometry.stroke.window_border"] {
            choose_value(&mut open, path, 4);
            saved(&mut open);
        }
        for (path, chosen, kept) in [
            ("geometry.stroke.ring", 1.0, toml::Value::from(2)),
            ("geometry.stroke.ring", 0.0, 2.into()),
            ("geometry.stroke.window_border", 1.5, 2.into()),
            ("geometry.stroke.window_border", -1.0, 2.into()),
            ("geometry.stroke.hairline", -1.0, 0.into()),
            ("geometry.stroke.ring_offset", -2.0, (-2).into()),
            ("geometry.radius.control", -3.0, 0.into()),
            ("geometry.radius.card", 5000.0, 999.into()),
        ] {
            choose_value(&mut open, path, chosen);
            saved(&mut open);
            assert!(open.page.themes.error().is_none(), "{path} {chosen}");
            assert_eq!(written(&open, path), Some(kept), "{path} {chosen}");
        }
        for refused in [f64::NAN, f64::INFINITY] {
            choose_value(&mut open, "geometry.radius.control", refused);
            saved(&mut open);
            assert_eq!(written(&open, "geometry.radius.control"), Some(0.into()));
        }
        choose_value(&mut open, OVERLAY, shadow("#102030", -500, -4));
        saved(&mut open);
        assert_eq!(written(&open, OVERLAY), Some(shadow("#102030", -64, 0)));
    });
}

#[test]
fn a_key_that_no_editor_has_is_not_written() {
    isolated(|dir| {
        let mut open = mine(dir);
        for path in ["geometry.sizes.hit_target_bar", "geometry.stroke.focus"] {
            choose_value(&mut open, path, 0);
        }
        saved(&mut open);
        assert_eq!(user_theme(&open, "mine"), OWN);
    });
}

/// Presses Tab until the focus is in the row of `path`, on its first control.
#[track_caller]
fn tab_to(keys: &mut Keyboard, open: &Open, path: &str) {
    for _ in 0..600 {
        keys.tab(open, 1);
        if keys.in_id(open, &format!("theme-shape:{path}")) {
            return;
        }
    }
    panic!("Tab never reaches {path}");
}

#[test]
fn a_shadow_goes_to_none_and_back_with_its_palette_color() {
    isolated(|dir| {
        let mut open = mine(dir);
        light(&mut open);
        let before = drawn(&open).1.overlay.shadow.expect("Index has one");
        let mut keys = Keyboard::sized(TALL);
        tab_to(&mut keys, &open, OVERLAY);
        let choice = keys.stop(&open);
        keys.press(&mut open, Named::ArrowLeft);
        saved(&mut open);
        assert_eq!(written(&open, OVERLAY), Some("none".into()));
        assert_eq!(drawn(&open).1.overlay.shadow, None);
        assert!(!row(&open, OVERLAY).contains(".blur"));
        assert_eq!(keys.stop(&open), choice);
        keys.press(&mut open, Named::ArrowRight);
        saved(&mut open);
        assert_eq!(written(&open, OVERLAY), Some(shadow("@black/0.16", 12, 32)));
        assert_eq!(drawn(&open).1.overlay.shadow, Some(before));
        assert_eq!(keys.stop(&open), choice);
    });
}

#[test]
fn a_level_without_a_shadow_can_get_one() {
    isolated(|dir| {
        let mut open = mine(dir);
        light(&mut open);
        let path = "grounds.light.elevation.popover.shadow";
        let mut keys = Keyboard::sized(TALL);
        tab_to(&mut keys, &open, path);
        keys.press(&mut open, Named::ArrowRight);
        saved(&mut open);
        assert!(open.page.themes.error().is_none());
        // As the overlay of the same ground.
        assert_eq!(written(&open, path), Some(shadow("@black/0.16", 12, 32)));
        assert!(drawn(&open).1.popover.shadow.is_some());
    });
}

#[test]
fn a_theme_with_no_shadow_at_all_can_get_one() {
    isolated(|dir| {
        let own = format!("{OWN}\n[grounds.light.elevation.overlay]\nshadow = \"none\"\n");
        let mut open = with(dir, &own);
        light(&mut open);
        let mut keys = Keyboard::sized(TALL);
        tab_to(&mut keys, &open, OVERLAY);
        keys.press(&mut open, Named::ArrowRight);
        saved(&mut open);
        assert!(open.page.themes.error().is_none());
        assert!(drawn(&open).1.overlay.shadow.is_some());
    });
}

#[test]
fn a_change_of_the_offset_or_blur_keeps_the_palette_color() {
    isolated(|dir| {
        let mut open = mine(dir);
        light(&mut open);
        let mut keys = Keyboard::sized(TALL);
        tab_to(&mut keys, &open, OVERLAY);
        // The choice, Reset, the color and then the offset.
        keys.tab(&open, 3);
        keys.press(&mut open, Named::ArrowRight);
        saved(&mut open);
        assert_eq!(written(&open, OVERLAY), Some(shadow("@black/0.16", 13, 32)));
        keys.tab(&open, 1);
        keys.press(&mut open, Named::ArrowLeft);
        saved(&mut open);
        assert_eq!(written(&open, OVERLAY), Some(shadow("@black/0.16", 13, 31)));
    });
}

/// A theme whose overlay shadow is `wrote`, with the focus on the control of it that is
/// `tabs` stops after the choice.
fn on_shadow(dir: &Path, wrote: &str, tabs: usize) -> (Open, Keyboard, String) {
    let own = format!("{OWN}\n[grounds.light.elevation.overlay]\nshadow = {wrote}\n");
    let mut open = with(dir, &own);
    light(&mut open);
    let mut keys = Keyboard::sized(TALL);
    tab_to(&mut keys, &open, OVERLAY);
    keys.tab(&open, tabs);
    (open, keys, own)
}

#[test]
fn a_change_of_the_offset_leaves_a_blur_past_the_slider_as_it_was() {
    isolated(|dir| {
        let wrote = r##"{ color = "#102030", y = 4, blur = -4 } # mine"##;
        let (mut open, mut keys, own) = on_shadow(dir, wrote, 3);
        keys.press(&mut open, Named::ArrowRight);
        saved(&mut open);
        assert!(open.page.themes.error().is_none());
        assert_eq!(user_theme(&open, "mine"), own.replace("y = 4", "y = 5"));
    });
}

#[test]
fn a_change_of_the_blur_leaves_an_offset_past_the_slider_as_it_was() {
    isolated(|dir| {
        let wrote = r##"{ color = "#102030", y = 100, blur = 8 }"##;
        let (mut open, mut keys, own) = on_shadow(dir, wrote, 4);
        keys.press(&mut open, Named::ArrowRight);
        saved(&mut open);
        assert!(open.page.themes.error().is_none());
        assert_eq!(
            user_theme(&open, "mine"),
            own.replace("blur = 8", "blur = 9")
        );
    });
}

#[test]
fn a_change_of_the_color_leaves_the_offset_and_the_blur_as_they_were() {
    isolated(|dir| {
        let wrote = r##"{ color = "#102030", y = 100.123456, blur = -4 }"##;
        let (mut open, mut keys, own) = on_shadow(dir, wrote, 2);
        keys.key(&mut open, Named::Enter);
        keys.key(&mut open, Named::ArrowUp);
        keys.key(&mut open, Named::Enter);
        saved(&mut open);
        assert!(open.page.themes.error().is_none());
        let color = written(&open, &format!("{OVERLAY}.color")).unwrap();
        let color = color.as_str().unwrap();
        assert_ne!(color, "#102030");
        assert_eq!(user_theme(&open, "mine"), own.replace("#102030", color));
    });
}

#[test]
fn a_shadow_that_is_given_back_is_as_it_was_taken_away() {
    isolated(|dir| {
        let wrote = r##"{ color = "#102030", y = 100, blur = -4 }"##;
        let (mut open, mut keys, _) = on_shadow(dir, wrote, 0);
        keys.press(&mut open, Named::ArrowLeft);
        saved(&mut open);
        keys.press(&mut open, Named::ArrowRight);
        saved(&mut open);
        assert_eq!(written(&open, OVERLAY), Some(shadow("#102030", 100, -4)));
    });
}

#[test]
fn a_shadow_under_its_own_header_over_none_cannot_be_reset() {
    isolated(|dir| {
        let own = format!(
            "{OWN}\n[grounds.light.elevation.popover.shadow]\ncolor = \"#102030\"\ny = 4\nblur = 8\n"
        );
        let mut open = with(dir, &own);
        light(&mut open);
        let path = "grounds.light.elevation.popover.shadow";
        reset(&mut open, path);
        saved(&mut open);
        assert!(open.page.themes.error().is_some());
        assert_eq!(user_theme(&open, "mine"), own);
    });
}

#[test]
fn a_radius_slider_has_the_usual_radii_and_then_the_pill() {
    isolated(|dir| {
        let mut open = mine(dir);
        part(&mut open, Part::Corners);
        let path = "geometry.radius.card";
        let mut keys = Keyboard::sized(TALL);
        tab_to(&mut keys, &open, path);
        for (pressed, says) in [
            (Named::End, "999 px"),
            (Named::ArrowLeft, "64 px"),
            (Named::ArrowRight, "999 px"),
            (Named::PageDown, "64 px"),
            (Named::Home, "0 px"),
        ] {
            keys.press(&mut open, pressed);
            assert_row(&open, path, &[says]);
        }
        saved(&mut open);

        // A pointer in the middle of the slider.
        let at = keys.focused(&open).center();
        let messages = keys.with(&open, |ui, renderer| {
            let mut messages = Vec::new();
            let button = mouse::Button::Left;
            let events = [
                Input::Mouse(mouse::Event::ButtonPressed(button)),
                Input::Mouse(mouse::Event::ButtonReleased(button)),
            ];
            let cursor = mouse::Cursor::Available(at);
            let null = &mut clipboard::Null;
            let _ = ui.update(&events, cursor, renderer, null, &mut messages);
            messages
        });
        for message in messages {
            open.update(message);
        }
        saved(&mut open);
        let chosen = written(&open, path).and_then(|value| value.as_integer());
        assert!(
            chosen.is_some_and(|chosen| (28..=38).contains(&chosen)),
            "{chosen:?}"
        );
    });
}

#[test]
fn a_shadow_that_the_user_wrote_as_a_table_of_its_own_changes_in_place() {
    isolated(|dir| {
        let table = "\
[grounds.light.elevation.overlay.shadow]
color = \"#102030\" # mine
y = 4
blur = 8
";
        let own = format!("{OWN}\n{table}");
        let mut open = with(dir, &own);
        light(&mut open);
        choose_value(&mut open, OVERLAY, shadow("#102030", 6, 8));
        saved(&mut open);
        assert!(open.page.themes.error().is_none());
        assert_eq!(user_theme(&open, "mine"), own.replace("y = 4", "y = 6"));
        // The library cannot put a word where the file has a header.
        choose_value(&mut open, OVERLAY, "none");
        saved(&mut open);
        assert!(open.page.themes.error().is_some());
        assert_eq!(user_theme(&open, "mine"), own.replace("y = 4", "y = 6"));
        reset(&mut open, OVERLAY);
        saved(&mut open);
        assert!(open.page.themes.error().is_none());
        assert_row(&open, OVERLAY, &["From Index", "32 px"]);
        assert_eq!(drawn(&open).1.overlay.shadow.unwrap().blur, 32.0);
    });
}

#[test]
fn a_theme_on_no_other_cannot_lose_what_it_needs() {
    isolated(|dir| {
        let index = midgard::theme::Catalog::builtin().load("index").unwrap();
        let text = index.to_toml_string().unwrap();
        let text = text
            .replace("id = \"index\"", "id = \"mine\"")
            .replace("name = \"Index\"", "name = \"My theme\"");
        let mut open = with(dir, &text);
        light(&mut open);
        for path in [
            "geometry.radius.control",
            "geometry.stroke.ring",
            OVERLAY,
            "grounds.light.elevation.overlay.outline",
        ] {
            reset(&mut open, path);
            saved(&mut open);
        }
        assert!(open.page.themes.error().is_none());
        assert_eq!(user_theme(&open, "mine"), text);
    });
}

#[test]
fn leaving_the_page_saves_a_shape_that_waits() {
    isolated(|dir| {
        let mut open = mine(dir);
        choose_value(&mut open, "geometry.radius.card", 7);
        assert!(!open.page.themes.is_saving());
        let task = Page::left(&mut open.page);
        assert!(task.units() > 0);
        assert!(open.page.themes.is_saving());
        assert!(open.store.finish(LIMIT));
        assert_eq!(written(&open, "geometry.radius.card"), Some(7.into()));
    });
}

#[test]
fn a_failed_save_shows_at_its_row_and_the_value_goes_back() {
    isolated(|dir| {
        let mut open = mine(dir);
        part(&mut open, Part::Corners);
        read_only(dir);
        let path = "geometry.radius.control";
        choose_value(&mut open, path, 20);
        saved(&mut open);
        let error = open.page.themes.error().unwrap().to_string();
        assert!(error.starts_with("The change was not saved: "), "{error}");
        assert_row(&open, path, &["2 px", &error]);
        assert!(!row(&open, path).contains("20 px"));
        assert!(
            texts(&open, "theme-value-failure")
                .unwrap()
                .contains(&error)
        );
        assert_eq!(user_theme(&open, "mine"), OWN);
        // With the part closed, the top of the page has it.
        part(&mut open, Part::Corners);
        assert!(open.shows(&error));
    });
}

#[test]
fn closing_a_failure_puts_the_focus_on_its_control() {
    isolated(|dir| {
        let mut open = mine(dir);
        light(&mut open);
        read_only(dir);
        let mut keys = Keyboard::sized(TALL);
        tab_to(&mut keys, &open, OVERLAY);
        let choice = keys.stop(&open);
        keys.press(&mut open, Named::ArrowLeft);
        saved(&mut open);
        assert!(open.page.themes.error().is_some());
        assert_row(&open, OVERLAY, &[".blur"]);
        // Reset, the three controls of the shadow, and then the button of the message.
        keys.tab(&open, 5);
        keys.press(&mut open, Named::Enter);
        assert!(open.page.themes.error().is_none());
        assert_eq!(keys.stop(&open), choice);
    });
}

#[test]
fn closing_a_failure_of_a_part_that_is_closed_leaves_the_focus_alone() {
    isolated(|dir| {
        let mut open = mine(dir);
        read_only(dir);
        for (path, value, of) in [
            ("geometry.radius.control", 20.into(), Part::Corners),
            ("geometry.stroke.ring", 4.into(), Part::Strokes),
            (
                OVERLAY,
                toml::Value::from("none"),
                Part::Ground("light".to_owned()),
            ),
        ] {
            part(&mut open, of.clone());
            choose_value(&mut open, path, value);
            saved(&mut open);
            assert!(open.page.themes.error().is_some(), "{path}");
            part(&mut open, of);
            let task = open
                .page
                .update(Message::Editor(editor::Message::DismissFailure));
            assert!(open.page.themes.error().is_none(), "{path}");
            assert_eq!(task.units(), 0, "{path}");
        }
    });
}

#[test]
fn every_kind_of_control_works_from_the_keyboard() {
    isolated(|dir| {
        let mut open = mine(dir);
        part(&mut open, Part::Strokes);
        light(&mut open);
        let mut keys = Keyboard::sized(TALL);
        let ring = "geometry.stroke.ring";
        tab_to(&mut keys, &open, ring);
        keys.press(&mut open, Named::End);
        assert_row(&open, ring, &["8 px"]);
        keys.press(&mut open, Named::Home);
        assert_row(&open, ring, &["2 px"]);
        keys.press(&mut open, Named::ArrowRight);
        saved(&mut open);
        assert_eq!(written(&open, ring), Some(2.5.into()));
        keys.tab(&open, 1);
        keys.press(&mut open, Named::Enter);
        saved(&mut open);
        assert_eq!(written(&open, ring), None);

        // A color picker: open it, take some of the value away, and keep it.
        let outline = "grounds.light.elevation.overlay.outline";
        tab_to(&mut keys, &open, outline);
        let picker = keys.stop(&open);
        keys.key(&mut open, Named::Enter);
        keys.key(&mut open, Named::ArrowDown);
        keys.key(&mut open, Named::Enter);
        saved(&mut open);
        assert!(written(&open, outline).is_some());
        assert_eq!(keys.stop(&open), picker);
    });
}

#[test]
fn a_shadow_color_that_is_chosen_and_taken_back_keeps_the_palette_color() {
    isolated(|dir| {
        let mut open = mine(dir);
        light(&mut open);
        let mut keys = Keyboard::sized(TALL);
        tab_to(&mut keys, &open, OVERLAY);
        keys.tab(&open, 2);
        // Up from black, which has no value to take away.
        keys.key(&mut open, Named::Enter);
        keys.key(&mut open, Named::ArrowUp);
        keys.key(&mut open, Named::Escape);
        saved(&mut open);
        assert_eq!(user_theme(&open, "mine"), OWN);
        keys.key(&mut open, Named::Enter);
        keys.key(&mut open, Named::ArrowUp);
        keys.key(&mut open, Named::Enter);
        saved(&mut open);
        let color = written(&open, &format!("{OVERLAY}.color"));
        let color = color.unwrap_or_else(|| panic!("{}", user_theme(&open, "mine")));
        assert!(color.as_str().unwrap().starts_with('#'), "{color:?}");
    });
}

#[test]
fn a_ground_that_comes_from_outside_does_not_move_the_focus() {
    isolated(|dir| {
        let mut open = mine(dir);
        light(&mut open);
        let mut keys = Keyboard::sized(TALL);
        tab_to(&mut keys, &open, "grounds.light.elevation.popover.outline");
        let focused = keys.stop(&open);
        // A ground that stands before the light one.
        let own = format!(
            "{OWN}\n[grounds.aaa]\nextends = \"dark\"\n\n[modes.light]\nwindow = \"aaa\"\n"
        );
        fs::write(dir.join("themes/mine.toml"), own).unwrap();
        open.until("the ground is read", |page| {
            let themes = page.themes.value().unwrap();
            let mine = themes.iter().find(|theme| theme.id == "mine").unwrap();
            let written = mine.written.as_deref();
            written.is_some_and(|written| written.ground("aaa").is_some())
        });
        keys.look(&mut open);
        assert!(keys.in_id(&open, "theme-shape:grounds.light.elevation.popover.outline"));
        assert!(keys.stop(&open) >= focused);
    });
}

#[test]
fn the_rows_fit_the_narrowest_window() {
    isolated(|dir| {
        let mut open = mine(dir);
        part(&mut open, Part::Corners);
        light(&mut open);
        let width = SIZES.pane_min_width - SIZES.progress_girth - SIZES.gap_tight;
        let size = Size::new(width, 200_000.0);
        for path in ["geometry.radius.control", OVERLAY] {
            let mut keys = Keyboard::sized(size);
            tab_to(&mut keys, &open, path);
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
fn the_search_finds_the_page_by_the_words_for_shapes() {
    let open = Open::new(&[]);
    let keywords = Page::keywords(&open.page);
    for word in ["corner", "radius", "stroke", "border", "shadow", "outline"] {
        assert!(keywords.contains(&word), "{word}: {keywords:?}");
    }
}
