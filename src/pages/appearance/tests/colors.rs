//! The colors of the theme editor.

use super::editor::{Keyboard, at, choose, isolated, user_theme};
use super::*;
use crate::pages::appearance::editor::{self, Section, values};

/// Room for every row of every section.
pub(super) const TALL: Size = Size::new(800.0, 40_000.0);

/// A theme of the user's own on Index, with a color of its own, a reference to its palette
/// and a comment.
const OWN: &str = "\
# my theme
schema = 2
id = \"mine\"
extends = \"index\"
name = \"My theme\"

[palette]
ember = \"#B5523B\"

[grounds.light.interaction]
active = \"@ember\" # warm
";

fn own(files: &[(&str, &str)], dir: &Path) -> Open {
    let choice = choose("mine");
    let mut all = vec![("theme.toml", choice.as_str())];
    all.extend_from_slice(files);
    at(dir, &all)
}

fn mine(dir: &Path) -> Open {
    own(&[("themes/mine.toml", OWN)], dir)
}

pub(super) fn send(open: &mut Open, message: editor::Message) {
    open.update(Message::Editor(message));
}

fn ground(open: &mut Open, name: &str) {
    send(
        open,
        editor::Message::Toggle(Section::Ground(name.to_owned())),
    );
}

fn terminal(open: &mut Open, name: &str) {
    send(
        open,
        editor::Message::Toggle(Section::Terminal(name.to_owned())),
    );
}

fn key(path: &str) -> ivaldi::store::Key {
    ivaldi::store::Key::new(path.split('.'))
}

/// As the control of the row would.
pub(super) fn choose_value(open: &mut Open, path: &str, value: impl Into<toml::Value>) {
    let message = editor::Message::Set {
        theme: "mine".to_owned(),
        key: key(path),
        value: value.into(),
    };
    send(open, message);
}

pub(super) fn reset(open: &mut Open, path: &str) {
    let message = editor::Message::Reset {
        theme: "mine".to_owned(),
        key: key(path),
    };
    send(open, message);
}

/// Waits until nothing waits to be saved and no save runs.
pub(super) fn saved(open: &mut Open) {
    open.until("the values are saved", |page| !page.editor.busy());
}

/// Every text in the container with the id `target`, one to a line. `None` if the page has
/// no such container.
pub(super) fn texts(open: &Open, target: &str) -> Option<String> {
    struct Read {
        target: Id,
        entering: bool,
        inside: bool,
        found: Option<String>,
    }
    impl Operation for Read {
        fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
            let outer = self.inside;
            self.inside |= std::mem::take(&mut self.entering);
            operate(self);
            self.inside = outer;
        }

        fn container(&mut self, id: Option<&Id>, _bounds: Rectangle) {
            if id == Some(&self.target) {
                self.entering = true;
                self.found.get_or_insert_default();
            }
        }

        fn text(&mut self, _id: Option<&Id>, _bounds: Rectangle, text: &str) {
            if let Some(found) = self.found.as_mut().filter(|_| self.inside) {
                // As a person reads it: a key has places to break that draw nothing.
                found.push_str(&text.replace('\u{200b}', ""));
                found.push('\n');
            }
        }
    }
    let theme = crate::testing::theme();
    let mut renderer = software();
    let view = open.page.view(&theme);
    let mut ui = UserInterface::build(view, TALL, Cache::default(), &mut renderer);
    let mut read = Read {
        target: Id::from(target.to_owned()),
        entering: false,
        inside: false,
        found: None,
    };
    ui.operate(&renderer, &mut read);
    read.found
}

/// The texts of the row of a key.
#[track_caller]
fn row(open: &Open, path: &str) -> String {
    texts(open, &format!("theme-color:{path}")).unwrap_or_else(|| panic!("{path} has no row"))
}

#[track_caller]
fn assert_row(open: &Open, path: &str, has: &[&str]) {
    let row = row(open, path);
    for has in has {
        assert!(row.contains(has), "{path} lacks `{has}`:\n{row}");
    }
}

#[test]
fn each_ground_has_a_section_that_says_who_uses_it() {
    isolated(|dir| {
        let choice = choose("mine");
        let theme = "schema = 2\nid = \"mine\"\nextends = \"classic\"\nname = \"Mine\"\n";
        let mut open = at(dir, &[("themes/mine.toml", theme), ("theme.toml", &choice)]);
        for says in [
            "Colors of the ground ink-shell",
            "Used in light mode for the shell, and in dark mode for the shell. The ground \
             ink-window builds on it.",
            "Colors of the ground ink-window",
            "Used in dark mode for the windows. It builds on the ground ink-shell.",
            "Colors of the ground paper",
            "Used in light mode for the windows.",
            "Terminal colors light",
            "Used in dark mode.",
        ] {
            assert!(open.shows(says), "{says}");
        }
        // Closed until it is asked for.
        assert_eq!(texts(&open, "theme-color:grounds.paper.text.primary"), None);
        ground(&mut open, "paper");
        assert_row(
            &open,
            "grounds.paper.text.primary",
            &["Text", "text.primary"],
        );
        assert_eq!(
            texts(&open, "theme-color:grounds.ink-shell.text.primary"),
            None
        );
        ground(&mut open, "paper");
        assert_eq!(texts(&open, "theme-color:grounds.paper.text.primary"), None);
    });
}

#[test]
fn a_built_in_theme_has_no_colors_to_edit() {
    let open = Open::new(&[]);
    assert!(!open.shows("Show colors"));
}

