use std::fs::{self, Permissions};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;
use std::time::{Duration, Instant};

use iced::advanced::subscription::into_recipes;
use iced::advanced::widget::Id;
use iced::advanced::widget::Operation;
use iced::advanced::widget::operation::Focusable;
use iced::advanced::widget::operation::Outcome;
use iced::advanced::widget::operation::focusable::focus_next;
use iced::advanced::{clipboard, renderer, renderer::Headless};
use iced::futures::executor::block_on;
use iced::futures::{StreamExt, stream};
use iced::keyboard::key::Named;
use iced::{Event as Input, Font, Pixels, Rectangle, Size, mouse, window};
use iced_test::runtime::user_interface::{Cache, UserInterface};
use iced_test::runtime::{Action, task};
use iced_test::simulator;
use midgard::theme::SIZES;
use tempfile::TempDir;

use super::*;

mod colors;
mod editor;
mod motion;
mod shapes;
mod types;

/// Far longer than any step takes, so that only a step that never comes reaches it.
const LIMIT: Duration = Duration::from_secs(20);

const MINE: &str = "schema = 2\nid = \"mine\"\nextends = \"index\"\nname = \"My theme\"\n";

/// The page without a window, on a settings folder of its own.
struct Open {
    page: Appearance,
    dir: Folder,
    store: Store,
    /// The modes that would have gone to the desktop's color scheme.
    modes: Receiver<Preference<Mode>>,
    messages: Receiver<Message>,
    out: Sender<Message>,
}

/// A settings folder, and its removal when the test made it.
struct Folder {
    path: PathBuf,
    _made: Option<TempDir>,
}

impl Folder {
    fn path(&self) -> &Path {
        &self.path
    }
}

impl Open {
    fn new(files: &[(&str, &str)]) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().to_owned();
        let _made = Some(dir);
        Self::over(Folder { path, _made }, files)
    }

    fn over(dir: Folder, files: &[(&str, &str)]) -> Self {
        fs::create_dir_all(dir.path().join("themes")).unwrap();
        for (name, text) in files {
            let file = dir.path().join(name);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, text).unwrap();
        }
        let (told, modes) = channel();
        let store = Store::in_dir_with_color_scheme(dir.path(), move |choice| {
            let _ = told.send(choice.mode);
        });
        let page = Appearance::new(&store);
        let (out, messages) = channel();
        for recipe in into_recipes(page.subscription()) {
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
        let mut open = Self {
            page,
            dir,
            store,
            modes,
            messages,
            out,
        };
        open.until("loaded", |page| {
            page.selection.value().is_some() && page.themes.value().is_some()
        });
        open
    }

    fn update(&mut self, message: Message) {
        let Some(mut actions) = task::into_stream(self.page.update(message)) else {
            return;
        };
        let out = self.out.clone();
        thread::spawn(move || {
            while let Some(action) = block_on(actions.next()) {
                if let Action::Output(message) = action {
                    let _ = out.send(message);
                }
            }
        });
    }

    fn until(&mut self, what: &str, done: impl Fn(&Appearance) -> bool) {
        let end = Instant::now() + LIMIT;
        while !done(&self.page) {
            let left = end.saturating_duration_since(Instant::now());
            let message = self
                .messages
                .recv_timeout(left)
                .unwrap_or_else(|_| panic!("never: {what}"));
            self.update(message);
        }
    }

    /// Waits for the saves that were asked for, and takes their answers in.
    fn until_saved(&mut self, done: impl Fn(&Appearance) -> bool) {
        assert!(self.store.finish(LIMIT));
        self.until("saved", done);
    }

    fn shows(&self, text: &str) -> bool {
        let theme = Theme::classic(Mode::Dark);
        simulator::simulator(self.page.view(&theme))
            .find(text)
            .is_ok()
    }

    /// Where `text` is on a page of this size.
    #[track_caller]
    fn place(&self, theme: &Theme, size: Size, text: &str) -> Rectangle {
        let view = self.page.view(theme);
        let mut ui = simulator::Simulator::with_size(iced::Settings::default(), size, view);
        ui.find(text)
            .unwrap_or_else(|_| panic!("{text} is not on the page"))
            .bounds()
    }

    /// Where the Tab stop `stop` of the page is, from 1.
    fn stop(&self, stop: usize) -> Rectangle {
        let theme = Theme::classic(Mode::Dark);
        let mut renderer = software();
        let mut ui = UserInterface::build(
            self.page.view(&theme),
            ROOM,
            Cache::default(),
            &mut renderer,
        );
        focus(&mut ui, &renderer, stop);
        let mut find = Focused(None);
        ui.operate(&renderer, &mut find);
        find.0.expect("a stop has the focus")
    }

    /// Clicks on `text` and gives the messages of that to the page. Returns how many.
    #[track_caller]
    fn click(&mut self, text: &str) -> usize {
        let theme = Theme::classic(Mode::Dark);
        let mut ui = simulator::simulator(self.page.view(&theme));
        ui.click(text)
            .unwrap_or_else(|_| panic!("{text} is not on the page"));
        let messages: Vec<_> = ui.into_messages().collect();
        let count = messages.len();
        for message in messages {
            self.update(message);
        }
        count
    }

    /// The messages of pressing `key` at the Tab stop `stop` of the page, from 1.
    fn press(&self, stop: usize, key: Named) -> Vec<Message> {
        let theme = Theme::classic(Mode::Dark);
        let mut renderer = software();
        let mut ui = UserInterface::build(
            self.page.view(&theme),
            ROOM,
            Cache::default(),
            &mut renderer,
        );
        focus(&mut ui, &renderer, stop);
        let mut messages = Vec::new();
        let events: Vec<_> = simulator::tap_key(key, None).collect();
        let _ = ui.update(
            &events,
            mouse::Cursor::Unavailable,
            &mut renderer,
            &mut clipboard::Null,
            &mut messages,
        );
        messages
    }

    fn file(&self) -> String {
        fs::read_to_string(self.dir.path().join("theme.toml")).unwrap_or_default()
    }

    fn choice(&self) -> &Selection {
        self.page.selection.value().unwrap()
    }

    fn reason(&self, id: &str) -> String {
        let themes = self.page.themes.value().unwrap();
        let theme = themes.iter().find(|theme| theme.id == id).unwrap();
        theme.looks.as_ref().unwrap_err().to_string()
    }
}

