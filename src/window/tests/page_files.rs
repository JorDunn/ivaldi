//! The pages of page files in the whole window: they are found, drawn and used with the
//! keyboard and the pointer, on folders of their own.

use std::fs::{self, Permissions};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use iced::advanced::subscription::into_recipes;
use iced_test::selector::Candidate;
use iced_test::simulator::Simulator;
use tempfile::TempDir;

use super::*;
use crate::focus::focus_in;

/// Far longer than any step takes, so that only a step that never comes reaches it.
pub(super) const LIMIT: Duration = Duration::from_secs(20);

/// Room for a whole page.
pub(super) const TALL: Size = Size::new(1000.0, 4000.0);

/// The folders for page files of [`Store::in_dir`]: the user's and the system's.
const USER: &str = "xdg-data-home/midgard/pages";
const SYSTEM: &str = "xdg-data/midgard/pages";

/// The places of the controls of the example.
const EDGE: usize = 0;
const ICON: usize = 1;
const HEIGHT: usize = 2;
const MODULES: usize = 3;
const CHARS: usize = 4;
const SOUNDS: usize = 5;
const DELAY: usize = 6;
const LAUNCHER: usize = 8;
const WALLPAPER: usize = 9;
const FOLDER: usize = 10;

/// The complete example of the document.
fn example() -> &'static str {
    let document = include_str!("../../../docs/PAGE-FORMAT.md");
    let part = document.split("## Complete example").nth(1).unwrap();
    let part = part.split("```toml\n").nth(1).unwrap();
    part.split("```").next().unwrap()
}

/// A page with these keys in its one control.
fn small(title: &str, control: &str) -> String {
    format!(
        "schema = 1\ntitle = \"{title}\"\ntable = \"t\"\n[[section]]\n[[section.control]]\n\
         key = \"k\"\nlabel = \"The setting\"\n{control}\n"
    )
}

/// The window with the pages of these files, on a settings folder of its own.
pub(super) struct Trial {
    pub(super) window: Harness,
    pub(super) store: Store,
    pub(super) dir: TempDir,
    sent: mpsc::Receiver<Message>,
}

impl Trial {
    /// The first page is not from a file, and is open. The pages of the files are not
    /// there yet.
    fn before(files: &[(&str, &str)], config: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        for (path, text) in files {
            let path = dir.path().join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        fs::write(dir.path().join("config.toml"), config).unwrap();
        let log = Log::default();
        let built_in = entry(TestPage {
            title: "Built in",
            keywords: &[],
            log: log.clone(),
        });
        Self {
            window: Harness::with_pages(crate::testing::theme(), vec![built_in], log),
            store: Store::in_dir(dir.path()),
            dir,
            sent: mpsc::channel().1,
        }
    }

    /// A window with the one page that `page` makes, in this folder. Open it with `open(0)`.
    pub(super) fn with(dir: TempDir, page: impl FnOnce(&Store) -> Entry) -> Self {
        let store = Store::in_dir(dir.path());
        let pages = vec![page(&store)];
        Self {
            window: Harness::with_pages(crate::testing::theme(), pages, Log::default()),
            store,
            dir,
            sent: mpsc::channel().1,
        }
    }

    fn new(files: &[(&str, &str)], config: &str) -> Self {
        let mut trial = Self::before(files, config);
        trial.load();
        trial
    }

    fn load(&mut self) {
        let late = pages::from_files(&self.store).map(Message::Late);
        self.window.run(late);
    }

    /// Opens the page at this place of the list, and waits for its settings.
    pub(super) fn open(&mut self, page: usize) {
        self.window.send(Message::Open(page));
        self.listen();
        let first = self.sent.recv_timeout(LIMIT).expect("the settings come");
        self.window.send(first);
    }

    /// Starts the subscriptions that the window has now. The ones from before end.
    pub(super) fn listen(&mut self) {
        let (out, sent) = mpsc::channel();
        for recipe in into_recipes(self.window.app.events()) {
            let out = out.clone();
            let mut stream = recipe.stream(stream::pending().boxed());
            thread::spawn(move || {
                while let Some(message) = block_on(stream.next()) {
                    if out.send(message).is_err() {
                        break;
                    }
                }
            });
        }
        self.sent = sent;
    }

    /// The example, open.
    pub(super) fn example(config: &str) -> Self {
        let mut trial = Self::new(&[(&format!("{SYSTEM}/example.toml"), example())], config);
        trial.open(1);
        trial
    }

    /// A page with one control, open.
    fn control(control: &str, config: &str) -> Self {
        let page = small("Small", control);
        let mut trial = Self::new(&[(&format!("{SYSTEM}/small.toml"), &page)], config);
        trial.open(1);
        trial
    }

    pub(super) fn config(&self) -> String {
        assert!(self.store.finish(LIMIT));
        fs::read_to_string(self.dir.path().join("config.toml")).unwrap()
    }

    pub(super) fn ui(&self) -> Simulator<'_, Message> {
        Simulator::with_size(iced::Settings::default(), TALL, self.window.app.view())
    }

    /// Whether `text` is on a line or in a field of its own.
    pub(super) fn shows(&self, text: &str) -> bool {
        self.ui().find(text).is_ok()
    }

    #[track_caller]
    pub(super) fn click(&mut self, text: &str) {
        let mut ui = self.ui();
        ui.click(text)
            .unwrap_or_else(|_| panic!("{text} is not on the page"));
        for message in ui.into_messages().collect::<Vec<_>>() {
            self.window.send(message);
        }
    }

    /// Gives the focus to the first control in this container.
    pub(super) fn focus(&mut self, id: String) {
        self.window.run(focus_in(id));
    }

    pub(super) fn press(&mut self, id: String, key: Named) {
        self.focus(id);
        self.window.key(key);
    }

    /// Replaces the text in the field of the control.
    fn write(&mut self, control: usize, text: &str) {
        self.focus(field(control));
        let all = Key::Character("a".into());
        self.window.key_with(all, Modifiers::CTRL);
        self.window.key(Named::Backspace);
        self.window.write(text);
    }