#[test]
fn every_color_role_has_a_row_with_the_color_in_force() {
    const ROLES: &[(&str, &str)] = &[
        ("surface", "base raised sunken"),
        ("text", "primary secondary tertiary placeholder disabled"),
        ("rule", "hairline strong"),
        ("fill", "subtle default strong track"),
        ("control", "rest rest_text rest_hover rest_pressed border"),
        (
            "interaction",
            "focus active on_active active_hover active_pressed selection on_selection \
             text_highlight on_text_highlight accent_text",
        ),
        (
            "status",
            "info success warning danger on_info on_success on_warning on_danger",
        ),
        ("category", "c1 c2 c3"),
        (
            "scrim",
            "tint boot shutdown lock_awake launcher overview capture modal canvas \
             translucent_panel",
        ),
    ];
    const ANSI: &str = "black red green yellow blue magenta cyan white";
    isolated(|dir| {
        let mut open = mine(dir);
        for name in ["light", "dark"] {
            ground(&mut open, name);
            terminal(&mut open, name);
        }
        for name in ["light", "dark"] {
            for (group, roles) in ROLES {
                for role in roles.split_whitespace() {
                    assert_row(&open, &format!("grounds.{name}.{group}.{role}"), &[role]);
                }
            }
            for stop in 0..3 {
                let path = format!("grounds.{name}.scrim.lock_rest[{stop}]");
                assert_row(
                    &open,
                    &path,
                    &["Lock screen at rest", "40 %"].map(|s| {
                        if name == "light" || s != "40 %" {
                            s
                        } else {
                            "%"
                        }
                    }),
                );
            }
            let screen = "background foreground cursor cursor_text selection".to_owned();
            let sets =
                ["normal", "bright"].map(|set| ANSI.split(' ').map(move |c| format!("{set}.{c}")));
            let all = screen.split(' ').map(str::to_owned);
            for role in all.chain(sets.into_iter().flatten()) {
                assert_row(&open, &format!("terminals.{name}.{role}"), &[&role, "#"]);
            }
        }
        // Nothing about what a role means, or about whether focus is shown.
        assert!(!open.shows("Elevation"));
        assert_row(
            &open,
            "grounds.light.text.primary",
            &["#000000", "From Index, the palette color @black"],
        );
        assert_row(
            &open,
            "grounds.light.scrim.boot",
            &["78 %", "Midgard's own value"],
        );
        assert_row(
            &open,
            "grounds.light.status.on_info",
            &["#FFFFFF", "Worked out from other colors"],
        );
        assert_row(
            &open,
            "grounds.light.interaction.active",
            &["#B5523B", "Set in your theme, the palette color @ember"],
        );
    });
}

#[test]
fn a_ground_that_builds_on_another_says_so_and_only_its_own_role_is_written() {
    isolated(|dir| {
        let choice = choose("mine");
        let theme = "schema = 2\nid = \"mine\"\nextends = \"classic\"\nname = \"Mine\"\n\
                     [grounds.ink-shell.text]\ndisabled = \"#123456\"\n";
        let mut open = at(dir, &[("themes/mine.toml", theme), ("theme.toml", &choice)]);
        ground(&mut open, "ink-window");
        assert_row(
            &open,
            "grounds.ink-window.text.primary",
            &["From the ground ink-shell of Classic"],
        );
        assert_row(
            &open,
            "grounds.ink-window.text.disabled",
            &["#123456", "From the ground ink-shell in your theme"],
        );
        choose_value(&mut open, "grounds.ink-window.text.primary", "#010203");
        saved(&mut open);
        let file = user_theme(&open, "mine");
        assert_eq!(
            file.replace(theme, "").trim(),
            "[grounds.ink-window.text]\nprimary = \"#010203\""
        );
        assert_row(
            &open,
            "grounds.ink-window.text.primary",
            &["#010203", "Set in your theme"],
        );
    });
}

#[test]
fn a_chosen_color_is_saved_with_all_else_as_it_was() {
    isolated(|dir| {
        let mut open = mine(dir);
        ground(&mut open, "light");
        choose_value(&mut open, "grounds.light.interaction.active", "#10203080");
        // Shown at once, and saved when no other change follows.
        assert_row(&open, "grounds.light.interaction.active", &["#10203080"]);
        assert_eq!(user_theme(&open, "mine"), OWN);
        saved(&mut open);
        assert_eq!(
            user_theme(&open, "mine"),
            OWN.replace("\"@ember\"", "\"#10203080\""),
            "the palette and the comment stay"
        );
        assert_row(
            &open,
            "grounds.light.interaction.active",
            &["#10203080", "Set in your theme"],
        );
        // What every app reads.
        let themes = open.page.themes.value().unwrap();
        let theme = themes.iter().find(|theme| theme.id == "mine").unwrap();
        let drawn = theme.looks.as_ref().unwrap().in_mode(Mode::Light);
        let active = drawn.window.interaction.active;
        assert_eq!(active.to_string(), "#10203080");
        assert_eq!(open.file(), choose("mine"));
    });
}

#[test]
fn a_drag_is_saved_once_it_rests_and_its_last_value_wins() {
    isolated(|dir| {
        let mut open = mine(dir);
        ground(&mut open, "light");
        let path = "grounds.light.surface.base";
        let start = Instant::now();
        for step in 0..40 {
            choose_value(&mut open, path, format!("#0000{step:02X}"));
            assert_eq!(user_theme(&open, "mine"), OWN, "saved at step {step}");
        }
        assert!(start.elapsed() < LIMIT);
        choose_value(&mut open, path, "#ABCDEF");
        saved(&mut open);
        assert!(user_theme(&open, "mine").contains("base = \"#ABCDEF\""));
    });
}