/// Room for the whole page.
const ROOM: Size = Size::new(800.0, 800.0);

fn software() -> iced::Renderer {
    block_on(<iced::Renderer as Headless>::new(
        Font::with_name("Fira Sans"),
        Pixels(16.0),
        Some("tiny-skia"),
    ))
    .expect("the software renderer needs no display")
}

/// Presses Tab `stops` times.
fn focus(
    ui: &mut UserInterface<'_, Message, iced::Theme, iced::Renderer>,
    renderer: &iced::Renderer,
    stops: usize,
) {
    for _ in 0..stops {
        // It counts the stops first, and then gives the focus: two operations.
        let mut next: Option<Box<dyn Operation>> = Some(Box::new(focus_next()));
        while let Some(mut operation) = next.take() {
            ui.operate(renderer, operation.as_mut());
            if let Outcome::Chain(chained) = operation.finish() {
                next = Some(chained);
            }
        }
    }
}

/// Finds the control that has the focus.
struct Focused(Option<Rectangle>);

impl Operation for Focused {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
        operate(self);
    }

    fn focusable(&mut self, _id: Option<&Id>, bounds: Rectangle, state: &mut dyn Focusable) {
        if state.is_focused() {
            self.0 = Some(bounds);
        }
    }
}

/// A theme with a window color and an accent that nothing else has.
fn colored(id: &str, base: &str, active: &str) -> String {
    format!(
        "schema = 2\nid = \"{id}\"\nextends = \"index\"\nname = \"{id} colors\"\n\
         [grounds.light.surface]\nbase = \"{base}\"\n\
         [grounds.light.interaction]\nactive = \"{active}\"\n"
    )
}

#[test]
fn each_preview_is_drawn_in_the_colors_of_its_theme() {
    const RED: [[u8; 3]; 2] = [[0xF0, 0xC0, 0xC1], [0xA0, 0x10, 0x11]];
    const BLUE: [[u8; 3]; 2] = [[0xC2, 0xC3, 0xF4], [0x12, 0x13, 0xA4]];
    let open = Open::new(&[
        ("themes/red.toml", &colored("red", "#F0C0C1", "#A01011")),
        ("themes/blue.toml", &colored("blue", "#C2C3F4", "#1213A4")),
    ]);
    // The window is in neither of them.
    let theme = Theme::index(Mode::Light);

    let mut renderer = software();
    let mut ui = UserInterface::build(
        open.page.view(&theme),
        ROOM,
        Cache::default(),
        &mut renderer,
    );
    let redraw = Input::Window(window::Event::RedrawRequested(Instant::now()));
    let cursor = mouse::Cursor::Unavailable;
    let mut messages = Vec::new();
    let _ = ui.update(
        &[redraw],
        cursor,
        &mut renderer,
        &mut clipboard::Null,
        &mut messages,
    );
    let look = midgard::to_iced_theme(&theme, Chrome::Window);
    ui.draw(&mut renderer, &look, &renderer::Style::default(), cursor);
    let size = Size::new(ROOM.width as u32, ROOM.height as u32);
    let pixels = renderer.screenshot(size, 1.0, iced::Color::TRANSPARENT);

    // The preview is on the lines of the name, left of it.
    for (name, own, other) in [("red colors", RED, BLUE), ("blue colors", BLUE, RED)] {
        let words = open.place(&theme, ROOM, name);
        let (left, top) = (words.x as usize, words.y as usize);
        let found: Vec<&[u8]> = (top..top + words.height as usize)
            .flat_map(|y| {
                let line = y * size.width as usize;
                pixels[line * 4..(line + left) * 4].chunks(4)
            })
            .map(|pixel| &pixel[..3])
            .collect();
        for color in own {
            assert!(found.contains(&&color[..]), "{name}: {color:?} is missing");
        }
        for color in other {
            assert!(!found.contains(&&color[..]), "{name}: has {color:?}");
        }
    }
}

