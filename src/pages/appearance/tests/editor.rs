//! The theme editor section.

use std::os::unix::fs::symlink;
use std::process::Command;
use std::{env, thread};

use iced::advanced::widget::operation::{TextInput, focusable, text_input};
use midgard::theme::{Catalog, ResolveOptions};

use super::*;

/// The id of the field for the theme's name.
const FIELD: &str = "theme-name";

/// The settings folder of the test, in the process of its own.
const DIR: &str = "IVALDI_TEST_DIR";

/// Runs `test` in a process of its own, whose environment names only folders in a new
/// settings folder. The library's theme writer finds the data folders through the
/// environment, so without this it would read the themes of the machine.
fn isolated(test: impl FnOnce(&Path)) {
    if let Some(dir) = env::var_os(DIR) {
        return test(Path::new(&dir));
    }
    let dir = tempfile::tempdir().unwrap();
    let under = |name: &str| dir.path().join(name);
    let name = thread::current().name().unwrap().to_owned();
    let output = Command::new(env::current_exe().unwrap())
        .args([&name, "--exact", "--nocapture"])
        .env_clear()
        .env(DIR, dir.path())
        .env("HOME", under("home"))
        .env("XDG_CONFIG_HOME", under("xdg-config-home"))
        .env("XDG_CONFIG_DIRS", under("xdg-config"))
        .env("XDG_DATA_HOME", under("xdg-data-home"))
        .env("XDG_DATA_DIRS", under("xdg-data"))
        .output()
        .unwrap();
    let out = String::from_utf8_lossy(&output.stdout);
    let errors = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success() && out.contains("1 passed"),
        "{out}{errors}"
    );
}

fn at(dir: &Path, files: &[(&str, &str)]) -> Open {
    let path = dir.to_owned();
    Open::over(Folder { path, _made: None }, files)
}

/// A theme of a data folder, on its own: all of Index under another id and name.
fn standalone(id: &str, name: &str) -> String {
    let index = Catalog::builtin().load("index").unwrap();
    let text = index.to_toml_string().unwrap();
    text.replace("id = \"index\"", &format!("id = \"{id}\""))
        .replace("name = \"Index\"", &format!("name = \"{name}\""))
}

/// A theme of a data folder that is built on Index, with a value of each kind.
const WARM: &str = "\
# Installed by a package.
schema = 2
id = \"warm\"
extends = \"index\"
name = \"Warm\"
description = \"Warm paper\"
default_mode = \"dark\"
a_key_of_a_newer_midgard = 1

[palette]
ember = \"#B5523B\"
\"old gold\" = \"#B08D2A\"

[grounds.light.surface]
base = \"#F4EFE6\"

[grounds.light.interaction]
active = \"@ember\"

[grounds.dusk]
extends = \"ash\"

[grounds.unused.surface]
base = \"#102030\"

[modes.dark]
shell = \"dusk\"

[geometry.radius]
control = 3

[families]
ui = \"Inter\"
";

/// [`WARM`], with a ground that only another one uses, and a terminal palette that nothing
/// uses. Both are whole, as a theme file has to have them.
fn warm() -> String {
    let index = standalone("index-copy", "Copy");
    let renamed = |from: &str, to: &str| {
        let blocks = index.split("\n[").filter(|block| block.starts_with(from));
        blocks
            .map(|block| format!("\n[{}\n", block.replacen(from, to, 1)))
            .collect::<String>()
    };
    let ash = renamed("grounds.dark", "grounds.ash");
    let spare = renamed("terminals.dark", "terminals.spare");
    assert!(!ash.is_empty() && !spare.is_empty());
    format!("{WARM}{ash}{spare}")
}

const WARM_FILE: &str = "xdg-data/midgard/themes/warm.toml";

/// What the apps draw for this theme, without the words that tell it from another.
fn drawn(dir: &Path, id: &str) -> [midgard::theme::Theme; 2] {
    let themes = [dir.join("themes"), dir.join("xdg-data/midgard/themes")];
    let file = Catalog::from_dirs(&themes).load(id).unwrap();
    [Mode::Light, Mode::Dark].map(|mode| {
        let options = ResolveOptions {
            mode,
            reduce_motion: false,
        };
        let mut theme = midgard::theme::Theme::resolve(&file, options).unwrap();
        theme.id.clear();
        theme.name.clear();
        theme
    })
}

