use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Instant;

use iced::advanced::subscription::into_recipes;
use iced::futures::executor::block_on;
use iced::futures::{StreamExt, stream};
use iced_test::runtime::{Action, task};
use midgard::theme::{Mode, Preference};
use serde::Deserialize;
use tempfile::TempDir;

use super::*;

/// Far longer than any step takes, so that only a step that never comes reaches it.
const LIMIT: Duration = Duration::from_secs(20);

const PANEL: &str = "\
# my settings
[panel] # at the top
position = \"top\" # or bottom
height = 30

[dock]
size = 5 # small
";

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default)]
struct Panel {
    position: String,
    height: u32,
}

impl Default for Panel {
    fn default() -> Self {
        Self {
            position: "left".to_owned(),
            height: 1,
        }
    }
}

fn panel(position: &str, height: u32) -> Panel {
    Panel {
        position: position.to_owned(),
        height,
    }
}

/// A page without a window: its tasks and subscriptions run on threads of their own, as
/// iced runs them, and their events come back to the test's thread.
struct Page<F: File> {
    followed: Followed<F>,
    events: Receiver<Event<F::Value>>,
    out: Sender<Event<F::Value>>,
}

impl<F: File> Page<F> {
    /// A page that is open and was given the settings.
    fn open(followed: Followed<F>) -> Self {
        let mut page = Self::closed(followed);
        page.follow();
        page.until(|page| page.value().is_some());
        page
    }

    fn closed(followed: Followed<F>) -> Self {
        let (out, events) = channel();
        Self {
            followed,
            events,
            out,
        }
    }

    fn follow(&self) {
        for recipe in into_recipes(self.followed.events()) {
            let out = self.out.clone();
            let mut events = recipe.stream(stream::pending().boxed());
            thread::spawn(move || {
                while let Some(event) = block_on(events.next()) {
                    if out.send(event).is_err() {
                        break;
                    }
                }
            });
        }
    }

    fn run(&self, save: Task<Event<F::Value>>) {
        let out = self.out.clone();
        let mut actions = task::into_stream(save).expect("a save gives a task");
        thread::spawn(move || {
            while let Some(action) = block_on(actions.next()) {
                if let Action::Output(event) = action {
                    let _ = out.send(event);
                }
            }
        });
    }

    /// Takes one event in. Panics when none comes by `end`.
    fn step(&mut self, end: Instant) {
        let event = self
            .events
            .recv_timeout(end.saturating_duration_since(Instant::now()))
            .expect("the event comes in time");
        self.followed.update(event);
    }

    fn until(&mut self, done: impl Fn(&Followed<F>) -> bool) {
        let end = Instant::now() + LIMIT;
        while !done(&self.followed) {
            self.step(end);
        }
    }

    fn until_saved(&mut self) {
        self.until(|followed| followed.saving == 0);
    }

    fn error(&self) -> String {
        self.followed
            .error()
            .map(ToString::to_string)
            .unwrap_or_default()
    }
}

/// A settings folder with these files in it.
fn folder(files: &[(&str, &str)]) -> (TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    for (name, text) in files {
        fs::write(dir.path().join(name), text).unwrap();
    }
    let store = Store::in_dir(dir.path());
    (dir, store)
}

fn config(dir: &TempDir) -> PathBuf {
    dir.path().join("config.toml")
}

fn theme(dir: &TempDir) -> PathBuf {
    dir.path().join("theme.toml")
}

fn read(path: impl AsRef<Path>) -> String {
    fs::read_to_string(path).unwrap()
}

/// Makes the store's thread wait until the sender is dropped.
fn hold(store: &Store) -> Sender<()> {
    let (release, held) = channel::<()>();
    drop(store.ask(move |_| held.recv().is_ok()));
    release
}