#[test]
fn leaving_the_page_saves_what_waits() {
    isolated(|dir| {
        let mut open = mine(dir);
        choose_value(&mut open, "grounds.light.surface.base", "#ABCDEF");
        let _left = open.page.left();
        assert!(open.store.finish(LIMIT));
        assert!(user_theme(&open, "mine").contains("base = \"#ABCDEF\""));
    });
}

#[test]
fn a_change_of_another_theme_saves_the_one_that_waits() {
    isolated(|dir| {
        let other = OWN.replace("mine", "other");
        let files = [
            ("themes/mine.toml", OWN),
            ("themes/other.toml", other.as_str()),
        ];
        let mut open = own(&files, dir);
        choose_value(&mut open, "grounds.light.surface.base", "#111111");
        let message = editor::Message::Set {
            theme: "other".to_owned(),
            key: key("grounds.light.surface.base"),
            value: "#222222".into(),
        };
        send(&mut open, message);
        saved(&mut open);
        assert!(open.store.finish(LIMIT));
        assert!(user_theme(&open, "mine").contains("base = \"#111111\""));
        assert!(user_theme(&open, "other").contains("base = \"#222222\""));
    });
}

#[test]
fn reset_takes_out_only_what_the_users_file_writes() {
    isolated(|dir| {
        let mut open = mine(dir);
        ground(&mut open, "light");
        let path = "grounds.light.interaction.active";
        reset(&mut open, path);
        saved(&mut open);
        let file = user_theme(&open, "mine");
        assert!(!file.contains("active"), "{file}");
        assert!(file.contains("# my theme") && file.contains("ember = \"#B5523B\""));
        assert_row(
            &open,
            path,
            &["#000000", "From Index, the palette color @black"],
        );
        // Nothing of the user's is left to take out.
        reset(&mut open, path);
        reset(&mut open, "grounds.light.text.primary");
        assert!(!open.page.editor.busy());
    });
}

#[test]
fn a_reset_drops_the_change_that_waited() {
    isolated(|dir| {
        let mut open = mine(dir);
        let path = "grounds.light.surface.base";
        choose_value(&mut open, path, "#ABCDEF");
        reset(&mut open, path);
        saved(&mut open);
        assert_eq!(user_theme(&open, "mine"), OWN);
    });
}

#[test]
fn a_color_that_goes_back_before_it_is_saved_leaves_the_file_as_it_was() {
    isolated(|dir| {
        let mut open = mine(dir);
        ground(&mut open, "light");
        // As Escape in a color picker does before the change has rested.
        for (path, was) in [
            ("grounds.light.interaction.active", "#b5523b"),
            ("grounds.light.surface.base", "#ffffff"),
        ] {
            choose_value(&mut open, path, "#abcdef");
            choose_value(&mut open, path, was);
            saved(&mut open);
            assert_eq!(user_theme(&open, "mine"), OWN);
        }
    });
}

/// Waits until the theme that apps read draws `color` for a role of the light ground.
fn drawn_base(open: &mut Open, color: &str) {
    open.until("the outside change", |page| {
        let themes = page.themes.value().unwrap();
        themes.iter().any(|theme| {
            let looks = theme.looks.as_ref().ok();
            let drawn = looks.map(|l| l.in_mode(Mode::Light).window.surface.base);
            drawn.is_some_and(|c| c.to_string() == color)
        })
    });
}

#[test]
fn the_color_in_force_is_the_one_chosen_whatever_changed_in_between() {
    // With each change saved before the next one, and with all of them waiting at once.
    for wait in [true, false] {
        isolated(|dir| {
            let mut open = mine(dir);
            ground(&mut open, "light");
            let path = "grounds.light.status.on_info";
            for (path, color) in [
                (path, "#123456"),
                ("grounds.light.surface.base", "#00ff00"),
                // The color that it first had, which was worked out from the background.
                (path, "#ffffff"),
            ] {
                choose_value(&mut open, path, color);
                if wait {
                    saved(&mut open);
                }
            }
            saved(&mut open);
            assert_row(&open, path, &["#FFFFFF", "Set in your theme"]);
            assert!(user_theme(&open, "mine").contains("on_info = \"#ffffff\""));
        });
    }
}

#[test]
fn a_color_of_a_ground_that_builds_on_another_is_the_one_chosen() {
    // Classic, because only it has a ground that builds on another.
    isolated(|dir| {
        let choice = choose("mine");
        let theme = "schema = 2\nid = \"mine\"\nextends = \"classic\"\nname = \"Mine\"\n";
        let mut open = at(dir, &[("themes/mine.toml", theme), ("theme.toml", &choice)]);
        let classic = midgard::theme::Catalog::builtin().load("classic").unwrap();
        let options = midgard::theme::ResolveOptions {
            mode: Mode::Dark,
            reduce_motion: false,
        };
        let resolved = midgard::theme::Theme::resolve(&classic, options).unwrap();
        let was = resolved.window.text.primary.to_string();
        let path = "grounds.ink-window.text.primary";
        for (path, color) in [
            (path, "#123456"),
            ("grounds.ink-shell.text.primary", "#00ff00"),
            (path, was.as_str()),
        ] {
            choose_value(&mut open, path, color);
            saved(&mut open);
        }
        ground(&mut open, "ink-window");
        let shown = was.to_uppercase();
        assert_row(&open, path, &[&shown, "Set in your theme"]);
    });
}