fn user_themes(open: &Open) -> Vec<String> {
    let folder = fs::read_dir(open.dir.path().join("themes")).unwrap();
    let mut names: Vec<_> = folder
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

fn user_theme(open: &Open, id: &str) -> String {
    let file = open.dir.path().join(format!("themes/{id}.toml"));
    fs::read_to_string(file).unwrap()
}

/// What the field for the name holds.
fn field(open: &Open) -> Option<String> {
    struct Read(Option<String>);
    impl Operation for Read {
        fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
            operate(self);
        }

        fn text_input(&mut self, id: Option<&Id>, _bounds: Rectangle, state: &mut dyn TextInput) {
            if id == Some(&Id::new(FIELD)) {
                self.0 = Some(state.text().to_owned());
            }
        }
    }
    let theme = Theme::classic(Mode::Dark);
    let mut renderer = software();
    let mut ui = UserInterface::build(
        open.page.view(&theme),
        ROOM,
        Cache::default(),
        &mut renderer,
    );
    let mut read = Read(None);
    ui.operate(&renderer, &mut read);
    read.0
}

/// Types `name` in place of what the field holds. The page gets each step, as from a
/// keyboard.
#[track_caller]
fn retype(open: &mut Open, name: &str) {
    let theme = Theme::classic(Mode::Dark);
    let messages = {
        let mut renderer = software();
        let mut ui = UserInterface::build(
            open.page.view(&theme),
            ROOM,
            Cache::default(),
            &mut renderer,
        );
        ui.operate(&renderer, &mut focusable::focus::<()>(Id::new(FIELD)));
        ui.operate(&renderer, &mut text_input::select_all::<()>(Id::new(FIELD)));
        let events: Vec<_> = if name.is_empty() {
            simulator::tap_key(Named::Backspace, None).collect()
        } else {
            simulator::typewrite(name).collect()
        };
        let mut messages = Vec::new();
        let _ = ui.update(
            &events,
            mouse::Cursor::Unavailable,
            &mut renderer,
            &mut clipboard::Null,
            &mut messages,
        );
        messages
    };
    assert!(!messages.is_empty(), "nothing was typed");
    for message in messages {
        open.update(message);
    }
}

const MAKE: &str = "Make my copy";
const SAVE: &str = "Save name";

/// Makes a copy and waits for it.
fn copy(open: &mut Open) {
    assert_eq!(open.click(MAKE), 1);
    assert!(open.store.finish(LIMIT));
    open.until("the copy", |page| !page.editor.saving());
}

/// Saves the name in the field and waits for it.
fn save_name(open: &mut Open) {
    assert_eq!(open.click(SAVE), 1);
    assert!(open.store.finish(LIMIT));
    open.until("the name", |page| !page.editor.saving());
}

fn choose(id: &str) -> String {
    format!("# mine\ntheme = \"{id}\"\nmode = \"light\"\n")
}

#[test]
fn a_built_in_theme_is_copied_as_a_file_that_only_extends_it() {
    isolated(|dir| {
        for (id, shown, new) in [
            ("index", "Index", "my-index"),
            ("classic", "Classic", "my-classic"),
        ] {
            let choice = choose(id);
            let mut open = at(dir, &[("theme.toml", &choice)]);
            assert_eq!(field(&open), Some(format!("My {shown}")));
            assert!(!open.shows(SAVE));
            copy(&mut open);

            assert_eq!(
                user_theme(&open, new),
                format!("schema = 2\nid = \"{new}\"\nname = \"My {shown}\"\nextends = \"{id}\"\n")
            );
            assert_eq!(open.choice().theme, new);
            assert!(open.file().contains(&format!("theme = \"{new}\"")));
            assert!(open.file().contains("# mine"), "{}", open.file());
            assert_eq!(drawn(dir, new), drawn(dir, id));
            // The list has it, and the section now edits it.
            assert!(open.shows(&format!("My {shown}")));
            assert_eq!(field(&open), Some(format!("My {shown}")));
            assert!(open.shows(SAVE) && !open.shows(MAKE));
            assert!(open.page.selection.error().is_none());
            assert_eq!(open.modes.try_iter().count(), 0);
        }
    });
}

#[test]
fn the_name_of_a_copy_is_the_one_that_was_typed() {
    isolated(|dir| {
        let mut open = at(dir, &[]);
        retype(&mut open, "  Night Shift! ");
        copy(&mut open);
        assert!(user_theme(&open, "night-shift").contains("name = \"Night Shift!\""));
        assert_eq!(open.choice().theme, "night-shift");
        // What was typed for the picked theme is used up.
        open.click("Index");
        assert!(open.store.finish(LIMIT));
        open.until("index again", |page| {
            page.selection.value().unwrap().theme == "index"
        });
        assert_eq!(field(&open), Some("My Index".to_owned()));
    });
}