#[test]
fn a_table_is_loaded_and_a_save_changes_only_the_given_keys() {
    let (dir, store) = folder(&[("config.toml", PANEL)]);
    let mut page = Page::open(store.table::<Panel>("panel"));
    assert_eq!(page.followed.value(), Some(&panel("top", 30)));

    let save = page
        .followed
        .save(panel("bottom", 30), |edit| edit.set("position", "bottom"));
    page.run(save);
    page.until_saved();

    assert_eq!(page.followed.value(), Some(&panel("bottom", 30)));
    assert_eq!(page.error(), "");
    let wanted = PANEL.replace("\"top\" #", "\"bottom\" #");
    assert_eq!(read(config(&dir)), wanted);
}

#[test]
fn a_choice_is_saved_without_undoing_what_another_program_changed() {
    let text = "schema = 2 # mine\ntheme = \"index\"\nmode = \"auto\"\nreduce_motion = \"off\"\n";
    let (dir, store) = folder(&[("theme.toml", text)]);
    let mut page = Page::closed(store.selection());
    page.follow();
    page.until(|page| page.value().is_some());

    // The page has not heard of this yet.
    fs::write(theme(&dir), text.replace("index", "classic")).unwrap();
    let save = page
        .followed
        .save(|choice| choice.mode = Preference::Fixed(Mode::Dark));
    page.run(save);
    page.until_saved();

    let wanted = text.replace("index", "classic").replace("auto", "dark");
    assert_eq!(read(theme(&dir)), wanted);
    let shown = page.followed.value().unwrap();
    assert_eq!(shown.theme, "classic");
    assert_eq!(shown.mode, Preference::Fixed(Mode::Dark));
}

#[test]
fn a_control_shows_the_new_value_at_once_and_the_real_one_after_a_failed_save() {
    // `position` is a table here, so the page's change cannot be made.
    let text = "[panel]\nheight = 30\n[panel.colors]\nback = 1\n";
    let (dir, store) = folder(&[("config.toml", text)]);
    let mut page = Page::open(store.table::<Panel>("panel"));
    let save = page
        .followed
        .save(panel("left", 7), |edit| edit.set("colors", 7));
    assert_eq!(page.followed.value(), Some(&panel("left", 7)));
    page.run(save);
    page.until_saved();

    assert_eq!(page.followed.value(), Some(&panel("left", 30)));
    assert!(matches!(page.followed.error(), Some(Error::Save(_))));
    assert!(
        page.error().contains("config.toml: cannot change colors"),
        "{}",
        page.error()
    );
    assert_eq!(read(config(&dir)), text);

    page.followed.dismiss();
    assert_eq!(page.error(), "");
}

#[test]
fn a_failed_save_of_the_choice_gives_the_real_one_back() {
    let (dir, store) = folder(&[("theme.toml", "mode = \"dark\"\n")]);
    let mut page = Page::open(store.selection());
    let save = page.followed.save(|choice| {
        choice.theme = "Not An Id".to_owned();
    });
    page.run(save);
    page.until_saved();
    assert_eq!(page.followed.value().unwrap().theme, "index");
    assert!(matches!(page.followed.error(), Some(Error::Save(_))));
    assert_eq!(read(theme(&dir)), "mode = \"dark\"\n");
}

#[test]
fn a_file_that_does_not_parse_is_an_error_until_it_is_mended() {
    let (dir, store) = folder(&[("config.toml", "[panel\n")]);
    let mut page = Page::open(store.table::<Panel>("panel"));
    assert_eq!(page.followed.value(), Some(&Panel::default()));
    assert!(matches!(page.followed.error(), Some(Error::Load(_))));
    assert!(page.error().contains("config.toml:1"), "{}", page.error());

    // The settings are the ones that the page shows already.
    fs::write(config(&dir), "[panel]\nheight = 1\n").unwrap();
    page.until(|page| page.error().is_none());
    assert_eq!(page.followed.value(), Some(&Panel::default()));
}