    /// The window is drawn again after each key, which is when a field sees that it has
    /// lost the focus.
    pub(super) fn redraw(&mut self) {
        let redraw = window::Event::RedrawRequested(Instant::now());
        self.window.events(&[Event::Window(redraw)]);
    }

    pub(super) fn tab(&mut self) {
        self.window.key(Named::Tab);
        self.redraw();
    }

    /// Takes changes from outside in until `done`.
    pub(super) fn until(&mut self, what: &str, done: impl Fn(&Self) -> bool) {
        let end = Instant::now() + LIMIT;
        while !done(self) {
            let left = end.saturating_duration_since(Instant::now());
            let next = self.sent.recv_timeout(left);
            self.window
                .send(next.unwrap_or_else(|_| panic!("never: {what}")));
        }
    }

    /// Changes the file as another program does, and waits until the page has it.
    pub(super) fn outside(&mut self, config: &str, done: impl Fn(&Self) -> bool) {
        // As in the window, which is drawn after the focus has moved.
        self.redraw();
        fs::write(self.dir.path().join("config.toml"), config).unwrap();
        self.until("the change from outside", done);
        self.redraw();
    }

    /// Where the container with this id is on the screen, and whether the control with the
    /// focus is in it.
    pub(super) fn part(&mut self, id: &str) -> Option<(Rectangle, bool)> {
        let mut part = Part {
            id: id.to_owned().into(),
            entering: false,
            inside: false,
            bounds: None,
            focused: false,
        };
        self.window
            .with_ui(|ui, renderer| ui.operate(renderer, &mut part));
        let up = Vector::new(0.0, -self.window.shown().offset);
        part.bounds.map(|bounds| (bounds + up, part.focused))
    }

    /// Scrolls to the top, and gives the middle of this text there.
    #[track_caller]
    pub(super) fn place_of(&mut self, text: &str) -> Point {
        self.window.scroll(0.0);
        let mut words = Words {
            text: text.to_owned(),
            bounds: None,
        };
        self.window
            .with_ui(|ui, renderer| ui.operate(renderer, &mut words));
        let bounds = words.bounds;
        bounds
            .unwrap_or_else(|| panic!("{text} is not on the page"))
            .center()
    }

    #[track_caller]
    pub(super) fn assert_focus_in(&mut self, id: &str) {
        self.redraw();
        let part = self.part(id);
        assert!(
            matches!(part, Some((_, true))),
            "no focus in {id}: {part:?}"
        );
        // The ring is in view too.
        let Shown { view, control, .. } = self.window.shown();
        let control = control.expect("the control is on the page");
        assert!(control.y >= view.y && control.y + control.height <= view.y + view.height);
    }

    #[track_caller]
    pub(super) fn assert_in_view(&mut self, id: &str) {
        self.redraw();
        let (place, _) = self.part(id).expect("it is on the page");
        let view = self.window.shown().view;
        // iced scrolls to a whole pixel, also at the end of the page.
        let end = view.y + view.height + 1.0;
        assert!(
            place.y >= view.y && place.y + place.height < end,
            "{place:?} is not in {view:?}"
        );
    }

    /// While `change` runs, no setting can be saved: nothing can be written beside the file.
    pub(super) fn without_access(&mut self, change: impl FnOnce(&mut Self)) {
        let dir = self.dir.path().to_owned();
        let access = |mode| fs::set_permissions(&dir, Permissions::from_mode(mode)).unwrap();
        access(0o500);
        change(self);
        assert!(self.store.finish(LIMIT));
        access(0o700);
    }

    pub(super) fn whole_page(&mut self) -> Vec<u8> {
        self.window.pixels()
    }
}

/// Finds a text.
struct Words {
    text: String,
    bounds: Option<Rectangle>,
}

impl Operation for Words {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
        operate(self);
    }

    fn text(&mut self, _id: Option<&Id>, bounds: Rectangle, text: &str) {
        if text == self.text {
            self.bounds = Some(bounds);
        }
    }
}

/// Finds a container, and whether the focus is in it.
struct Part {
    id: Id,
    entering: bool,
    inside: bool,
    bounds: Option<Rectangle>,
    focused: bool,
}

impl Operation for Part {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
        let outer = self.inside;
        self.inside |= std::mem::take(&mut self.entering);
        operate(self);
        self.inside = outer;
    }

    fn container(&mut self, id: Option<&Id>, bounds: Rectangle) {
        self.entering = id == Some(&self.id);
        if self.entering {
            self.bounds = Some(bounds);
        }
    }

    fn focusable(&mut self, _id: Option<&Id>, _bounds: Rectangle, state: &mut dyn Focusable) {
        self.focused |= self.inside && state.is_focused();
    }
}

fn note(control: usize) -> String {
    format!("form-0-control-{control}-note")
}

fn field(control: usize) -> String {
    format!("form-0-control-{control}")
}

fn row(control: usize, row: usize) -> String {
    format!("form-0-control-{control}-row-{row}")
}

fn button(control: usize, row: usize, button: usize) -> String {
    format!("form-0-control-{control}-row-{row}-button-{button}")
}

#[test]
fn page_files_are_listed_after_the_other_pages_and_the_users_file_wins() {
    let trial = Trial::new(
        &[
            (
                &format!("{SYSTEM}/panel.toml"),
                &small("Panel", "type = \"text\""),
            ),
            (
                &format!("{USER}/panel.toml"),
                &small("My panel", "type = \"text\""),
            ),
            (
                &format!("{SYSTEM}/files.toml"),
                &small("Files", "type = \"text\""),
            ),
            // The name of a page that is built in takes nothing away.
            (
                &format!("{SYSTEM}/about.toml"),
                &small("Built in", "type = \"text\""),
            ),
        ],
        "",
    );
    assert_eq!(
        trial.window.listed(),
        ["Built in", "Built in", "Files", "My panel"]
    );
}

#[test]
fn the_search_finds_a_page_file_by_title_and_keyword() {
    let mut trial = Trial::example("");
    for search in ["exam", "WALLP", "demo volume"] {
        trial.window.send(Message::Search(search.to_owned()));
        assert_eq!(trial.window.listed(), ["Example"], "{search}");
    }
    // Labels are not looked at.
    trial.window.send(Message::Search("launcher".to_owned()));
    assert!(trial.window.listed().is_empty());
}