#[test]
fn a_theme_of_a_data_folder_is_extended_and_left_alone() {
    isolated(|dir| {
        let theme = standalone("slate", "Slate");
        let choice = choose("slate");
        let file = "xdg-data/midgard/themes/slate.toml";
        let mut open = at(dir, &[(file, &theme), ("theme.toml", &choice)]);
        copy(&mut open);
        assert_eq!(
            user_theme(&open, "my-slate"),
            "schema = 2\nid = \"my-slate\"\nname = \"My Slate\"\nextends = \"slate\"\n"
        );
        assert_eq!(fs::read_to_string(dir.join(file)).unwrap(), theme);
        assert_eq!(drawn(dir, "my-slate"), drawn(dir, "slate"));
    });
}

#[test]
fn a_theme_that_extends_another_is_copied_beside_it_and_looks_the_same() {
    isolated(|dir| {
        let choice = choose("warm");
        let theme = warm();
        let mut open = at(dir, &[(WARM_FILE, &theme), ("theme.toml", &choice)]);
        let before = "Warm is built on Index, and a theme cannot be built on it. Your copy \
                      is built on Index too, with the changes of Warm, so it looks the same. \
                      Later changes to Warm will not reach it.";
        assert!(open.shows(before));
        copy(&mut open);

        let file = user_theme(&open, "my-warm");
        assert!(file.contains("extends = \"index\""), "{file}");
        for left_out in ["newer", "unused", "spare"] {
            assert!(!file.contains(left_out), "{left_out}: {file}");
        }
        assert!(file.contains("[grounds.ash.surface]"), "{file}");
        assert!(file.contains("\"@ember\""), "{file}");
        assert_eq!(drawn(dir, "my-warm"), drawn(dir, "warm"));
        assert_eq!(open.choice().theme, "my-warm");
        assert_eq!(fs::read_to_string(dir.join(WARM_FILE)).unwrap(), theme);
        let after = "Your copy of Warm is built on Index and holds the changes of Warm, so \
                     it looks the same. Later changes to Warm will not reach it.";
        assert!(open.shows(after));
    });
}

#[test]
fn your_own_theme_is_renamed_in_its_file_with_no_copy() {
    isolated(|dir| {
        let mine = format!("# my colors\n{MINE}");
        let choice = choose("mine");
        let mut open = at(dir, &[("themes/mine.toml", &mine), ("theme.toml", &choice)]);
        assert!(open.shows(SAVE) && !open.shows(MAKE));
        assert_eq!(field(&open), Some("My theme".to_owned()));
        // Nothing to save yet.
        assert_eq!(open.click(SAVE), 0);
        retype(&mut open, "Evening");
        assert_eq!(field(&open), Some("Evening".to_owned()));
        assert_eq!(user_theme(&open, "mine"), mine, "not saved on each key");
        save_name(&mut open);

        assert_eq!(
            user_theme(&open, "mine"),
            mine.replace("My theme", "Evening")
        );
        assert_eq!(user_themes(&open), ["mine.toml"]);
        assert!(open.shows("Evening"));
        assert_eq!(field(&open), Some("Evening".to_owned()));
        assert_eq!(open.file(), choice);
    });
}

#[test]
fn a_new_theme_never_takes_the_place_of_a_file() {
    isolated(|dir| {
        let other = "not a theme [\n";
        let mut open = at(dir, &[("themes/my-index.toml", other)]);
        copy(&mut open);
        assert_eq!(open.choice().theme, "my-index-2");
        // The same name once more.
        fs::write(dir.join("theme.toml"), "theme = \"index\"\n").unwrap();
        open.until("index again", |page| {
            page.selection.value().unwrap().theme == "index"
        });
        copy(&mut open);
        assert_eq!(open.choice().theme, "my-index-3");
        assert_eq!(user_theme(&open, "my-index"), other);
        assert!(user_theme(&open, "my-index-2").contains("name = \"My Index\""));
    });
}