#[test]
fn a_color_chosen_after_an_outside_change_is_the_one_in_force() {
    isolated(|dir| {
        let mut open = mine(dir);
        ground(&mut open, "light");
        let path = "grounds.light.status.on_info";
        choose_value(&mut open, path, "#123456");
        saved(&mut open);
        let file = dir.join("themes/mine.toml");
        let text = user_theme(&open, "mine");
        let text = format!("{text}\n[grounds.light.surface]\nbase = \"#00ff00\"\n");
        fs::write(&file, text).unwrap();
        drawn_base(&mut open, "#00ff00");
        choose_value(&mut open, path, "#ffffff");
        saved(&mut open);
        assert_row(&open, path, &["#FFFFFF", "Set in your theme"]);
    });
}

#[test]
fn an_alpha_of_a_scrim_is_written_as_a_number() {
    isolated(|dir| {
        let mut open = mine(dir);
        ground(&mut open, "light");
        choose_value(&mut open, "grounds.light.scrim.boot", 0.0);
        let stops = vec![0.4.into(), 0.5.into(), 0.4.into()];
        choose_value(
            &mut open,
            "grounds.light.scrim.lock_rest",
            toml::Value::Array(stops),
        );
        assert_row(
            &open,
            "grounds.light.scrim.lock_rest[1]",
            &["50 %", "Set in your theme"],
        );
        saved(&mut open);
        let file = user_theme(&open, "mine");
        assert!(file.contains("boot = 0.0"), "{file}");
        assert!(file.contains("lock_rest = [0.4, 0.5, 0.4]"), "{file}");
        assert_row(
            &open,
            "grounds.light.scrim.boot",
            &["0 %", "Set in your theme"],
        );
        reset(&mut open, "grounds.light.scrim.lock_rest");
        saved(&mut open);
        assert_row(
            &open,
            "grounds.light.scrim.lock_rest[1]",
            &["40 %", "From Index"],
        );
    });
}

#[test]
fn contrast_warnings_are_at_their_colors_and_do_not_stop_a_save() {
    isolated(|dir| {
        let mut open = mine(dir);
        ground(&mut open, "light");
        terminal(&mut open, "light");
        // Text in the color of its background.
        choose_value(&mut open, "grounds.light.text.primary", "#FFFFFF");
        choose_value(&mut open, "terminals.light.foreground", "#FFFFFF");
        choose_value(&mut open, "grounds.light.status.success", "#3D6A8F");
        saved(&mut open);
        assert!(user_theme(&open, "mine").contains("primary = \"#FFFFFF\""));
        assert_row(
            &open,
            "grounds.light.text.primary",
            &[
                "Light mode: Hard to tell from Background (surface.base): contrast 1.00:1, \
                 at least 4.5:1 is advised.",
            ],
        );
        assert_row(
            &open,
            "terminals.light.foreground",
            &["Light mode: Hard to tell from Background (background):"],
        );
        assert_row(
            &open,
            "grounds.light.status.info",
            &["Looks too much like Success (status.success): color difference 0"],
        );
        assert!(open.shows("Used in light mode for the shell and the windows."));
        let says = row(&open, "grounds.light.text.primary");
        assert!(!says.contains("A1"), "{says}");
        // Also while the section is closed.
        ground(&mut open, "light");
        let count = |n: usize| format!("{n} contrast warnings.");
        assert!((2..60).any(|n| open.shows(&count(n))));
    });
}

#[test]
fn a_failed_save_shows_at_its_row_and_the_color_goes_back() {
    isolated(|dir| {
        let mut open = mine(dir);
        ground(&mut open, "light");
        let file = dir.join("themes/mine.toml");
        fs::set_permissions(&file, Permissions::from_mode(0o400)).unwrap();
        let path = "grounds.light.surface.base";
        choose_value(&mut open, path, "#ABCDEF");
        saved(&mut open);
        let error = open.page.themes.error().unwrap().to_string();
        assert!(error.starts_with("The change was not saved: "), "{error}");
        assert_row(&open, path, &["#FFFFFF", &error]);
        assert!(!row(&open, path).contains("#ABCDEF"));
        // Once, not also at the top of the page.
        let all = texts(&open, "theme-value-failure").unwrap();
        assert!(all.contains(&error), "{all}");
        let theme = crate::testing::theme();
        let mut ui = simulator::Simulator::with_size(
            iced::Settings::default(),
            TALL,
            open.page.view(&theme),
        );
        let at_row = ui.find(Id::new("theme-value-failure")).unwrap().bounds();
        let first = ui.find(error.as_str()).unwrap().bounds();
        assert!(
            at_row.contains(first.center()),
            "{first:?} not in {at_row:?}"
        );
        drop(ui);
        // With the section closed, the top of the page has it.
        ground(&mut open, "light");
        assert!(open.shows(&error));
    });
}

/// Keys pressed on the page, with the whole of it in view.
fn keyboard() -> Keyboard {
    Keyboard::sized(TALL)
}

/// Presses Tab until the focus is in the row of `path`, on its first control.
#[track_caller]
fn tab_to(keys: &mut Keyboard, open: &Open, path: &str) {
    for _ in 0..600 {
        keys.tab(open, 1);
        if keys.in_row(open, path) {
            return;
        }
    }
    panic!("Tab never reaches {path}");
}