const CHOSEN: &str = "Chosen theme, which cannot be used";

#[test]
fn a_chosen_theme_that_cannot_be_used_says_that_it_is_chosen() {
    let broken = [
        ("themes/broken.toml", "schema = [\n"),
        ("themes/worse.toml", "schema = [\n"),
    ];
    let theme = Theme::classic(Mode::Dark);
    for chosen in ["broken", "gone"] {
        let choice = format!("theme = \"{chosen}\"\n");
        let open = Open::new(&[broken[0], broken[1], ("theme.toml", &choice)]);
        let mark = open.place(&theme, ROOM, CHOSEN);
        let name = open.place(&theme, ROOM, chosen);
        assert!(mark.y > name.y, "{chosen}: the mark is under its entry");
        if chosen == "broken" {
            let next = open.place(&theme, ROOM, "Classic");
            assert!(mark.y < next.y, "the mark is not on another entry");
        }
    }
    let open = Open::new(&broken);
    assert!(!open.shows(CHOSEN));
}

#[test]
fn every_entry_is_a_stop_and_an_unusable_one_cannot_be_chosen() {
    let open = Open::new(&[
        ("themes/broken.toml", "schema = [\n"),
        ("theme.toml", "theme = \"gone\"\n"),
    ]);
    let theme = Theme::classic(Mode::Dark);
    // After the mode and the motion: broken, classic, index and the missing one.
    for (stop, reason) in [
        (3, open.reason("broken")),
        (6, "no theme with id `gone` was found".to_owned()),
    ] {
        let reason = open.place(&theme, ROOM, &reason);
        let control = open.stop(stop);
        assert!(
            control.contains(reason.center()),
            "stop {stop} at {control:?} does not show {reason:?}"
        );
        for key in [Named::Enter, Named::Space] {
            assert!(open.press(stop, key).is_empty());
        }
    }
}

#[test]
fn long_names_without_spaces_wrap_in_the_narrowest_window() {
    let long = "Unbroken".repeat(12);
    let named = MINE.replace("My theme", &long);
    let broken = format!("themes/{}.toml", "stem".repeat(24));
    let open = Open::new(&[("themes/mine.toml", &named), (&broken, "schema = [\n")]);
    let theme = Theme::classic(Mode::Dark);
    // The page at the narrowest: the pane, less the scroll bar.
    let width = SIZES.pane_min_width - SIZES.progress_girth - SIZES.gap_tight;
    let size = Size::new(width, 1600.0);
    let line = open.place(&theme, size, "Classic").height;
    for text in [long, "stem".repeat(24)] {
        let place = open.place(&theme, size, &text);
        assert!(
            place.height > 1.5 * line,
            "{text} is on one line: {place:?}"
        );
        assert!(
            place.x + place.width <= width,
            "{text} is cut off: {place:?}"
        );
    }
}

#[test]
fn every_installed_theme_is_listed_and_a_broken_one_cannot_be_chosen() {
    let mut open = Open::new(&[
        ("themes/mine.toml", MINE),
        ("themes/broken.toml", "schema = [\n"),
    ]);
    for shown in ["Index", "Classic", "My theme", "mine", "broken"] {
        assert!(open.shows(shown), "{shown} is not on the page");
    }
    let reason = open.reason("broken");
    assert!(open.shows(&reason), "{reason} is not on the page");
    assert_eq!(open.click("broken"), 0);
    assert_eq!(open.click(&reason), 0);
}