#[test]
fn any_name_gives_a_theme_that_loads() {
    isolated(|dir| {
        let long = "Very long ".repeat(40);
        for (typed, id) in [
            ("Ночь \"тихая\" \\ 夜", "my-theme".to_owned()),
            ("Index", "index-2".to_owned()),
            (long.as_str(), format!("{}very-lon", "very-long-".repeat(4))),
        ] {
            let mut open = at(dir, &[("theme.toml", "theme = \"index\"\n")]);
            retype(&mut open, typed);
            copy(&mut open);
            assert_eq!(open.choice().theme, id);
            let themes = [dir.join("themes")];
            let theme = Catalog::from_dirs(&themes).load(&id).unwrap();
            assert_eq!(theme.name, typed.trim());
        }
    });
}

#[test]
fn a_theme_needs_a_name() {
    isolated(|dir| {
        for (chosen, button) in [("index", MAKE), ("mine", SAVE)] {
            let choice = choose(chosen);
            let mut open = at(dir, &[("themes/mine.toml", MINE), ("theme.toml", &choice)]);
            for name in ["", "   "] {
                retype(&mut open, name);
                assert_eq!(open.click(button), 0, "{chosen}: `{name}`");
                assert!(open.shows("Give the theme a name."));
            }
        }
    });
}

#[test]
fn a_link_to_a_file_elsewhere_is_copied_and_not_changed() {
    isolated(|dir| {
        let linked = MINE.replace("mine", "linked");
        fs::create_dir_all(dir.join("themes")).unwrap();
        fs::write(dir.join("elsewhere.toml"), &linked).unwrap();
        symlink(dir.join("elsewhere.toml"), dir.join("themes/linked.toml")).unwrap();
        let choice = choose("linked");
        let mut open = at(dir, &[("theme.toml", &choice)]);
        assert!(open.shows(MAKE) && !open.shows(SAVE));
        let says = "My theme is a link to a file outside your themes folder, so it is not \
                    changed here. My theme is built on Index, and a theme cannot be built \
                    on it. Your copy is built on Index too, with the changes of My theme, so \
                    it looks the same. Later changes to My theme will not reach it.";
        assert!(open.shows(says));
        copy(&mut open);
        assert_eq!(
            fs::read_to_string(dir.join("elsewhere.toml")).unwrap(),
            linked
        );
        assert!(dir.join("themes/linked.toml").is_symlink());
        assert_eq!(open.choice().theme, "my-my-theme");
        assert_eq!(drawn(dir, "my-my-theme"), drawn(dir, "linked"));
    });
}

#[test]
fn a_rename_of_a_file_that_became_a_link_is_refused() {
    isolated(|dir| {
        let choice = choose("mine");
        let mut open = at(dir, &[("themes/mine.toml", MINE), ("theme.toml", &choice)]);
        retype(&mut open, "Evening");
        fs::rename(dir.join("themes/mine.toml"), dir.join("elsewhere.toml")).unwrap();
        symlink(dir.join("elsewhere.toml"), dir.join("themes/mine.toml")).unwrap();
        save_name(&mut open);
        assert_eq!(
            fs::read_to_string(dir.join("elsewhere.toml")).unwrap(),
            MINE
        );
        assert!(open.page.themes.error().is_some());
    });
}

#[test]
fn a_copy_that_cannot_be_written_is_a_message_and_nothing_is_chosen() {
    isolated(|dir| {
        let choice = choose("index");
        let mut open = at(dir, &[("theme.toml", &choice)]);
        let folder = dir.join("themes");
        fs::set_permissions(&folder, Permissions::from_mode(0o500)).unwrap();
        copy(&mut open);
        fs::set_permissions(&folder, Permissions::from_mode(0o700)).unwrap();

        assert_eq!(user_themes(&open), [""; 0]);
        assert_eq!(open.file(), choice);
        assert_eq!(open.choice().theme, "index");
        let error = open.page.themes.error().unwrap().to_string();
        assert!(error.starts_with("The change was not saved: "), "{error}");
        assert!(open.shows(&error));
        assert!(open.shows(MAKE));
        open.update(Message::Dismiss);
        assert!(!open.shows(&error));
    });
}

#[test]
fn a_copy_that_cannot_be_chosen_is_kept_and_the_message_says_so() {
    isolated(|dir| {
        let choice = choose("index");
        let mut open = at(dir, &[("theme.toml", &choice)]);
        // The library does not replace a file that is read-only.
        let file = dir.join("theme.toml");
        fs::set_permissions(&file, Permissions::from_mode(0o400)).unwrap();
        copy(&mut open);

        assert_eq!(user_themes(&open), ["my-index.toml"]);
        assert_eq!(open.file(), choice);
        assert_eq!(open.choice().theme, "index");
        let error = open.page.selection.error().unwrap().to_string();
        let start = "Your copy of the theme was saved, but it could not be chosen: ";
        assert!(error.starts_with(start), "{error}");
        assert!(open.shows(&error));
        // It is in the list, to be chosen there.
        assert!(open.shows("My Index"));
    });
}