#[test]
fn pages_that_come_late_disturb_neither_the_open_page_nor_the_search() {
    let mut trial = Trial::before(&[(&format!("{SYSTEM}/example.toml"), example())], "");
    trial.window.log();
    trial.window.key(Named::Tab);
    trial.window.key(Named::Tab);
    trial.window.write("wal");
    trial.load();
    trial.window.write("lp");
    assert_eq!(trial.window.app.search, "wallp");
    assert_eq!(trial.window.listed(), ["Example"]);
    assert_eq!(trial.window.app.open, 0);
    assert_eq!(trial.window.log(), [""; 0]);
}

#[test]
fn a_page_file_that_does_not_load_is_reported_with_its_reason() {
    let newer = example().replace("schema = 1", "schema = 3");
    let mut trial = Trial::new(
        &[
            (&format!("{SYSTEM}/example.toml"), example()),
            (&format!("{USER}/newer.toml"), &newer),
            (&format!("{USER}/broken.toml"), "schema = 1\ntitle = 3\n"),
        ],
        "",
    );
    assert_eq!(trial.window.listed(), ["Built in", "Example", "Page files"]);
    trial.window.send(Message::Open(2));
    let path = trial.dir.path().join(USER).join("newer.toml");
    assert!(trial.shows(path.to_str().unwrap()));
    assert!(trial.shows("Line 1: `schema` is 3, and this ivaldi reads up to 2"));
    let reasons = "Line 2: `title` must be a string that is not blank and is one line";
    let mut ui = trial.ui();
    let found = ui.find(|target: Candidate<'_>| match target {
        Candidate::Text { content, .. } => content.contains(reasons).then_some(()),
        _ => None,
    });
    assert!(found.is_ok());
    // Each file is a stop, so that the keyboard scrolls to it.
    drop(ui);
    let mut seen = vec![trial.whole_page()];
    trial.window.shift_tab();
    seen.push(trial.whole_page());
    trial.window.shift_tab();
    seen.push(trial.whole_page());
    assert!(seen[0] != seen[1] && seen[1] != seen[2] && seen[0] != seen[2]);
}

#[test]
fn without_a_problem_there_is_no_page_about_problems() {
    let trial = Trial::example("");
    assert_eq!(trial.window.listed(), ["Built in", "Example"]);
}

#[test]
fn a_page_shows_all_the_words_of_its_file() {
    let trial = Trial::example("");
    for text in [
        "Example",
        "Settings of the example app.",
        "Appearance",
        "Behavior",
        "The app reads these settings once, at start.",
        "Screen edge",
        "Where the bar sits.",
        "px",
        "characters",
        "Clock",
        "Volume",
        "Tray",
        "Save pictures in",
    ] {
        assert!(trial.shows(text), "{text} is not on the page");
    }
}

/// What the file says after `change`, below `[t]`.
fn saved(control: &str, before: &str, change: impl FnOnce(&mut Trial)) -> String {
    let mut trial = Trial::control(control, &format!("[t]\n{before}"));
    change(&mut trial);
    let config = trial.config();
    config
        .strip_prefix("[t]\n")
        .expect("the table stays")
        .to_owned()
}

const COLORS: &str = "choices = [{ value = \"r\", label = \"Red\" }, \
                      { value = \"g\", label = \"Green\" }, { value = \"b\", label = \"Blue\" }]";

#[test]
fn each_control_type_saves_the_value_that_the_document_names() {
    let choice = format!("type = \"choice\"\n{COLORS}");
    let custom = format!("{choice}\ncustom = true");
    let list = format!("type = \"list\"\ndefault = [\"r\", \"g\"]\n{COLORS}");
    let toggle = "type = \"toggle\"\ndefault = true";
    let key = |key| move |trial: &mut Trial| trial.press(field(0), key);
    let write = |text: &'static str| {
        move |trial: &mut Trial| {
            trial.write(0, text);
            trial.window.key(Named::Enter);
        }
    };

    assert_eq!(saved(toggle, "", key(Named::Space)), "k = false\n");
    assert_eq!(
        saved(toggle, "k = false\n", key(Named::Enter)),
        "k = true\n"
    );
    assert_eq!(saved(&choice, "", key(Named::ArrowDown)), "k = \"r\"\n");
    assert_eq!(
        saved(&choice, "k = \"r\"\n", key(Named::ArrowDown)),
        "k = \"g\"\n"
    );
    assert_eq!(saved(&choice, "k = \"r\"\n", key(Named::ArrowUp)), "");
    assert_eq!(saved("type = \"integer\"", "", write("40")), "k = 40\n");
    assert_eq!(saved("type = \"decimal\"", "", write("18")), "k = 18.0\n");
    assert_eq!(saved("type = \"text\"", "", write("a b")), "k = \"a b\"\n");
    assert_eq!(
        saved("type = \"file\"", "", write("~/a.png")),
        "k = \"~/a.png\"\n"
    );
    assert_eq!(
        saved("type = \"folder\"", "", write("/srv")),
        "k = \"/srv\"\n"
    );
    // The field of the other value is after the menu.
    let other = |trial: &mut Trial| {
        trial.focus(field(0));
        trial.tab();
        trial.window.write("mauve");
        trial.window.key(Named::Enter);
    };
    assert_eq!(saved(&custom, "", other), "k = \"mauve\"\n");

    let remove = |trial: &mut Trial| {
        trial.focus(row(0, 0));
        trial.tab();
        trial.tab();
        trial.window.key(Named::Enter);
    };
    assert_eq!(saved(&list, "", remove), "k = [\"g\"]\n");
    assert_eq!(saved(&list, "k = [\"g\"]\n", remove), "k = []\n");
    let add = |trial: &mut Trial| trial.press(row(0, 2), Named::Enter);
    assert_eq!(saved(&list, "", add), "k = [\"r\", \"g\", \"b\"]\n");
    let down = |trial: &mut Trial| trial.press(button(0, 0, 1), Named::Enter);
    assert_eq!(saved(&list, "", down), "k = [\"g\", \"r\"]\n");
    let up = |trial: &mut Trial| trial.press(button(0, 1, 0), Named::Enter);
    assert_eq!(saved(&list, "", up), "k = [\"g\", \"r\"]\n");
}