#[test]
fn a_file_that_breaks_keeps_the_last_settings_also_after_a_save_that_it_fails() {
    let (dir, store) = folder(&[("config.toml", PANEL)]);
    let mut page = Page::open(store.table::<Panel>("panel"));
    fs::write(config(&dir), "[panel\n").unwrap();
    page.until(|page| page.error().is_some());
    assert_eq!(page.followed.value(), Some(&panel("top", 30)));

    let save = page
        .followed
        .save(panel("top", 9), |edit| edit.set("height", 9));
    page.run(save);
    page.until_saved();
    assert_eq!(page.followed.value(), Some(&panel("top", 30)));
    assert!(matches!(page.followed.error(), Some(Error::Save(_))));
    assert_eq!(read(config(&dir)), "[panel\n");
}

#[test]
fn a_choice_that_does_not_parse_is_an_error_until_it_is_mended() {
    let (dir, store) = folder(&[("theme.toml", "mode = [\n")]);
    let mut page = Page::open(store.selection());
    let error = page.error();
    assert!(error.contains("theme.toml: ") && error.contains("line 1"));
    assert_eq!(error.lines().count(), 1, "{error}");
    fs::write(theme(&dir), "mode = \"auto\"\n").unwrap();
    page.until(|page| page.error().is_none());
}

#[test]
fn quick_saves_land_in_order_and_the_control_never_shows_an_older_value() {
    let (dir, store) = folder(&[("config.toml", PANEL)]);
    let mut page = Page::open(store.table::<Panel>("panel"));
    for height in 100..=140 {
        let save = page.followed.save(panel("top", height), move |edit| {
            // The first ones are the slowest.
            thread::sleep(Duration::from_millis(u64::from(140 - height) / 4));
            edit.set("height", height)
        });
        page.run(save);
    }
    let end = Instant::now() + LIMIT;
    while page.followed.saving > 0 {
        assert_eq!(page.followed.value(), Some(&panel("top", 140)));
        page.step(end);
    }
    assert_eq!(read(config(&dir)), PANEL.replace("30", "140"));
    // What the file watcher makes of the saves arrives now.
    let quiet = Instant::now() + Duration::from_millis(600);
    while let Ok(event) = page
        .events
        .recv_timeout(quiet.saturating_duration_since(Instant::now()))
    {
        page.followed.update(event);
        assert_eq!(page.followed.value(), Some(&panel("top", 140)));
    }
}

#[test]
fn news_from_before_a_save_does_not_move_the_control_back() {
    let (_dir, store) = folder(&[("config.toml", PANEL)]);
    let mut page = Page::open(store.table::<Panel>("panel"));
    let file = page.followed.file.clone();
    // Read now, and delivered after the save.
    let late = block_on(store.ask(move |worker| worker.read(&file))).unwrap();
    let save = page
        .followed
        .save(panel("top", 50), |edit| edit.set("height", 50));
    page.run(save);
    page.until_saved();
    page.followed.update(Event(News::Read(late)));
    assert_eq!(page.followed.value(), Some(&panel("top", 50)));
}

#[test]
fn a_failed_save_stays_visible_when_a_later_one_in_the_row_works() {
    let (_dir, store) = folder(&[("config.toml", PANEL)]);
    let mut page = Page::open(store.table::<Panel>("panel"));
    let bad = page
        .followed
        .save(panel("top", 1), |edit| edit.set("not a key", 1));
    let good = page
        .followed
        .save(panel("top", 2), |edit| edit.set("height", 2));
    // The answer of the failed save comes first, so that the later one could clear it.
    page.run(bad);
    page.until(|page| page.saving == 1);
    page.run(good);
    page.until_saved();
    assert_eq!(page.followed.value(), Some(&panel("top", 2)));
    assert!(matches!(page.followed.error(), Some(Error::Save(_))));

    let next = page
        .followed
        .save(panel("top", 3), |edit| edit.set("height", 3));
    page.run(next);
    page.until_saved();
    assert_eq!(page.error(), "");
}