#[test]
fn a_name_that_cannot_be_saved_is_a_message_and_the_field_goes_back() {
    isolated(|dir| {
        let choice = choose("mine");
        let mut open = at(dir, &[("themes/mine.toml", MINE), ("theme.toml", &choice)]);
        let file = dir.join("themes/mine.toml");
        fs::set_permissions(&file, Permissions::from_mode(0o400)).unwrap();
        retype(&mut open, "Evening");
        save_name(&mut open);

        assert_eq!(user_theme(&open, "mine"), MINE);
        assert_eq!(field(&open), Some("My theme".to_owned()));
        let error = open.page.themes.error().unwrap().to_string();
        assert!(error.starts_with("The change was not saved: "), "{error}");
        assert!(open.shows(&error));
    });
}

#[test]
fn a_change_of_the_theme_file_from_outside_shows_in_the_section() {
    let choice = choose("mine");
    let mut open = Open::new(&[("themes/mine.toml", MINE), ("theme.toml", &choice)]);
    let file = open.dir.path().join("themes/mine.toml");
    fs::write(&file, MINE.replace("My theme", "From outside")).unwrap();
    open.until("the new name", |page| {
        let themes = page.themes.value().unwrap();
        let mine = themes.iter().find(|theme| theme.id == "mine").unwrap();
        mine.looks
            .as_ref()
            .is_ok_and(|looks| looks.in_mode(Mode::Dark).name == "From outside")
    });
    assert_eq!(field(&open), Some("From outside".to_owned()));
}

#[test]
fn a_theme_that_cannot_be_used_is_not_offered_for_a_copy() {
    for chosen in ["broken", "gone"] {
        let choice = choose(chosen);
        let open = Open::new(&[
            ("themes/broken.toml", "schema = [\n"),
            ("theme.toml", &choice),
        ]);
        assert!(!open.shows(MAKE) && !open.shows(SAVE));
        assert_eq!(field(&open), None);
        assert!(open.shows(
            "The chosen theme cannot be used, so it cannot be copied or changed. Choose \
             another one."
        ));
    }
}

#[test]
fn a_second_press_makes_no_second_copy() {
    isolated(|dir| {
        let mut open = at(dir, &[]);
        assert_eq!(open.click(MAKE), 1);
        assert_eq!(open.click(MAKE), 0);
        assert!(open.store.finish(LIMIT));
        open.until("the copy", |page| !page.editor.saving());
        assert_eq!(user_themes(&open), ["my-index.toml"]);
    });
}

#[test]
fn the_name_and_the_button_work_from_the_keyboard() {
    let mut open = Open::new(&[]);
    // After the mode, the motion and the two themes: the field, then the button.
    let on_field = open.stop(5);
    let on_button = open.stop(6);
    let theme = Theme::classic(Mode::Dark);
    let label = open.place(&theme, ROOM, MAKE);
    assert!(
        on_button.contains(label.center()),
        "{on_button:?} {label:?}"
    );
    assert!(on_field.y + on_field.height <= on_button.y);
    assert_eq!(open.press(5, Named::Enter).len(), 1);
    for key in [Named::Enter, Named::Space] {
        assert_eq!(open.press(6, key).len(), 1);
    }
    // And a disabled button is no stop.
    retype(&mut open, "");
    assert!(open.press(6, Named::Enter).is_empty());
}

#[test]
fn the_field_for_the_name_has_room_in_the_narrowest_window() {
    let open = Open::new(&[]);
    let theme = Theme::classic(Mode::Dark);
    // The page at the narrowest: the pane, less the scroll bar.
    let width = SIZES.pane_min_width - SIZES.progress_girth - SIZES.gap_tight;
    let size = Size::new(width, 1600.0);
    let view = open.page.view(&theme);
    let mut ui = simulator::Simulator::with_size(iced::Settings::default(), size, view);
    let field = ui.find(Id::new(FIELD)).unwrap().bounds();
    drop(ui);
    let button = open.place(&theme, size, MAKE);
    assert!(field.width > width / 2.0, "{field:?} in {width}");
    assert!(button.y > field.y + field.height, "{button:?} {field:?}");
    assert!(button.x + button.width <= width, "{button:?} is cut off");
}