#[test]
fn the_buttons_of_a_number_change_it_by_one_step() {
    let control = "type = \"integer\"\ndefault = 50\nstep = 5\nmax = 60";
    assert_eq!(saved(control, "", |trial| trial.click("+")), "k = 55\n");
    assert_eq!(
        saved(control, "", |trial| trial.click("\u{2212}")),
        "k = 45\n"
    );
    let twice = |trial: &mut Trial| {
        trial.focus(field(0));
        trial.tab();
        trial.tab();
        // The last press does nothing, and the button keeps the focus.
        for _ in 0..3 {
            trial.window.key(Named::Enter);
        }
        trial.window.shift_tab();
        trial.window.key(Named::Enter);
    };
    assert_eq!(saved(control, "", twice), "k = 55\n");
}

#[test]
fn the_example_saves_what_the_document_says_and_the_rest_of_the_file_stays() {
    let before = "# Mine\n[panel]\nedge = \"left\" # stays\n\n[example]\n# Loud\nsounds = true\n\
                  other = 1\n";
    let mut trial = Trial::example(before);
    trial.press(field(EDGE), Named::ArrowDown);
    trial.window.key(Named::ArrowDown);
    trial.focus(row(MODULES, 0));
    trial.tab();
    trial.tab();
    trial.window.key(Named::Enter);
    trial.write(CHARS, "40");
    trial.tab();
    trial.write(HEIGHT, "44");
    trial.window.key(Named::Enter);
    let config = trial.config();
    assert!(config.starts_with(before), "{config}");
    let now: toml::Table = toml::from_str(&config).unwrap();
    let expected = "edge = \"bottom\"\nmodules = [\"tray\"]\nheight = 44.0\nsounds = true\n\
                    other = 1\ntitle = { max-chars = 40 }\n";
    let expected: toml::Table = toml::from_str(expected).unwrap();
    assert_eq!(now["example"], expected.into());
}

/// The window with one control and these settings, as it is drawn.
fn drawn(control: &str, config: &str) -> Vec<u8> {
    Trial::control(control, config).whole_page()
}

#[test]
fn each_control_is_drawn_with_the_value_in_the_file_or_the_default() {
    let choice = format!("type = \"choice\"\n{COLORS}");
    let list = format!("type = \"list\"\n{COLORS}");
    for (control, default, value) in [
        ("type = \"toggle\"", "false", "true"),
        (&*choice, "\"r\"", "\"b\""),
        (&format!("{choice}\ncustom = true"), "\"r\"", "\"mauve\""),
        (&list, "[\"r\"]", "[\"b\"]"),
        ("type = \"integer\"", "1", "2"),
        ("type = \"decimal\"", "1.5", "2.5"),
        ("type = \"text\"", "\"one\"", "\"two\""),
        ("type = \"file\"", "\"/one\"", "\"/two\""),
        ("type = \"folder\"", "\"/one\"", "\"/two\""),
    ] {
        let with = |default: &str| format!("{control}\ndefault = {default}");
        let unset = drawn(&with(default), "");
        let set = drawn(&with(default), &format!("[t]\nk = {value}\n"));
        assert!(unset != set, "{control}: the value is not drawn");
        let default = with(if value.contains("mauve") {
            "\"b\""
        } else {
            value
        });
        assert!(
            unset != drawn(&default, ""),
            "{control}: the default is not drawn"
        );
    }
    // Without a default, the page file says what "unset" means.
    for control in [
        &*choice,
        "type = \"integer\"",
        "type = \"text\"",
        "type = \"file\"",
    ] {
        let never = drawn(&format!("{control}\nunset-label = \"Never\""), "");
        assert!(
            never != drawn(control, ""),
            "{control}: the label is not drawn"
        );
    }
}

#[test]
fn text_is_saved_on_enter_or_when_the_field_is_left_and_not_at_each_letter() {
    let mut trial = Trial::example("");
    trial.write(LAUNCHER, "rofi");
    trial.redraw();
    assert_eq!(trial.config(), "");
    trial.window.key(Named::Enter);
    assert!(trial.config().contains("launcher = \"rofi\""));
    // The focus stays, so more can be typed.
    trial.window.write(" -x");
    assert!(!trial.config().contains("-x"));
    trial.tab();
    assert!(trial.config().contains("launcher = \"rofi -x\""));

    trial.write(LAUNCHER, "wofi");
    trial.window.send(Message::Open(0));
    assert!(trial.config().contains("launcher = \"wofi\""));
    trial.open(1);
    trial.write(LAUNCHER, "tofi");
    trial.window.send(Message::Close);
    assert!(trial.window.closed);
    assert!(trial.config().contains("launcher = \"tofi\""));
}

#[test]
fn a_press_elsewhere_leaves_the_field() {
    let mut trial = Trial::example("");
    trial.write(LAUNCHER, "rofi");
    let press = mouse::Event::ButtonPressed(mouse::Button::Left);
    trial.window.events(&[Event::Mouse(press)]);
    assert!(trial.config().contains("launcher = \"rofi\""));
}

#[test]
fn an_empty_field_makes_the_key_unset() {
    let before = "[example]\nlauncher = \"rofi\"\nicon = \"file:/a.svg\"\nheight = 3.0\n";
    let mut trial = Trial::example(before);
    trial.write(LAUNCHER, "");
    trial.tab();
    trial.write(HEIGHT, "");
    trial.tab();
    assert_eq!(trial.config(), "[example]\nicon = \"file:/a.svg\"\n");
    trial.focus(field(ICON));
    trial.tab();
    for _ in 0.."file:/a.svg".len() {
        trial.window.key(Named::Backspace);
    }
    trial.tab();
    assert_eq!(trial.config(), "[example]\n");
}