#[test]
fn a_failed_save_stays_visible_when_the_file_breaks_and_is_mended() {
    let (dir, store) = folder(&[("config.toml", PANEL)]);
    let mut page = Page::open(store.table::<Panel>("panel"));
    let bad = page
        .followed
        .save(panel("top", 1), |edit| edit.set("not a key", 1));
    page.run(bad);
    page.until_saved();
    let failed = page.error();

    fs::write(config(&dir), "[panel\n").unwrap();
    // Read by hand, so that the test knows that the news has arrived.
    let file = page.followed.file.clone();
    let broken = block_on(store.ask(move |worker| worker.read(&file))).unwrap();
    page.followed.update(Event(News::Read(broken)));
    assert_eq!(page.error(), failed);

    fs::write(config(&dir), "[panel]\nheight = 4\n").unwrap();
    page.until(|page| page.value() == Some(&panel("left", 4)));
    assert_eq!(page.error(), failed);

    page.followed.dismiss();
    assert_eq!(page.error(), "");
}

#[test]
fn a_file_that_is_still_broken_shows_after_the_failed_save_is_dismissed() {
    let (dir, store) = folder(&[("config.toml", PANEL)]);
    let mut page = Page::open(store.table::<Panel>("panel"));
    fs::write(config(&dir), "[panel\n").unwrap();
    page.until(|page| page.error().is_some());
    let save = page
        .followed
        .save(panel("top", 9), |edit| edit.set("height", 9));
    page.run(save);
    page.until_saved();
    page.followed.dismiss();
    assert!(matches!(page.followed.error(), Some(Error::Load(_))));
    page.followed.dismiss();
    assert_eq!(page.error(), "");
}

/// A store that records the modes that would go to the desktop's color scheme.
fn recorded(dir: &TempDir) -> (Store, Receiver<Preference<Mode>>) {
    let (told, modes) = channel();
    let store = Store::in_dir_with_color_scheme(dir.path(), move |choice| {
        let _ = told.send(choice.mode);
    });
    (store, modes)
}

fn save_choice(page: &mut Page<Choice>, change: impl Fn(&mut Selection) + Send + 'static) {
    let save = page.followed.save(change);
    page.run(save);
    page.until_saved();
}

#[test]
fn only_a_saved_change_of_the_mode_goes_to_the_color_scheme() {
    let (dir, _) = folder(&[("theme.toml", "mode = \"light\"\n")]);
    let (store, modes) = recorded(&dir);
    let mut page = Page::open(store.selection());
    save_choice(&mut page, |choice| "classic".clone_into(&mut choice.theme));
    save_choice(&mut page, |choice| {
        choice.reduce_motion = Preference::Fixed(true);
    });
    // Saves nothing: the id is not one.
    save_choice(&mut page, |choice| {
        choice.mode = Preference::Fixed(Mode::Dark);
        "Not An Id".clone_into(&mut choice.theme);
    });
    save_choice(&mut page, |choice| {
        choice.mode = Preference::Fixed(Mode::Dark)
    });
    // So that the next mode does not take the place of this one before it is written.
    assert!(store.finish(LIMIT));
    save_choice(&mut page, |choice| choice.mode = Preference::Auto);
    assert!(store.finish(LIMIT));
    // Under `auto`, a write would clear a preference that another program set.
    save_choice(&mut page, |choice| "index".clone_into(&mut choice.theme));
    save_choice(&mut page, |choice| choice.mode = Preference::Auto);
    assert!(store.finish(LIMIT));
    let modes: Vec<_> = modes.try_iter().collect();
    assert_eq!(modes, [Preference::Fixed(Mode::Dark), Preference::Auto]);
}

#[test]
fn the_end_of_the_program_waits_for_the_color_scheme() {
    let (dir, _) = folder(&[]);
    let (release, held) = channel::<()>();
    let held = std::sync::Mutex::new(held);
    let store = Store::in_dir_with_color_scheme(dir.path(), move |_| {
        let _ = held.lock().unwrap().recv();
    });
    let mut page = Page::open(store.selection());
    // The answer of the save does not wait for the color scheme.
    save_choice(&mut page, |choice| {
        choice.mode = Preference::Fixed(Mode::Dark)
    });
    assert!(!store.finish(Duration::from_millis(20)));
    drop(release);
    assert!(store.finish(LIMIT));
}