#[test]
fn a_picker_and_a_reset_work_from_the_keyboard_and_keep_the_focus() {
    isolated(|dir| {
        let mut open = mine(dir);
        ground(&mut open, "light");
        let path = "grounds.light.surface.base";
        let mut keys = keyboard();
        tab_to(&mut keys, &open, path);
        let picker = keys.stop(&open);
        // Open it, take some of the value away, and go back with Escape.
        keys.key(&mut open, Named::Enter);
        keys.key(&mut open, Named::ArrowDown);
        assert_row(&open, path, &["#FCFCFC"]);
        keys.key(&mut open, Named::Escape);
        saved(&mut open);
        assert_row(&open, path, &["#FFFFFF"]);
        assert_eq!(user_theme(&open, "mine"), OWN);
        assert_eq!(keys.stop(&open), picker);
        // And again, to keep it.
        keys.key(&mut open, Named::Enter);
        keys.key(&mut open, Named::ArrowDown);
        keys.key(&mut open, Named::Enter);
        assert_eq!(keys.stop(&open), picker);
        saved(&mut open);
        let file = user_theme(&open, "mine");
        assert!(file.contains("base = \"#fcfcfc\""), "{file}");
        // Reset is the next stop, and stays one when it has nothing left to do.
        keys.tab(&open, 1);
        let reset = keys.stop(&open);
        assert!(keys.in_row(&open, path));
        assert_eq!(reset, picker + 1);
        keys.press(&mut open, Named::Enter);
        saved(&mut open);
        assert!(!user_theme(&open, "mine").contains("base"));
        assert_row(&open, path, &["#FFFFFF", "From Index"]);
        assert_eq!(keys.stop(&open), reset);
        keys.shift_tab(&open);
        assert!(keys.in_row(&open, path));
        keys.tab(&open, 1);
        assert!(keys.in_row(&open, path));
        keys.tab(&open, 1);
        assert!(keys.in_row(&open, "grounds.light.surface.raised"));
    });
}

#[test]
fn a_slider_of_an_alpha_works_from_the_keyboard() {
    isolated(|dir| {
        let mut open = mine(dir);
        ground(&mut open, "light");
        let path = "grounds.light.scrim.modal";
        let mut keys = keyboard();
        tab_to(&mut keys, &open, path);
        for (pressed, says) in [
            (Named::End, "100 %"),
            (Named::ArrowLeft, "99 %"),
            (Named::PageDown, "89 %"),
            (Named::Home, "0 %"),
            (Named::ArrowRight, "1 %"),
        ] {
            keys.press(&mut open, pressed);
            assert_row(&open, path, &[says]);
        }
        saved(&mut open);
        assert!(user_theme(&open, "mine").contains("modal = 0.01"));
    });
}

#[test]
fn closing_a_failure_puts_the_focus_on_its_color() {
    isolated(|dir| {
        let mut open = mine(dir);
        ground(&mut open, "light");
        let file = dir.join("themes/mine.toml");
        fs::set_permissions(&file, Permissions::from_mode(0o400)).unwrap();
        let path = "grounds.light.surface.base";
        let mut keys = keyboard();
        tab_to(&mut keys, &open, path);
        let picker = keys.stop(&open);
        keys.key(&mut open, Named::Enter);
        keys.key(&mut open, Named::ArrowDown);
        keys.key(&mut open, Named::Enter);
        saved(&mut open);
        assert!(open.page.themes.error().is_some());
        assert_eq!(keys.stop(&open), picker, "the failure moved the focus");
        // Reset, and then the button that closes the message.
        keys.tab(&open, 2);
        keys.press(&mut open, Named::Enter);
        assert!(open.page.themes.error().is_none());
        assert_eq!(keys.stop(&open), picker);
        keys.tab(&open, 1);
        assert!(keys.in_row(&open, path));
    });
}

#[test]
fn a_section_is_opened_and_closed_from_the_keyboard() {
    isolated(|dir| {
        let mut open = mine(dir);
        let mut keys = keyboard();
        // The mode, the motion, three themes, the name and its button come before.
        keys.tab(&open, 8);
        let button = keys.stop(&open);
        keys.press(&mut open, Named::Enter);
        assert_row(&open, "grounds.light.surface.base", &["Background"]);
        // Still on it, though its label and so its width have changed.
        assert_eq!(keys.stop(&open), button);
        keys.tab(&open, 1);
        assert!(keys.in_row(&open, "grounds.light.surface.base"));
        keys.shift_tab(&open);
        keys.press(&mut open, Named::Space);
        assert_eq!(texts(&open, "theme-color:grounds.light.surface.base"), None);
        assert_eq!(keys.stop(&open), button);
    });
}

#[test]
fn a_theme_that_breaks_from_outside_leaves_the_focus_on_the_name() {
    isolated(|dir| {
        let mut open = mine(dir);
        ground(&mut open, "light");
        let mut keys = keyboard();
        tab_to(&mut keys, &open, "grounds.light.text.primary");
        keys.look(&mut open);
        fs::write(dir.join("themes/mine.toml"), "schema = [\n").unwrap();
        open.until("broken", |page| {
            let themes = page.themes.value().unwrap();
            themes.iter().any(|theme| theme.looks.is_err())
        });
        keys.look(&mut open);
        let field = {
            let theme = crate::testing::theme();
            let view = open.page.view(&theme);
            let mut ui = simulator::Simulator::with_size(iced::Settings::default(), TALL, view);
            ui.find(Id::new("theme-name")).unwrap().bounds()
        };
        assert_eq!(keys.focused(&open), field);
    });
}