#[test]
fn text_that_does_not_fit_is_not_saved_and_stays_with_the_reason() {
    let mut trial = Trial::example("[example]\nsave-dir = \"/srv\"\n");
    let reason = "Not saved: a path starts with / or ~/";
    trial.write(FOLDER, "pictures");
    assert!(!trial.shows(reason));
    trial.tab();
    assert!(trial.shows(reason) && trial.shows("pictures"));
    trial.write(FOLDER, "/pictures");
    assert!(!trial.shows(reason));
    trial.window.key(Named::Enter);
    assert_eq!(trial.config(), "[example]\nsave-dir = \"/pictures\"\n");

    trial.write(CHARS, "-3");
    trial.tab();
    assert!(trial.shows("Not saved: the lowest value is 1"));
    // Nobody can correct it once the page is left.
    trial.window.send(Message::Open(0));
    trial.open(1);
    assert!(!trial.shows("Not saved: the lowest value is 1") && !trial.shows("-3"));
    assert_eq!(trial.config(), "[example]\nsave-dir = \"/pictures\"\n");
}

#[test]
fn a_value_that_does_not_fit_is_shown_and_kept_until_the_user_changes_it() {
    let before = "[example]\nedge = \"left\"\nheight = \"tall\"\nmodules = [\"cpu\", \"tray\", 3]\n\
                  sounds = \"loud\"\nsave-dir = \"pictures\"\nsound-delay = 9\n\
                  wallpaper = [\"/a\"]\ntitle.max-chars = 0\n";
    let mut trial = Trial::example(before);
    for shown in [
        "tall",
        "pictures",
        "0",
        "9",
        "cpu",
        "3",
        "Not one of the choices",
    ] {
        assert!(trial.shows(shown), "{shown} is not on the page");
    }
    for (value, reason) in [
        ("left", "it is not one of the choices"),
        ("tall", "a number belongs here, such as 1.5"),
        ("0", "the lowest value is 1"),
        ("loud", "true or false belongs here"),
        ("9", "the highest value is 5"),
        ("a list", "a path starts with / or ~/"),
        ("pictures", "a path starts with / or ~/"),
    ] {
        let note = format!(
            "The settings file has a value that does not fit, {value}: {reason}. It stays \
             there until you change it."
        );
        assert!(trial.shows(&note), "{note}");
    }
    // Through every stop, Enter in a field included, and away from the page.
    for control in [HEIGHT, CHARS, DELAY, WALLPAPER, FOLDER] {
        trial.press(field(control), Named::Enter);
        trial.tab();
    }
    trial.window.send(Message::Open(0));
    trial.open(1);
    assert_eq!(trial.config(), before);

    // One entry goes, and the others stay as they are.
    trial.focus(row(MODULES, 1));
    trial.tab();
    trial.tab();
    trial.window.key(Named::Enter);
    let after = before.replace("\"cpu\", \"tray\", 3", "\"cpu\", 3");
    assert_eq!(trial.config(), after);
    trial.click("Reset");
    assert_eq!(trial.config(), after.replace("edge = \"left\"\n", ""));
}

#[test]
fn text_that_is_typed_and_taken_back_is_no_change() {
    // The app would take "5" for another value.
    let before = "[example]\nlauncher = 5\n";
    let mut trial = Trial::example(before);
    trial.focus(field(LAUNCHER));
    trial.window.write("0");
    trial.window.key(Named::Backspace);
    trial.tab();
    assert!(trial.shows("5"));
    assert_eq!(trial.config(), before);
}

#[test]
fn a_field_with_a_wrong_value_shows_the_focus_in_its_ring() {
    let mut trial = Trial::control("type = \"integer\"", "[t]\nk = true\n");
    let theme = trial.window.app.theme.clone();
    let ground = theme.ground(CHROME);
    trial.focus(field(0));
    let place = trial.window.shown().control.unwrap();
    // On the ring, in the middle of the left side.
    let ring = |trial: &mut Trial| {
        let line = (place.y + place.height / 2.0) as usize * ROOM.width as usize;
        let at = (line + place.x.ceil() as usize) * 4;
        trial.window.pixels()[at..at + 3].to_vec()
    };
    let color = |color: midgard::theme::Color| color.into_iced().into_rgba8()[..3].to_vec();
    assert_eq!(ring(&mut trial), color(ground.interaction.focus));
    trial.tab();
    assert_eq!(ring(&mut trial), color(ground.status.danger));
}

#[test]
fn the_page_scrolls_to_a_control_that_gets_the_focus() {
    let mut trial = Trial::example("");
    trial.focus(field(FOLDER));
    let Shown { view, control, .. } = trial.window.shown();
    let control = control.expect("it has the focus");
    assert!(control.y >= view.y && control.y + control.height <= view.y + view.height);
}

#[test]
fn a_toggle_and_a_list_can_be_reset_and_the_focus_stays() {
    let before = "[example]\nsounds = false\nmodules = [\"volume\"]\n";
    let mut trial = Trial::example(before);
    // The button is before the toggle.
    trial.focus(field(SOUNDS));
    trial.window.shift_tab();
    trial.window.key(Named::Enter);
    assert_eq!(trial.config(), "[example]\nmodules = [\"volume\"]\n");
    // The toggle has the focus now.
    trial.window.key(Named::Space);
    assert_eq!(
        trial.config(),
        "[example]\nmodules = [\"volume\"]\nsounds = false\n"
    );
    trial.click("Reset");
    assert_eq!(trial.config(), "[example]\nsounds = false\n");
}

#[test]
fn the_focus_follows_an_entry_that_moves() {
    let config = "[example]\nmodules = [\"clock\", \"volume\", \"tray\"]\n";
    let mut trial = Trial::example(config);
    trial.press(button(MODULES, 2, 0), Named::Enter);
    trial.window.key(Named::Enter);
    let first = "[example]\nmodules = [\"tray\", \"clock\", \"volume\"]\n";
    assert_eq!(trial.config(), first);
    // It is first now, so one more press does nothing.
    trial.window.key(Named::Enter);
    assert_eq!(trial.config(), first);
}