#[test]
fn a_stuck_color_scheme_holds_up_no_save_and_gets_the_newest_mode() {
    let (dir, _) = folder(&[("theme.toml", "mode = \"light\"\n")]);
    let (told, modes) = channel();
    let (release, held) = channel::<()>();
    let held = std::sync::Mutex::new(held);
    let store = Store::in_dir_with_color_scheme(dir.path(), move |choice| {
        let _ = told.send(choice.mode);
        // Stuck until the sender is dropped.
        let _ = held.lock().unwrap().recv();
    });
    let mut page = Page::open(store.selection());
    let dark = Preference::Fixed(Mode::Dark);
    let light = Preference::Fixed(Mode::Light);
    save_choice(&mut page, move |choice| choice.mode = dark);
    assert_eq!(modes.recv_timeout(LIMIT), Ok(dark));
    for mode in [light, dark, Preference::Auto] {
        save_choice(&mut page, move |choice| choice.mode = mode);
    }
    save_choice(&mut page, |choice| "classic".clone_into(&mut choice.theme));
    let saved = read(theme(&dir));
    assert!(saved.contains("mode = \"auto\""), "{saved}");
    assert!(saved.contains("theme = \"classic\""), "{saved}");
    drop(release);
    assert!(store.finish(LIMIT));
    // Only the newest of the modes that waited, which is `auto`.
    assert_eq!(modes.try_iter().collect::<Vec<_>>(), [Preference::Auto]);
}

fn ids(themes: &[Installed]) -> Vec<&str> {
    themes.iter().map(|theme| theme.id.as_str()).collect()
}

const MINE: &str = "schema = 2\nid = \"mine\"\nextends = \"index\"\nname = \"My theme\"\n";

#[test]
fn the_installed_themes_are_listed_with_their_looks_or_reasons() {
    let (dir, _) = folder(&[]);
    fs::create_dir_all(dir.path().join("themes")).unwrap();
    fs::write(dir.path().join("themes/mine.toml"), MINE).unwrap();
    fs::write(dir.path().join("themes/broken.toml"), "schema = [\n").unwrap();
    let page = Page::open(Store::in_dir(dir.path()).themes());
    let themes = page.followed.value().unwrap();
    assert_eq!(ids(themes), ["broken", "classic", "index", "mine"]);
    let reason = themes[0].looks.as_ref().unwrap_err();
    assert!(reason.contains("line 1"), "{reason}");
    assert_eq!(reason.lines().count(), 1, "{reason}");
    let mine = themes[3].looks.as_ref().unwrap();
    assert_eq!(mine.in_mode(Mode::Light).name, "My theme");
    assert_eq!(mine.in_mode(Mode::Light).mode, Mode::Light);
    assert_eq!(mine.in_mode(Mode::Dark).mode, Mode::Dark);
}

#[test]
fn a_theme_that_is_added_changed_or_removed_reaches_the_page() {
    let (dir, store) = folder(&[]);
    let mut page = Page::open(store.themes());
    assert_eq!(ids(page.followed.value().unwrap()), ["classic", "index"]);

    let file = dir.path().join("themes/mine.toml");
    fs::create_dir_all(dir.path().join("themes")).unwrap();
    fs::write(&file, MINE).unwrap();
    page.until(|page| page.value().unwrap().len() == 3);

    fs::write(&file, "schema = [\n").unwrap();
    page.until(|page| page.value().unwrap()[2].looks.is_err());

    fs::remove_file(&file).unwrap();
    page.until(|page| page.value().unwrap().len() == 2);
}

#[test]
fn an_outside_change_to_a_table_reaches_the_page() {
    let (dir, store) = folder(&[("config.toml", PANEL)]);
    let mut page = Page::open(store.table::<Panel>("panel"));
    fs::write(config(&dir), PANEL.replace("30", "44")).unwrap();
    page.until(|page| page.value() == Some(&panel("top", 44)));
}