#[test]
fn a_chosen_theme_that_is_not_installed_is_listed_with_the_reason() {
    let open = Open::new(&[("theme.toml", "theme = \"gone\"\n")]);
    assert!(open.shows("gone"));
    assert!(open.shows("no theme with id `gone` was found"));
}

#[test]
fn a_chosen_theme_is_saved_at_once() {
    let mut open = Open::new(&[("theme.toml", "# mine\n"), ("themes/mine.toml", MINE)]);
    assert_eq!(open.click("My theme"), 1);
    assert_eq!(open.choice().theme, "mine");
    open.until_saved(|page| page.selection.error().is_none());
    assert!(open.file().contains("theme = \"mine\""), "{}", open.file());
    assert!(open.file().contains("# mine"), "{}", open.file());
    assert_eq!(open.modes.try_iter().count(), 0);
}

#[test]
fn the_mode_and_reduced_motion_are_saved_at_once() {
    let mut open = Open::new(&[]);
    assert_eq!(open.click("Dark"), 1);
    assert_eq!(open.choice().mode, Preference::Fixed(Mode::Dark));
    assert_eq!(open.click("Off"), 1);
    assert_eq!(open.choice().reduce_motion, Preference::Fixed(false));
    assert!(open.store.finish(LIMIT));
    assert!(open.file().contains("mode = \"dark\""), "{}", open.file());
    assert!(
        open.file().contains("reduce_motion = \"off\""),
        "{}",
        open.file()
    );
    let modes: Vec<_> = open.modes.try_iter().collect();
    assert_eq!(modes, [Preference::Fixed(Mode::Dark)]);
}

#[test]
fn choosing_what_is_chosen_already_saves_nothing() {
    let mut open = Open::new(&[]);
    assert_eq!(open.click("Index"), 1);
    // The first "Automatic" is the mode's.
    assert_eq!(open.click("Automatic"), 1);
    assert!(open.store.finish(LIMIT));
    assert_eq!(open.file(), "");
}

#[test]
fn every_choice_can_be_made_with_the_keyboard() {
    let open = Open::new(&[]);
    assert!(matches!(
        open.press(1, Named::ArrowRight)[..],
        [Message::Mode(Preference::Fixed(Mode::Light))]
    ));
    assert!(open.press(1, Named::ArrowLeft).is_empty());
    assert!(matches!(
        open.press(2, Named::ArrowRight)[..],
        [Message::Motion(Preference::Fixed(true))]
    ));
    // The themes: classic, then index.
    for key in [Named::Enter, Named::Space] {
        assert!(matches!(&open.press(3, key)[..], [Message::Theme(id)] if id == "classic"));
        assert!(matches!(&open.press(4, key)[..], [Message::Theme(id)] if id == "index"));
    }
}

#[test]
fn a_change_from_outside_shows_on_the_page() {
    let mut open = Open::new(&[]);
    assert!(!open.shows("My theme"));
    fs::write(open.dir.path().join("themes/mine.toml"), MINE).unwrap();
    open.until("the new theme", |page| {
        page.themes.value().unwrap().len() == 3
    });
    assert!(open.shows("My theme"));

    let text = "theme = \"mine\"\nmode = \"light\"\nreduce_motion = \"on\"\n";
    fs::write(open.dir.path().join("theme.toml"), text).unwrap();
    open.until("the new choice", |page| {
        page.selection.value().unwrap().theme == "mine"
    });
    assert_eq!(open.choice().mode, Preference::Fixed(Mode::Light));
    assert_eq!(open.choice().reduce_motion, Preference::Fixed(true));
}

#[test]
fn a_failed_save_is_a_message_and_the_page_goes_back() {
    let mut open = Open::new(&[("theme.toml", "mode = \"light\"\n")]);
    // Nothing can be written beside the file, so it cannot be replaced.
    let folder = |mode| {
        fs::set_permissions(open.dir.path(), Permissions::from_mode(mode)).unwrap();
    };
    folder(0o500);
    assert_eq!(open.click("Dark"), 1);
    assert_eq!(open.choice().mode, Preference::Fixed(Mode::Dark));
    open.until_saved(|page| page.selection.error().is_some());
    fs::set_permissions(open.dir.path(), Permissions::from_mode(0o700)).unwrap();

    assert_eq!(open.choice().mode, Preference::Fixed(Mode::Light));
    assert_eq!(open.modes.try_iter().count(), 0);
    let error = open.page.selection.error().unwrap().to_string();
    assert!(error.starts_with("The change was not saved: "), "{error}");
    assert!(open.shows(&error));
    open.update(Message::Dismiss);
    assert!(!open.shows(&error));
}