#[test]
fn reset_on_a_list_gives_the_focus_to_its_first_row() {
    let mut trial = Trial::example("[example]\nmodules = [\"volume\"]\n");
    trial.focus(row(MODULES, 0));
    trial.window.shift_tab();
    trial.window.key(Named::Enter);
    // At once: the next key can come before the window is drawn again.
    assert!(trial.part(&row(MODULES, 0)).unwrap().1);
    assert_eq!(trial.config(), "[example]\n");
    trial.assert_focus_in(&row(MODULES, 0));

    // The button beside a value that does not fit is after the rows.
    let mut trial = Trial::example("[example]\nmodules = \"volume\"\n");
    trial.focus(note(MODULES));
    trial.assert_focus_in(&note(MODULES));
    trial.window.key(Named::Enter);
    assert_eq!(trial.config(), "[example]\n");
    trial.assert_focus_in(&row(MODULES, 0));
}

#[test]
fn reset_beside_a_wrong_value_gives_the_focus_to_the_control() {
    let config = "[example]\nedge = \"left\"\nheight = \"tall\"\nsounds = 1\nsave-dir = \"x\"\n";
    let mut trial = Trial::example(config);
    for control in [EDGE, HEIGHT, SOUNDS, FOLDER] {
        trial.press(note(control), Named::Enter);
        assert!(trial.part(&field(control)).unwrap().1);
        trial.assert_focus_in(&field(control));
    }
    assert_eq!(trial.config(), "[example]\n");
}

#[test]
fn an_entry_that_is_removed_gives_the_focus_to_the_row_in_its_place() {
    let config = "[example]\nmodules = [\"clock\", \"volume\", \"tray\", \"cpu\"]\n";
    let mut trial = Trial::example(config);
    let remove = |trial: &mut Trial, at| {
        trial.focus(row(MODULES, at));
        trial.tab();
        trial.tab();
        trial.window.key(Named::Enter);
    };
    // It is no choice, so nothing takes the place of the last row.
    remove(&mut trial, 3);
    trial.assert_focus_in(&row(MODULES, 2));
    // From here on, the choice can be added again.
    for at in [2, 1, 0] {
        remove(&mut trial, at);
        trial.assert_focus_in(&row(MODULES, at));
    }
    assert_eq!(trial.config(), "[example]\nmodules = []\n");
    trial.press(row(MODULES, 2), Named::Enter);
    trial.assert_focus_in(&row(MODULES, 0));
}

#[test]
fn a_button_that_can_do_no_more_keeps_the_focus() {
    let mut trial = Trial::control("type = \"integer\"\ndefault = 1\nmin = 0\nmax = 2", "");
    // The field, then the button for less, then the one for more.
    for (tabs, end) in [(2, "2"), (1, "0")] {
        trial.focus(field(0));
        for _ in 0..tabs {
            trial.tab();
        }
        let before = trial.window.shown().control;
        for _ in 0..3 {
            trial.window.key(Named::Enter);
            trial.assert_focus_in(&field(0));
            assert_eq!(trial.window.shown().control, before);
        }
        assert!(trial.shows(end));
    }

    let mut trial = Trial::example("");
    trial.press(button(MODULES, 1, 0), Named::Enter);
    trial.window.key(Named::Enter);
    trial.assert_focus_in(&button(MODULES, 0, 0));
    trial.press(button(MODULES, 0, 1), Named::Enter);
    trial.window.key(Named::Enter);
    trial.assert_focus_in(&button(MODULES, 1, 1));
}

#[test]
fn a_change_from_outside_that_takes_the_focused_button_away_keeps_the_focus() {
    // The button that resets a toggle.
    let mut trial = Trial::example("[example]\nsounds = false\n");
    trial.focus(field(SOUNDS));
    trial.window.shift_tab();
    trial.outside("[example]\n", |trial| !trial.shows("Reset"));
    trial.assert_focus_in(&field(SOUNDS));

    // The button beside a value that does not fit.
    let mut trial = Trial::example("[example]\nheight = \"tall\"\n");
    trial.focus(note(HEIGHT));
    trial.outside("[example]\nheight = 3.0\n", |trial| !trial.shows("Reset"));
    trial.assert_focus_in(&field(HEIGHT));

    // The last of more rows than there are choices.
    let config = "[example]\nmodules = [\"clock\", \"cpu\", \"disk\", \"net\"]\n";
    let mut trial = Trial::example(config);
    trial.focus(row(MODULES, 3));
    trial.outside("[example]\nmodules = []\n", |trial| !trial.shows("net"));
    trial.assert_focus_in(&row(MODULES, 0));
}

#[test]
fn a_change_from_outside_takes_no_focus_from_another_control_and_gives_none() {
    let mut trial = Trial::example("[example]\nsounds = false\n");
    trial.outside("[example]\n", |trial| !trial.shows("Reset"));
    assert!(trial.window.shown().control.is_none());

    trial.outside("[example]\nsounds = false\n", |trial| trial.shows("Reset"));
    trial.focus(field(SOUNDS));
    trial.window.shift_tab();
    trial.redraw();
    trial.window.send(Message::FocusSearch);
    trial.outside("[example]\n", |trial| !trial.shows("Reset"));
    trial.window.write("exam");
    assert_eq!(trial.window.app.search, "exam");
}

#[test]
fn a_message_that_is_closed_gives_the_focus_to_the_control_that_failed() {
    let mut trial = Trial::example("");
    // Not the first control, which the focus would go to anyway.
    trial.without_access(|trial| {
        trial.write(LAUNCHER, "wofi");
        trial.window.key(Named::Enter);
    });
    let short = "Not saved. The top of the page says why.";
    assert!(trial.shows(short));
    // The button that closes the message is before the first control.
    trial.focus(field(EDGE));
    trial.window.shift_tab();
    trial.redraw();
    assert_eq!(
        trial.part(&field(EDGE)).map(|(_, focus)| focus),
        Some(false)
    );
    trial.window.key(Named::Enter);
    assert!(!trial.shows(short));
    let mut ui = trial.ui();
    let message = ui.find(|target: Candidate<'_>| match target {
        Candidate::Text { content, .. } => content.contains("cannot save").then_some(()),
        _ => None,
    });
    assert!(message.is_err());
    drop(ui);
    trial.assert_focus_in(&field(LAUNCHER));
}