#[test]
fn an_outside_change_to_the_choice_reaches_the_page() {
    // The folder does not exist yet.
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("midgard");
    let mut page = Page::open(Store::in_dir(&dir).selection());
    assert_eq!(page.followed.value(), Some(&Selection::default()));

    fs::create_dir(&dir).unwrap();
    fs::write(dir.join("theme.toml"), "reduce_motion = \"off\"\n").unwrap();
    page.until(|page| page.value().unwrap().reduce_motion == Preference::Fixed(false));

    // An editor that replaces the file.
    fs::write(dir.join("new"), "mode = \"light\"\n").unwrap();
    fs::rename(dir.join("new"), dir.join("theme.toml")).unwrap();
    let light = Selection {
        mode: Preference::Fixed(Mode::Light),
        ..Selection::default()
    };
    page.until(|page| page.value() == Some(&light));
}

#[test]
fn a_save_that_another_program_undoes_is_followed_back() {
    let old = "theme = \"index\"\nmode = \"light\"\nreduce_motion = \"off\"\n";
    let (dir, store) = folder(&[("theme.toml", old), ("config.toml", PANEL)]);
    let mut choice = Page::open(store.selection());
    let mut table = Page::open(store.table::<Panel>("panel"));
    let save = choice
        .followed
        .save(|choice| choice.mode = Preference::Fixed(Mode::Dark));
    choice.run(save);
    choice.until_saved();
    let save = table
        .followed
        .save(panel("top", 2), |edit| edit.set("height", 2));
    table.run(save);
    table.until_saved();
    fs::write(theme(&dir), old).unwrap();
    fs::write(config(&dir), PANEL).unwrap();
    choice.until(|page| page.value().unwrap().mode == Preference::Fixed(Mode::Light));
    table.until(|page| page.value() == Some(&panel("top", 30)));
}

#[test]
fn the_calling_thread_never_waits_for_a_file() {
    let (dir, store) = folder(&[("config.toml", PANEL)]);
    let release = hold(&store);
    // Each of these returns while the thread that does the file work is held.
    let mut page = Page::closed(store.table::<Panel>("panel"));
    page.follow();
    let save = page
        .followed
        .save(panel("top", 2), |edit| edit.set("height", 2));
    page.run(save);
    assert_eq!(page.followed.value(), Some(&panel("top", 2)));
    assert_eq!(read(config(&dir)), PANEL);
    drop(release);
    page.until_saved();
    assert_eq!(read(config(&dir)), PANEL.replace("30", "2"));
}

#[test]
fn a_save_that_panics_fails_alone() {
    let (dir, store) = folder(&[("config.toml", PANEL)]);
    let mut page = Page::open(store.table::<Panel>("panel"));
    let bad = page
        .followed
        .save(panel("top", 1), |_| panic!("a test page's save fails"));
    page.run(bad);
    page.until_saved();
    assert!(matches!(page.followed.error(), Some(Error::Save(_))));
    assert_eq!(page.followed.value(), Some(&panel("top", 30)));
    let good = page
        .followed
        .save(panel("top", 2), |edit| edit.set("height", 2));
    page.run(good);
    page.until_saved();
    assert_eq!(read(config(&dir)), PANEL.replace("30", "2"));
}

#[test]
fn the_end_of_the_program_waits_for_saves_but_not_for_ever() {
    let (dir, store) = folder(&[("config.toml", PANEL)]);
    let mut page = Page::closed(store.table::<Panel>("panel"));
    let release = hold(&store);
    // The page is gone, and with it the task.
    drop(
        page.followed
            .save(panel("top", 2), |edit| edit.set("height", 2)),
    );
    assert!(!store.finish(Duration::from_millis(20)));
    assert_eq!(read(config(&dir)), PANEL);
    drop(release);
    assert!(store.finish(LIMIT));
    assert_eq!(read(config(&dir)), PANEL.replace("30", "2"));
}
