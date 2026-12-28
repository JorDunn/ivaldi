//! The fonts and type sizes of the theme editor.

use midgard::fonts::FontFamilies;
use midgard::theme::TypeRole;

use super::colors::{TALL, choose_value, reset, saved, send, texts};
use super::editor::{Keyboard, at, choose, isolated, user_theme};
use super::*;
use crate::pages::appearance::editor;

/// A theme of the user's own on Index, with a font of its own and a comment.
const OWN: &str = "\
# my theme
schema = 2
id = \"mine\"
extends = \"index\"
name = \"My theme\"

[families]
ui = \"No Such Font\" # mine
";

fn mine(dir: &Path) -> Open {
    let choice = choose("mine");
    let mut open = at(dir, &[("theme.toml", &choice), ("themes/mine.toml", OWN)]);
    let fonts: FontFamilies = ["Fira Mono", "Fira Sans", "IBM Plex Mono", "IBM Plex Sans"]
        .into_iter()
        .collect();
    send(&mut open, editor::Message::Fonts(fonts));
    open
}

fn role(open: &mut Open, role: TypeRole) {
    send(open, editor::Message::ToggleRole(role));
}

#[track_caller]
fn row(open: &Open, path: &str) -> String {
    texts(open, &format!("theme-type:{path}")).unwrap_or_else(|| panic!("{path} has no row"))
}

#[track_caller]
fn assert_row(open: &Open, path: &str, has: &[&str]) {
    let row = row(open, path);
    for has in has {
        assert!(row.contains(has), "{path} lacks `{has}`:\n{row}");
    }
}

/// The table of the user's theme file.
fn file(open: &Open) -> toml::Table {
    user_theme(open, "mine").parse().unwrap()
}

fn written(open: &Open, path: &str) -> Option<toml::Value> {
    let table = file(open);
    let mut names = path.split('.');
    let first = table.get(names.next()?)?;
    names
        .try_fold(first, |value, name| value.as_table()?.get(name))
        .cloned()
}

#[test]
fn a_theme_of_your_own_has_families_lines_case_and_every_role() {
    isolated(|dir| {
        let mut open = mine(dir);
        for path in [
            "families.ui",
            "families.display",
            "families.mono",
            "type.metrics.line_height",
            "motifs.label_case",
        ] {
            assert_row(&open, path, &[path]);
        }
        assert!(open.shows("Tracking is saved, but the apps do not draw it yet."));
        for each in TypeRole::ALL {
            let name = each.key();
            assert_eq!(texts(&open, &format!("theme-type:type.{name}.size")), None);
            role(&mut open, each);
            for field in ["family", "size", "weight", "tracking", "case"] {
                // Index leaves some of tracking and case out.
                let path = format!("type.{name}.{field}");
                assert_row(&open, &path, &[&path]);
                assert!(!row(&open, &path).contains("Set in your theme"));
            }
            role(&mut open, each);
        }
    });
}

#[test]
fn a_built_in_theme_has_no_type_to_edit() {
    isolated(|dir| {
        let open = at(dir, &[]);
        assert_eq!(texts(&open, "theme-type:families.ui"), None);
        assert!(!open.shows("Fonts and type sizes"));
    });
}

#[test]
fn a_value_is_set_and_reset_and_only_it_is_written() {
    isolated(|dir| {
        let mut open = mine(dir);
        role(&mut open, TypeRole::Body);
        for (path, value) in [
            ("families.mono", toml::Value::from("Fira Mono")),
            ("type.body.family", "mono".into()),
            ("type.body.size", 15.5.into()),
            ("type.body.weight", 600.into()),
            ("type.body.tracking", 0.05.into()),
            ("type.body.case", "upper".into()),
            ("type.metrics.line_height", 1.5.into()),
            ("motifs.label_case", "upper".into()),
        ] {
            choose_value(&mut open, path, value.clone());
            saved(&mut open);
            assert!(open.page.themes.error().is_none(), "{path}");
            assert_eq!(written(&open, path), Some(value), "{path}");
            assert_row(&open, path, &["Set in your theme"]);
            reset(&mut open, path);
            saved(&mut open);
            assert_eq!(written(&open, path), None, "{path}");
            assert!(!row(&open, path).contains("Set in your theme"), "{path}");
        }
        let file = user_theme(&open, "mine");
        assert!(file.starts_with(OWN.trim_end()), "{file}");
    });
}