#[test]
fn a_message_that_another_program_ends_gives_the_focus_to_a_control() {
    let mut trial = Trial::example("[example\n");
    let shows = |trial: &Trial| {
        let mut ui = trial.ui();
        ui.find(|target: Candidate<'_>| match target {
            Candidate::Text { content, .. } => content.contains("cannot be read").then_some(()),
            _ => None,
        })
        .is_ok()
    };
    assert!(shows(&trial));
    trial.focus(field(EDGE));
    trial.window.shift_tab();
    trial.outside("[example]\n", |trial| !shows(trial));
    trial.assert_focus_in(&field(EDGE));
}

#[test]
fn what_is_wrong_at_a_control_comes_into_view() {
    // The last control, so the note is below the part of the page that is on the screen.
    let mut trial = Trial::example("");
    trial.focus(field(FOLDER));
    trial.tab();
    trial.window.key(Named::Enter);
    trial.assert_in_view(&note(FOLDER));
    trial.assert_focus_in(&field(FOLDER));

    let mut trial = Trial::example("");
    trial.write(FOLDER, "pictures");
    trial.window.key(Named::Enter);
    trial.assert_in_view(&note(FOLDER));
    trial.assert_focus_in(&field(FOLDER));

    let mut trial = Trial::example("");
    trial.without_access(|trial| {
        trial.write(FOLDER, "/pictures");
        trial.window.key(Named::Enter);
    });
    trial.assert_in_view(&note(FOLDER));
    trial.assert_focus_in(&field(FOLDER));
}

#[test]
fn a_key_brings_a_focused_control_back_that_the_pointer_scrolled_away() {
    let mut trial = Trial::example("");
    trial.focus(field(SOUNDS));
    trial.redraw();
    for offset in [0.0, 100_000.0] {
        trial.window.scroll(offset);
        trial.redraw();
        let control = trial.window.shown().control;
        let view = trial.window.shown().view;
        let control = control.expect("the focus stays while the control is out of view");
        assert!(
            control.y + control.height <= view.y || control.y >= view.y + view.height,
            "{control:?} is still in {view:?}"
        );
        // A key that the toggle answers.
        trial.window.key(Named::Space);
        trial.assert_focus_in(&field(SOUNDS));
    }
}

#[test]
fn browse_asks_for_a_file_with_the_extensions_or_for_a_folder() {
    let mut trial = Trial::example("");
    for (control, want) in [
        (WALLPAPER, "File([\"png\", \"jpg\", \"jpeg\", \"webp\"])"),
        (FOLDER, "Folder"),
    ] {
        trial.focus(field(control));
        trial.tab();
        trial.window.key(Named::Enter);
        // The picker of the tests answers with what it was asked for.
        assert!(
            trial.shows(&format!("The tests have no file picker for {want}")),
            "{want}"
        );
    }
}

#[test]
fn the_window_looks_for_page_files_when_it_starts() {
    let trial = Trial::before(&[(&format!("{USER}/example.toml"), example())], "");
    let theme = Arc::new(crate::testing::theme());
    let places = Places::in_dir(trial.dir.path());
    let (mut app, task) = App::start(theme, &trial.store, &places, Arc::new(|| ()));
    let built_in = app.pages.len();
    let mut actions = task::into_stream(task).expect("there is something to do");
    let late = loop {
        let action = block_on(actions.next()).expect("the page files are read");
        if let Action::Output(message @ Message::Late(_)) = action {
            break message;
        }
    };
    let _ = app.update(late);
    assert_eq!(app.pages.len(), built_in + 1);
    assert_eq!(app.pages[built_in].title(), "Example");
}

#[test]
fn a_change_from_outside_shows_on_the_open_page() {
    let mut trial = Trial::example("[example]\nlauncher = \"rofi\"\n");
    assert!(trial.shows("rofi"));
    let config = trial.dir.path().join("config.toml");
    fs::write(
        config,
        "[example]\nlauncher = \"wofi\"\ntitle.max-chars = 77\n",
    )
    .unwrap();
    trial.until("the new launcher", |trial| trial.shows("wofi"));
    assert!(trial.shows("77") && !trial.shows("rofi"));
}

#[test]
fn a_failed_save_is_a_message_and_the_control_goes_back() {
    let mut trial = Trial::example("[example]\nlauncher = \"rofi\"\n");
    // Nothing can be written beside the file, so it cannot be replaced.
    let access = |dir: &Path, mode| {
        fs::set_permissions(dir, Permissions::from_mode(mode)).unwrap();
    };
    access(trial.dir.path(), 0o500);
    trial.write(LAUNCHER, "wofi");
    trial.window.key(Named::Enter);
    access(trial.dir.path(), 0o700);
    assert!(trial.shows("rofi") && !trial.shows("wofi"));
    let config = trial.dir.path().join("config.toml");
    let error = format!(
        "The change was not saved: cannot save {}: Permission denied (os error 13)",
        config.display()
    );
    assert!(trial.shows(&error));
    // The message can be out of view, so the control says it too.
    let short = "Not saved. The top of the page says why.";
    assert!(trial.shows(short));
    trial.write(LAUNCHER, "wofi");
    trial.window.key(Named::Enter);
    assert!(!trial.shows(&error) && !trial.shows(short));
    trial.write(LAUNCHER, "rofi");
    trial.window.key(Named::Enter);
    assert_eq!(trial.config(), "[example]\nlauncher = \"rofi\"\n");
}

#[test]
fn every_control_is_a_stop_that_shows_its_focus_and_comes_into_view() {
    let config = "[example]\nheight = \"tall\"\nsounds = true\n";
    let mut trial = Trial::example(config);
    for _ in 0..OUTSIDE {
        trial.tab();
    }
    let mut stops = 0;
    // Far more than the page has, so that a focus that goes round ends the test.
    while stops < 100 {
        let before = trial.whole_page();
        trial.tab();
        let Shown { view, control, .. } = trial.window.shown();
        let Some(control) = control else { break };
        assert!(
            control.y >= view.y && control.y + control.height <= view.y + view.height,
            "stop {stops}: {control:?} is not in {view:?}"
        );
        let focused = trial.whole_page();
        assert!(focused != before, "stop {stops} shows no focus");
        stops += 1;
    }
    // A menu, a menu with a field, three numbers with two buttons, a misfit's reset, three
    // entries of a list, a toggle with its reset, a text and two paths with their buttons.
    // The modules are two entries with three buttons, and one that can be added.
    assert_eq!(stops, 1 + 2 + 4 * 3 + 1 + 7 + 2 + 1 + 4);
    assert_eq!(trial.config(), config);
}