#[test]
fn a_color_changed_from_outside_shows_and_the_focus_stays() {
    isolated(|dir| {
        let mut open = mine(dir);
        ground(&mut open, "light");
        let path = "grounds.light.surface.raised";
        let mut keys = keyboard();
        tab_to(&mut keys, &open, path);
        let text = OWN.replace(
            "[palette]",
            "[grounds.light.surface]\nraised = \"#0A0B0C\"\n\n[palette]",
        );
        fs::write(dir.join("themes/mine.toml"), text).unwrap();
        open.until("the outside change", |page| {
            let themes = page.themes.value().unwrap();
            themes.iter().any(|theme| {
                let written = theme.written.as_ref();
                written.is_some_and(|w| w.own(&key(path)).is_some())
            })
        });
        keys.look(&mut open);
        assert_row(&open, path, &["#0A0B0C", "Set in your theme"]);
        assert!(keys.in_row(&open, path));
    });
}

#[test]
fn a_theme_on_no_other_cannot_lose_what_it_needs() {
    isolated(|dir| {
        let index = midgard::theme::Catalog::builtin().load("index").unwrap();
        let text = index.to_toml_string().unwrap();
        let text = text.replace("id = \"index\"", "id = \"mine\"");
        let mut open = own(&[("themes/mine.toml", &text)], dir);
        ground(&mut open, "light");
        reset(&mut open, "grounds.light.surface.base");
        assert!(!open.page.editor.busy(), "a needed color is not taken out");
        // One that the library can work out.
        reset(&mut open, "grounds.light.surface.raised");
        saved(&mut open);
        assert!(open.page.themes.error().is_none());
        assert_row(
            &open,
            "grounds.light.surface.raised",
            &["Worked out from other colors"],
        );
    });
}