#[test]
fn one_change_writes_one_key_and_the_theme_that_the_apps_draw_has_it() {
    isolated(|dir| {
        let mut open = mine(dir);
        role(&mut open, TypeRole::Clock);
        choose_value(&mut open, "type.clock.size", 120);
        saved(&mut open);
        assert_eq!(
            user_theme(&open, "mine"),
            format!("{OWN}\n[type.clock]\nsize = 120\n")
        );
        let themes = open.page.themes.value().unwrap();
        let mine = themes.iter().find(|theme| theme.id == "mine").unwrap();
        let looks = mine.looks.as_ref().unwrap().in_mode(Mode::Dark);
        assert_eq!(looks.typography.role(TypeRole::Clock).size, 120.0);
    });
}

#[test]
fn a_size_and_a_line_height_stay_within_their_limits() {
    isolated(|dir| {
        let mut open = mine(dir);
        role(&mut open, TypeRole::Body);
        role(&mut open, TypeRole::Bar);
        for (path, chosen, kept) in [
            ("type.body.size", 0.0, toml::Value::from(1)),
            ("type.body.size", -4.0, 1.into()),
            ("type.body.size", 201.0, 200.into()),
            ("type.bar.size", 14.0, 14.into()),
            ("type.bar.size", 5.0, 13.into()),
            ("type.metrics.line_height", 0.0, 0.5.into()),
            ("type.metrics.line_height", 9.0, 3.into()),
        ] {
            choose_value(&mut open, path, chosen);
            saved(&mut open);
            assert!(open.page.themes.error().is_none(), "{path} {chosen}");
            assert_eq!(written(&open, path), Some(kept), "{path} {chosen}");
        }
        choose_value(&mut open, "type.body.size", f64::NAN);
        saved(&mut open);
        assert_eq!(written(&open, "type.body.size"), Some(200.into()));
    });
}

#[test]
fn a_family_that_is_not_installed_says_so_until_another_is_chosen() {
    isolated(|dir| {
        let mut open = mine(dir);
        assert_row(&open, "families.ui", &["Not installed:", "No Such Font"]);
        assert!(!row(&open, "families.mono").contains("Not installed:"));
        assert_eq!(user_theme(&open, "mine"), OWN, "nothing is written unasked");
        choose_value(&mut open, "families.ui", "Fira Sans");
        saved(&mut open);
        assert_row(&open, "families.ui", &["Fira Sans"]);
        assert!(!row(&open, "families.ui").contains("Not installed:"));
        assert_eq!(
            user_theme(&open, "mine"),
            OWN.replace("No Such Font", "Fira Sans")
        );
    });
}

#[test]
fn a_failed_save_shows_at_its_row_and_the_value_goes_back() {
    isolated(|dir| {
        let mut open = mine(dir);
        role(&mut open, TypeRole::Body);
        let file = dir.join("themes/mine.toml");
        fs::set_permissions(&file, Permissions::from_mode(0o400)).unwrap();
        let path = "type.body.size";
        choose_value(&mut open, path, 20);
        saved(&mut open);
        let error = open.page.themes.error().unwrap().to_string();
        assert!(error.starts_with("The change was not saved: "), "{error}");
        assert_row(&open, path, &["13.5 px", &error]);
        assert!(!row(&open, path).contains("20 px"));
        assert!(
            texts(&open, "theme-value-failure")
                .unwrap()
                .contains(&error)
        );
        assert_eq!(user_theme(&open, "mine"), OWN);
        // With the role closed, the top of the page has it.
        role(&mut open, TypeRole::Body);
        assert!(open.shows(&error));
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
        let choice = choose("mine");
        let mut open = at(dir, &[("theme.toml", &choice), ("themes/mine.toml", &text)]);
        role(&mut open, TypeRole::Body);
        for path in ["families.ui", "type.body.size", "type.metrics.line_height"] {
            reset(&mut open, path);
            saved(&mut open);
        }
        assert!(open.page.themes.error().is_none());
        assert_eq!(user_theme(&open, "mine"), text);
    });
}

/// Presses Tab until the focus is in the row of `path`, on its first control.
#[track_caller]
fn tab_to(keys: &mut Keyboard, open: &Open, path: &str) {
    for _ in 0..600 {
        keys.tab(open, 1);
        if keys.in_id(open, &format!("theme-type:{path}")) {
            return;
        }
    }
    panic!("Tab never reaches {path}");
}