#[test]
fn long_words_of_a_page_file_stay_inside_the_narrowest_window() {
    let long = "Unbroken".repeat(40);
    let control = format!(
        "type = \"list\"\ndefault = []\nhelp = \"{long}h\"\n\
         choices = [{{ value = \"a\", label = \"{long}c\" }}]"
    );
    let page = small(&format!("{long}t"), &control).replace("The setting", &format!("{long}l"));
    let page = page.replace("[[section]]", &format!("[[section]]\ntitle = \"{long}s\""));
    let mut trial = Trial::new(&[(&format!("{SYSTEM}/small.toml"), &page)], "");
    trial.open(1);
    let title = trial.window.app.pages[1].title().to_owned();
    assert!(title.chars().count() < 210 && title.ends_with('…'));
    let narrow = window_settings().min_size.unwrap();
    let size = Size::new(narrow.width, 4000.0);
    let view = trial.window.app.view();
    let mut ui = Simulator::with_size(iced::Settings::default(), size, view);
    // The heading is on several lines, and the entry of the page list on one.
    let heading = ui.find(|target: Candidate<'_>| match target {
        Candidate::Text {
            content, bounds, ..
        } if content == title && bounds.height > 100.0 => Some(bounds),
        _ => None,
    });
    let heading = heading.expect("the whole title is on the page");
    assert!(heading.x + heading.width <= size.width, "{heading:?}");
    for text in ["h", "l", "s", "c"].map(|end| format!("{long}{end}")) {
        let place = ui.find(&*text).expect("the text is on the page").bounds();
        assert!(place.x + place.width <= size.width, "{place:?}");
        assert!(place.height > 100.0, "it is cut off: {place:?}");
    }
}

#[test]
fn a_menu_draws_nothing_of_a_long_label_outside_itself() {
    // They differ only far below the menu.
    let [one, two] = ["one", "two"].map(|end| {
        let label = format!("{}{end}", "word ".repeat(100));
        let choices = format!("choices = [{{ value = \"a\", label = \"{label}\" }}]");
        drawn(&format!("type = \"choice\"\n{choices}"), "[t]\nk = \"a\"\n")
    });
    assert!(one == two);
}

/// The largest file that loads, with as many controls or choices as fit, is still drawn in
/// a moment. The limit is for a debug build on a busy computer.
#[test]
fn the_largest_page_file_does_not_freeze_the_window() {
    let top = "schema = 1\ntitle = \"Large\"\ntable = \"t\"\n[[section]]\n";
    let mut controls = top.to_owned();
    for number in 0.. {
        let next =
            format!("[[section.control]]\ntype=\"integer\"\nkey=\"k{number}\"\nlabel=\"L\"\n");
        if controls.len() + next.len() > ivaldi::page::MAX_SIZE {
            break;
        }
        controls.push_str(&next);
    }
    let choices = |kind: &str| {
        let mut file = format!(
            "{top}[[section.control]]\ntype=\"{kind}\"\nkey=\"k\"\nlabel=\"L\"\n\
             default={}\nchoices=[",
            if kind == "list" { "[]" } else { "\"0\"" }
        );
        for number in 0..4000 {
            file.push_str(&format!("{{value=\"{number}\",label=\"{number}\"}},"));
        }
        file + "]\n"
    };
    let words = "word ".repeat(12_000);
    let long = small(&words, "type = \"text\"").replace("The setting", &words);
    for file in [controls, choices("choice"), choices("list"), long] {
        assert!(file.len() <= ivaldi::page::MAX_SIZE);
        let start = Instant::now();
        let mut trial = Trial::new(&[(&format!("{SYSTEM}/large.toml"), &file)], "");
        assert_eq!(trial.window.listed().len(), 2);
        trial.open(1);
        trial.tab();
        println!("first: {:?}", start.elapsed());
        let start = Instant::now();
        trial.tab();
        println!("again: {:?}", start.elapsed());
        assert!(start.elapsed() < LIMIT);
    }
}

/// A page that is much taller than the window, whose last control is `last`.
fn tall(title: &str, table: &str, last: &str) -> String {
    let mut page = format!("schema = 1\ntitle = \"{title}\"\ntable = \"{table}\"\n[[section]]\n");
    for key in 0..12 {
        page.push_str(&format!(
            "[[section.control]]\nkey = \"k{key}\"\nlabel = \"Setting {key}\"\ntype = \"text\"\n"
        ));
    }
    page.push_str(&format!(
        "[[section.control]]\nkey = \"last\"\nlabel = \"The last one\"\n{last}\n"
    ));
    page
}

#[test]
fn a_save_that_fails_on_a_page_that_was_left_does_not_scroll_the_open_page() {
    let first = tall("First", "one", "type = \"toggle\"\ndefault = false");
    let second = tall("Second", "two", "type = \"toggle\"\ndefault = false");
    let mut trial = Trial::new(
        &[
            (&format!("{SYSTEM}/a.toml"), &first),
            (&format!("{SYSTEM}/b.toml"), &second),
        ],
        "[one]\nlast = true\n[two]\nlast = \"yes\"\n",
    );
    trial.open(1);
    let mut ui = trial.ui();
    ui.click("Reset").expect("the toggle can be reset");
    let sent: Vec<_> = ui.into_messages().collect();
    let mut save = None;
    trial.without_access(|trial| {
        // The save runs now, and its answer waits until the other page is open.
        save = Some(
            sent.into_iter()
                .map(|message| trial.window.app.update(message))
                .collect::<Vec<_>>(),
        );
    });
    trial.open(2);
    trial.redraw();
    let top = trial.window.shown().offset;
    for task in save.expect("the change was made") {
        trial.window.run(task);
    }
    trial.redraw();
    assert_eq!(trial.window.shown().offset, top);
}