#[test]
fn a_row_fits_the_narrowest_window() {
    isolated(|dir| {
        let mut open = mine(dir);
        ground(&mut open, "light");
        let theme = crate::testing::theme();
        let width = SIZES.pane_min_width - SIZES.progress_girth - SIZES.gap_tight;
        // Far taller than the page, however much the fonts of the machine make it wrap.
        let size = Size::new(width, 200_000.0);
        for path in [
            "grounds.light.interaction.on_text_highlight",
            "grounds.light.scrim.lock_rest[1]",
        ] {
            let view = open.page.view(&theme);
            let mut ui = simulator::Simulator::with_size(iced::Settings::default(), size, view);
            let id = format!("theme-color:{path}");
            let row = ui.find(Id::from(id)).unwrap().bounds();
            drop(ui);
            assert!(row.width <= width, "{row:?}");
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
fn a_change_that_has_not_rested_is_not_saved_yet() {
    isolated(|dir| {
        let mut open = mine(dir);
        choose_value(&mut open, "grounds.light.surface.base", "#abcdef");
        // As the time of an earlier change that is up.
        send(&mut open, editor::Message::Values(values::Message::Settle));
        assert!(!open.page.themes.is_saving(), "saved before it rested");
        saved(&mut open);
        assert!(user_theme(&open, "mine").contains("#abcdef"));
    });
}

#[test]
fn a_color_can_be_chosen_while_its_reset_runs() {
    isolated(|dir| {
        let mut open = mine(dir);
        let path = "grounds.light.interaction.active";
        reset(&mut open, path);
        // What the file still says, and is about to lose.
        choose_value(&mut open, path, "#b5523b");
        saved(&mut open);
        // The reset does not win over the later choice.
        assert!(user_theme(&open, "mine").contains("active = \"#b5523b\""));
    });
}

#[test]
fn a_section_that_comes_from_outside_does_not_move_the_focus() {
    // A new section before all others, and one between two that are there.
    for (mode, focused) in [("light", "dark"), ("dark", "light")] {
        isolated(|dir| {
            let mut open = mine(dir);
            ground(&mut open, focused);
            let path = format!("grounds.{focused}.surface.base");
            let mut keys = keyboard();
            tab_to(&mut keys, &open, &path);
            keys.look(&mut open);
            let text = format!(
                "{OWN}\n[grounds.dusk]\nextends = \"light\"\n\n[modes.{mode}]\nshell = \"dusk\"\n"
            );
            fs::write(dir.join("themes/mine.toml"), text).unwrap();
            open.until("the new ground", |page| {
                let themes = page.themes.value().unwrap();
                themes.iter().any(|theme| {
                    let written = theme.written.as_ref();
                    written.is_some_and(|w| w.file().grounds.contains_key("dusk"))
                })
            });
            keys.look(&mut open);
            assert!(open.shows("Colors of the ground dusk"));
            assert!(keys.in_row(&open, &path), "{:?}", keys.focused(&open));
        });
    }
}

#[test]
fn a_warning_of_both_modes_is_said_once_and_one_of_a_scrim_is_at_its_alpha() {
    isolated(|dir| {
        let choice = choose("mine");
        let theme = "schema = 2\nid = \"mine\"\nextends = \"classic\"\nname = \"Mine\"\n\
                     [grounds.ink-shell.text]\nprimary = \"#000000\"\n\
                     [grounds.ink-shell.surface]\nbase = \"#000000\"\n\
                     [grounds.ink-shell.scrim]\ntint = \"#000000\"\n";
        let mut open = at(dir, &[("themes/mine.toml", theme), ("theme.toml", &choice)]);
        ground(&mut open, "ink-shell");
        let says = row(&open, "grounds.ink-shell.text.primary");
        let same = "Hard to tell from Background (surface.base)";
        assert_eq!(says.matches(same).count(), 1, "{says}");
        assert!(
            says.contains(&format!("Light and dark mode: {same}")),
            "{says}"
        );
        assert_row(
            &open,
            "grounds.ink-shell.scrim.boot",
            &["The text is hard to read over this scrim"],
        );
    });
}

#[test]
fn a_failed_save_of_a_stop_is_at_the_first_of_the_three() {
    isolated(|dir| {
        let mut open = mine(dir);
        ground(&mut open, "light");
        let file = dir.join("themes/mine.toml");
        fs::set_permissions(&file, Permissions::from_mode(0o400)).unwrap();
        let stops = vec![0.1.into(), 0.2.into(), 0.3.into()];
        let path = "grounds.light.scrim.lock_rest";
        choose_value(&mut open, path, toml::Value::Array(stops));
        saved(&mut open);
        let error = open.page.themes.error().unwrap().to_string();
        assert_row(&open, &format!("{path}[0]"), &["40 %", &error]);
        assert!(!row(&open, &format!("{path}[2]")).contains(&error));
        // A failed save of the name is not one of this color.
        super::editor::retype(&mut open, "Evening");
        assert_eq!(open.click("Save name"), 1);
        assert!(open.store.finish(LIMIT));
        open.until("the name", |page| !page.editor.saving());
        assert!(open.page.themes.error().is_some());
        assert_eq!(texts(&open, "theme-value-failure"), None);
    });
}

#[test]
fn a_failed_save_is_scrolled_into_view() {
    /// Where the message is, and the part of the page that is seen.
    #[derive(Default)]
    struct Place {
        view: Option<(Rectangle, iced::Vector)>,
        note: Option<Rectangle>,
    }
    impl Operation for Place {
        fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
            operate(self);
        }

        fn scrollable(
            &mut self,
            id: Option<&Id>,
            bounds: Rectangle,
            _content: Rectangle,
            translation: iced::Vector,
            _state: &mut dyn iced::advanced::widget::operation::Scrollable,
        ) {
            if id == Some(&Id::new(crate::focus::PAGE)) {
                self.view = Some((bounds, translation));
            }
        }

        fn container(&mut self, id: Option<&Id>, bounds: Rectangle) {
            if id == Some(&Id::new("theme-value-failure")) {
                self.note = Some(bounds);
            }
        }
    }
    isolated(|dir| {
        let mut open = mine(dir);
        ground(&mut open, "dark");
        let file = dir.join("themes/mine.toml");
        fs::set_permissions(&file, Permissions::from_mode(0o400)).unwrap();
        choose_value(&mut open, "grounds.dark.category.c3", "#abcdef");
        let task = loop {
            let message = open.messages.recv_timeout(LIMIT).unwrap();
            let answer = matches!(
                message,
                Message::Editor(editor::Message::Values(values::Message::Saved(..)))
            );
            if answer {
                break open.page.update(message);
            }
            open.update(message);
        };
        let theme = crate::testing::theme();
        let mut renderer = software();
        let page = iced::widget::scrollable(open.page.view(&theme)).id(crate::focus::PAGE);
        let size = Size::new(800.0, 300.0);
        let mut ui = UserInterface::build(page, size, Cache::default(), &mut renderer);
        let mut actions = task::into_stream(task).expect("a task that scrolls");
        while let Some(action) = block_on(actions.next()) {
            let Action::Widget(mut operation) = action else {
                continue;
            };
            loop {
                ui.operate(&renderer, operation.as_mut());
                match operation.finish() {
                    Outcome::Chain(next) => operation = next,
                    _ => break,
                }
            }
        }
        let mut place = Place::default();
        ui.operate(&renderer, &mut place);
        let (view, scrolled) = place.view.expect("the page");
        let note = place.note.expect("the message");
        let top = note.y - scrolled.y;
        assert!(
            top >= view.y && top + note.height <= view.y + view.height + 1.0,
            "{note:?} scrolled by {scrolled:?} in {view:?}"
        );
    });
}

#[test]
fn a_color_keeps_its_value_while_it_is_saved() {
    isolated(|dir| {
        let mut open = mine(dir);
        ground(&mut open, "light");
        let path = "grounds.light.surface.base";
        choose_value(&mut open, path, "#abcdef");
        // A reset of another color saves all that waits, and no answer is taken in yet.
        reset(&mut open, "grounds.light.interaction.active");
        assert!(open.page.themes.is_saving());
        assert_row(&open, path, &["#ABCDEF", "Set in your theme"]);
        saved(&mut open);
    });
}

#[test]
fn a_reset_with_nothing_to_take_out_does_not_answer_a_click() {
    isolated(|dir| {
        let mut open = mine(dir);
        ground(&mut open, "light");
        for (path, clicks) in [
            ("grounds.light.surface.base", 0),
            ("grounds.light.interaction.active", 1),
        ] {
            let theme = crate::testing::theme();
            let mut keys = keyboard();
            tab_to(&mut keys, &open, path);
            keys.tab(&open, 1);
            let button = keys.focused(&open);
            let mut ui = simulator::Simulator::with_size(
                iced::Settings::default(),
                TALL,
                open.page.view(&theme),
            );
            ui.point_at(button.center());
            let _ = ui.simulate(simulator::click());
            assert_eq!(ui.into_messages().count(), clicks, "{path}");
        }
    });
}

/// `mine` and a second theme of the user's own, with `mine` read-only and `other` chosen.
fn two(dir: &Path) -> Open {
    let other = OWN.replace("mine", "other");
    let choice = choose("other");
    let files = [
        ("themes/mine.toml", OWN),
        ("themes/other.toml", other.as_str()),
        ("theme.toml", choice.as_str()),
    ];
    let open = at(dir, &files);
    let file = dir.join("themes/mine.toml");
    fs::set_permissions(&file, Permissions::from_mode(0o400)).unwrap();
    open
}

fn choose_in_other(open: &mut Open, path: &str, value: &str) {
    let message = editor::Message::Set {
        theme: "other".to_owned(),
        key: key(path),
        value: value.into(),
    };
    send(open, message);
}

#[test]
fn a_failed_save_is_not_shown_at_the_rows_of_another_theme() {
    isolated(|dir| {
        let mut open = two(dir);
        ground(&mut open, "light");
        choose_value(&mut open, "grounds.light.surface.base", "#abcdef");
        saved(&mut open);
        let error = open.page.themes.error().unwrap().to_string();
        assert!(!row(&open, "grounds.light.surface.base").contains(&error));
        assert_eq!(texts(&open, "theme-value-failure"), None);
        // Still said, at the top of the page.
        assert!(open.shows(&error));
    });
}

#[test]
fn a_failed_save_of_one_theme_does_not_undo_what_another_one_shows() {
    isolated(|dir| {
        let mut open = two(dir);
        ground(&mut open, "light");
        let path = "grounds.light.surface.base";
        choose_value(&mut open, path, "#abcdef");
        // A change of another theme saves what waits of `mine`, and a reset saves this one.
        choose_in_other(&mut open, path, "#123456");
        let message = editor::Message::Reset {
            theme: "other".to_owned(),
            key: key("grounds.light.interaction.active"),
        };
        send(&mut open, message);
        // The answer of the first save, which is that of `mine`, and no other.
        loop {
            let message = open.messages.recv_timeout(LIMIT).unwrap();
            let answer = matches!(
                message,
                Message::Editor(editor::Message::Values(values::Message::Saved(..)))
            );
            open.update(message);
            if answer {
                break;
            }
        }
        assert_row(&open, path, &["#123456"]);
        saved(&mut open);
    });
}

/// The terminal colors of a theme file under `name`.
fn palette(name: &str) -> String {
    let set = |colors: &str| {
        let line = |color: &str| format!("{color} = \"#202020\"\n");
        colors.split(' ').map(line).collect::<String>()
    };
    let ansi = "black red green yellow blue magenta cyan white";
    format!(
        "\n[terminals.{name}]\n{}[terminals.{name}.normal]\n{}[terminals.{name}.bright]\n{}",
        set("background foreground cursor cursor_text selection"),
        set(ansi),
        set(ansi),
    )
}

#[test]
fn a_palette_that_the_base_lacks_offers_no_reset() {
    isolated(|dir| {
        let text = format!("{OWN}{}\n[modes.light]\nterminal = \"t2\"\n", palette("t2"));
        let mut open = own(&[("themes/mine.toml", &text)], dir);
        terminal(&mut open, "t2");
        reset(&mut open, "terminals.t2.foreground");
        assert!(!open.page.editor.busy());
        assert!(open.page.themes.error().is_none());
    });
}

#[test]
fn a_reset_that_is_refused_does_not_take_the_waiting_changes_with_it() {
    isolated(|dir| {
        let index = midgard::theme::INDEX_TOML.replace("id = \"index\"", "id = \"parent\"");
        let parent = format!("{index}{}", palette("t2"));
        let text = OWN.replace("extends = \"index\"", "extends = \"parent\"");
        let text = format!(
            "{text}{}\n[modes.light]\nterminal = \"t2\"\n",
            palette("t2")
        );
        let files = [
            ("themes/parent.toml", parent.as_str()),
            ("themes/mine.toml", text.as_str()),
        ];
        let mut open = own(&files, dir);
        // The base loses the palette, and the page has not heard of it yet.
        fs::write(dir.join("themes/parent.toml"), &index).unwrap();
        choose_value(&mut open, "grounds.light.surface.base", "#abcdef");
        reset(&mut open, "terminals.t2.foreground");
        saved(&mut open);
        assert!(open.page.themes.error().is_some(), "the reset was refused");
        let file = user_theme(&open, "mine");
        assert!(file.contains("base = \"#abcdef\""), "{file}");
        assert!(file.contains("foreground"), "{file}");
    });
}

#[test]
fn a_color_follows_the_file_after_a_save_that_another_one_overtook() {
    isolated(|dir| {
        let mut open = mine(dir);
        ground(&mut open, "light");
        let path = "grounds.light.surface.base";
        choose_value(&mut open, path, "#abcdef");
        // Saves it now, and the name is saved behind it before any answer is taken in.
        reset(&mut open, "grounds.light.interaction.active");
        super::editor::retype(&mut open, "Evening");
        assert_eq!(open.click("Save name"), 1);
        saved(&mut open);
        open.until("the name", |page| !page.editor.saving());
        let file = user_theme(&open, "mine");
        fs::write(
            dir.join("themes/mine.toml"),
            file.replace("#abcdef", "#00ff00"),
        )
        .unwrap();
        drawn_base(&mut open, "#00ff00");
        assert_row(&open, path, &["#00FF00"]);
    });
}