#[test]
fn every_kind_of_control_works_from_the_keyboard() {
    isolated(|dir| {
        let mut open = mine(dir);
        role(&mut open, TypeRole::Body);
        let mut keys = Keyboard::sized(TALL);
        // The font picker: open, take the family under the highlight, and keep the focus.
        tab_to(&mut keys, &open, "families.display");
        let picker = keys.stop(&open);
        keys.key(&mut open, Named::Enter);
        keys.key(&mut open, Named::ArrowUp);
        keys.key(&mut open, Named::Enter);
        saved(&mut open);
        assert_eq!(
            written(&open, "families.display"),
            Some("IBM Plex Mono".into())
        );
        assert_eq!(keys.stop(&open), picker);
        // Reset is the next stop.
        keys.tab(&open, 1);
        keys.press(&mut open, Named::Enter);
        saved(&mut open);
        assert_eq!(written(&open, "families.display"), None);

        tab_to(&mut keys, &open, "type.body.family");
        keys.press(&mut open, Named::ArrowRight);
        saved(&mut open);
        assert_eq!(written(&open, "type.body.family"), Some("display".into()));

        tab_to(&mut keys, &open, "type.body.size");
        for (pressed, says) in [
            (Named::ArrowRight, "14 px"),
            (Named::PageUp, "19 px"),
            (Named::ArrowDown, "18.5 px"),
            (Named::End, "200 px"),
            (Named::Home, "1 px"),
        ] {
            keys.press(&mut open, pressed);
            assert_row(&open, "type.body.size", &[says]);
        }
        saved(&mut open);
        assert_eq!(written(&open, "type.body.size"), Some(1.into()));
    });
}

#[test]
fn the_type_rows_fit_the_narrowest_window() {
    isolated(|dir| {
        let mut open = mine(dir);
        role(&mut open, TypeRole::Body);
        let width = SIZES.pane_min_width - SIZES.progress_girth - SIZES.gap_tight;
        let size = Size::new(width, 200_000.0);
        for path in ["families.ui", "type.body.family", "type.body.size"] {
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
fn closing_a_failure_puts_the_focus_on_its_control() {
    isolated(|dir| {
        let mut open = mine(dir);
        role(&mut open, TypeRole::Body);
        let file = dir.join("themes/mine.toml");
        fs::set_permissions(&file, Permissions::from_mode(0o400)).unwrap();
        let mut keys = Keyboard::sized(TALL);
        tab_to(&mut keys, &open, "type.body.size");
        let slider = keys.stop(&open);
        keys.press(&mut open, Named::ArrowRight);
        saved(&mut open);
        assert!(open.page.themes.error().is_some());
        assert_eq!(keys.stop(&open), slider, "the failure moved the focus");
        // Reset, and then the button that closes the message.
        keys.tab(&open, 2);
        keys.press(&mut open, Named::Enter);
        assert!(open.page.themes.error().is_none());
        assert_eq!(keys.stop(&open), slider);
    });
}

#[test]
fn opening_the_page_reads_the_installed_fonts_once() {
    let mut open = Open::new(&[]);
    let first = Page::opened(&mut open.page);
    assert_eq!(first.units(), 1, "nothing reads the fonts");
    let mut actions = task::into_stream(first).expect("a task");
    let read = loop {
        match block_on(actions.next()).expect("the fonts are never given") {
            Action::Output(message) => break message,
            _ => continue,
        }
    };
    assert!(
        matches!(read, Message::Editor(editor::Message::Fonts(_))),
        "{read:?}"
    );
    open.update(read);
    assert_eq!(Page::opened(&mut open.page).units(), 0, "read again");
}

#[test]
fn the_search_finds_the_page_by_the_words_for_type() {
    let open = Open::new(&[]);
    let keywords = Page::keywords(&open.page);
    for word in ["font", "type", "size", "weight"] {
        assert!(keywords.contains(&word), "{word}: {keywords:?}");
    }
}

#[test]
fn closing_a_failure_of_a_row_that_is_not_shown_leaves_the_focus_alone() {
    isolated(|dir| {
        let mut open = mine(dir);
        let file = dir.join("themes/mine.toml");
        fs::set_permissions(&file, Permissions::from_mode(0o400)).unwrap();
        // A type role, and a section of colors, each closed after its save failed.
        let toggles = [
            ("type.body.size", toml::Value::from(20), {
                editor::Message::ToggleRole(TypeRole::Body)
            }),
            ("grounds.light.surface.base", "#abcdef".into(), {
                editor::Message::Toggle(editor::Section::Ground("light".to_owned()))
            }),
        ];
        for (path, value, toggle) in toggles {
            send(&mut open, toggle.clone());
            choose_value(&mut open, path, value);
            saved(&mut open);
            assert!(open.page.themes.error().is_some(), "{path}");
            send(&mut open, toggle);
            let task = open
                .page
                .update(Message::Editor(editor::Message::DismissFailure));
            assert!(open.page.themes.error().is_none(), "{path}");
            // A task that looks for the row would take the focus from every control.
            assert_eq!(task.units(), 0, "{path}");
        }
    });
}
