use std::cell::RefCell;
use std::rc::Rc;
use std::thread;
use std::time::{Duration, Instant};

use iced::advanced::{clipboard, subscription};
use iced::futures::channel::oneshot;
use iced::futures::executor::block_on;
use iced::futures::{StreamExt, stream};
use iced::widget::button;
use iced::{Event, Font, Pixels, mouse};
use iced_test::core::renderer::{Headless, Style};
use iced_test::runtime::user_interface::{Cache, UserInterface};
use iced_test::runtime::{Action, task, window as window_task};
use iced_test::simulator;
use midgard::theme::Mode;

use super::*;
use crate::pages::{Page, entry};

/// Small, because the software renderer is slow in a debug build.
const ROOM: Size = Size::new(480.0, 320.0);

/// What the test pages were told, in order.
type Log = Rc<RefCell<Vec<String>>>;

/// A page with a button that sends the page's name.
struct TestPage {
    title: &'static str,
    keywords: &'static [&'static str],
    log: Log,
}

impl Page for TestPage {
    type Message = &'static str;

    fn title(&self) -> &str {
        self.title
    }

    fn keywords(&self) -> Vec<&str> {
        self.keywords.to_vec()
    }

    fn opened(&mut self) -> Task<Self::Message> {
        self.log.borrow_mut().push(format!("{} opened", self.title));
        Task::done("loaded")
    }

    fn update(&mut self, message: Self::Message) -> Task<Self::Message> {
        self.log
            .borrow_mut()
            .push(format!("{} got {message}", self.title));
        Task::none()
    }

    fn view<'a>(&'a self, theme: &'a Theme) -> Element<'a, Self::Message> {
        let press = button("Press").on_press("press");
        focusable(theme, CHROME, "press", press)
    }
}

/// Makes the task that a [`LeavingPage`] returns when it is left.
type Last = fn() -> Task<&'static str>;

/// A page that has work to finish when it is left.
struct LeavingPage {
    title: &'static str,
    log: Log,
    last: Last,
}

impl Page for LeavingPage {
    type Message = &'static str;

    fn title(&self) -> &str {
        self.title
    }

    fn left(&mut self) -> Task<Self::Message> {
        self.log.borrow_mut().push(format!("{} left", self.title));
        (self.last)()
    }

    fn update(&mut self, message: Self::Message) -> Task<Self::Message> {
        self.log
            .borrow_mut()
            .push(format!("{} got {message}", self.title));
        Task::none()
    }

    fn view<'a>(&'a self, theme: &'a Theme) -> Element<'a, Self::Message> {
        let press = button("Press").on_press("press");
        focusable(theme, CHROME, "press", press)
    }
}

/// A save that takes a moment, so that a window that does not wait for it closes first.
fn slow_save() -> Task<&'static str> {
    Task::future(async {
        let (done, wait) = oneshot::channel();
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(50));
            let _ = done.send(());
        });
        let _ = wait.await;
        "saved"
    })
}

fn quick_save() -> Task<&'static str> {
    Task::done("saved")
}

fn hanging_save() -> Task<&'static str> {
    Task::future(std::future::pending())
}

/// The window without a display. It runs widget operations and messages, and keeps the
/// window actions in `window_actions`.
struct Harness {
    app: App,
    log: Log,
    cache: Cache,
    renderer: iced::Renderer,
    window_actions: usize,
    window: window::Id,
    closed: bool,
}

impl Harness {
    fn new() -> Self {
        let log = Log::default();
        let page = |title, keywords| {
            entry(TestPage {
                title,
                keywords,
                log: log.clone(),
            })
        };
        let pages = vec![
            page("Appearance", &["Theme", "dark mode"][..]),
            page("Wallpaper", &["background image"]),
            page("Größe", &[]),
        ];
        Self::with_pages(Theme::default(), pages, log.clone())
    }

    fn with_pages(theme: Theme, pages: Vec<Entry>, log: Log) -> Self {
        let renderer = block_on(<iced::Renderer as Headless>::new(
            Font::with_name("Fira Sans"),
            Pixels(16.0),
            Some("tiny-skia"),
        ))
        .expect("the software renderer needs no display");
        let (app, opened) = App::new(Arc::new(theme), pages);
        let mut harness = Self {
            app,
            log,
            cache: Cache::default(),
            renderer,
            window_actions: 0,
            window: window::Id::unique(),
            closed: false,
        };
        harness.run(opened);
        harness
    }

    fn with_ui<T>(
        &mut self,
        f: impl FnOnce(
            &mut UserInterface<'_, Message, iced::Theme, iced::Renderer>,
            &mut iced::Renderer,
        ) -> T,
    ) -> T {
        let cache = std::mem::take(&mut self.cache);
        let mut ui = UserInterface::build(self.app.view(), ROOM, cache, &mut self.renderer);
        let out = f(&mut ui, &mut self.renderer);
        self.cache = ui.into_cache();
        out
    }

    fn send(&mut self, message: Message) {
        let task = self.app.update(message);
        self.run(task);
    }

    fn run(&mut self, task: Task<Message>) {
        let Some(mut actions) = task::into_stream(task) else {
            return;
        };
        // Nothing runs after the window is closed, as in the program.
        while !self.closed {
            let Some(action) = block_on(actions.next()) else {
                break;
            };
            match action {
                Action::Output(message) => self.send(message),
                Action::Widget(operation) => self.with_ui(|ui, renderer| {
                    let mut next = Some(operation);
                    while let Some(mut current) = next.take() {
                        ui.operate(renderer, current.as_mut());
                        if let iced::advanced::widget::operation::Outcome::Chain(chained) =
                            current.finish()
                        {
                            next = Some(chained);
                        }
                    }
                }),
                Action::Window(window_task::Action::GetLatest(reply)) => {
                    let _ = reply.send(Some(self.window));
                }
                Action::Window(window_task::Action::Close(id)) => {
                    assert_eq!(id, self.window);
                    self.window_actions += 1;
                    self.log.borrow_mut().push("closed".to_owned());
                    self.closed = true;
                }
                Action::Window(_) => self.window_actions += 1,
                _ => {}
            }
        }
    }

    /// Hands events to the widgets, then to the shortcuts where no widget took them.
    fn events(&mut self, events: &[Event]) {
        let mut messages = Vec::new();
        let cursor = mouse::Cursor::Unavailable;
        let (_, statuses) = self.with_ui(|ui, renderer| {
            ui.update(
                events,
                cursor,
                renderer,
                &mut clipboard::Null,
                &mut messages,
            )
        });
        for (event, status) in events.iter().zip(statuses) {
            if let (Event::Keyboard(event), iced::event::Status::Ignored) = (event, status) {
                messages.extend(shortcut(event.clone()));
            }
        }
        for message in messages {
            self.send(message);
        }
    }

    fn key(&mut self, key: Named) {
        self.events(&simulator::tap_key(key, None).collect::<Vec<_>>());
    }

    fn key_with(&mut self, key: Key, modifiers: Modifiers) {
        let mut event = simulator::press_key(key, None);
        if let Event::Keyboard(keyboard::Event::KeyPressed { modifiers: m, .. }) = &mut event {
            *m = modifiers;
        }
        self.events(&[
            Event::Keyboard(keyboard::Event::ModifiersChanged(modifiers)),
            event,
            Event::Keyboard(keyboard::Event::ModifiersChanged(Modifiers::default())),
        ]);
    }

    fn write(&mut self, text: &str) {
        for c in text.chars() {
            self.events(&simulator::typewrite(&c.to_string()).collect::<Vec<_>>());
        }
    }

    fn pixels(&mut self) -> Vec<u8> {
        let theme = midgard::to_iced_theme(&self.app.theme, CHROME);
        let cursor = mouse::Cursor::Unavailable;
        self.with_ui(|ui, renderer| {
            // Widgets take their look for the frame from this event.
            let redraw = Event::Window(window::Event::RedrawRequested(Instant::now()));
            let mut messages = Vec::new();
            let _ = ui.update(
                &[redraw],
                cursor,
                renderer,
                &mut clipboard::Null,
                &mut messages,
            );
            ui.draw(renderer, &theme, &Style::default(), cursor);
            renderer.screenshot(
                Size::new(ROOM.width as u32, ROOM.height as u32),
                1.0,
                iced::Color::TRANSPARENT,
            )
        })
    }

    /// A window with two pages that have work to finish. The first one is open.
    fn leaving(last: Last) -> Self {
        Self::leaving_each(last, last)
    }

    fn leaving_each(first: Last, second: Last) -> Self {
        let log = Log::default();
        let page = |title, last| {
            entry(LeavingPage {
                title,
                log: log.clone(),
                last,
            })
        };
        let pages = vec![page("Displays", first), page("Sound", second)];
        Self::with_pages(Theme::default(), pages, log.clone())
    }

    fn listed(&self) -> Vec<&str> {
        self.app
            .found()
            .iter()
            .map(|&index| self.app.pages[index].title())
            .collect()
    }

    fn log(&self) -> Vec<String> {
        self.log.take()
    }
}

fn found(search: &str) -> Vec<String> {
    let mut harness = Harness::new();
    harness.send(Message::Search(search.to_owned()));
    harness.listed().into_iter().map(str::to_owned).collect()
}

const ALL: [&str; 3] = ["Appearance", "Wallpaper", "Größe"];

#[test]
fn an_empty_search_shows_every_page() {
    assert_eq!(found(""), ALL);
    assert_eq!(found("   "), ALL);
}

#[test]
fn a_search_finds_part_of_a_title_or_keyword_in_any_case() {
    assert_eq!(found("wall"), ["Wallpaper"]);
    assert_eq!(found("PAPER"), ["Wallpaper"]);
    assert_eq!(found("theme"), ["Appearance"]);
    assert_eq!(found("IMAGE"), ["Wallpaper"]);
    assert_eq!(found("GRÖ"), ["Größe"]);
}

#[test]
fn a_search_with_several_words_finds_pages_that_have_them_all() {
    assert_eq!(found("appearance dark"), ["Appearance"]);
    assert_eq!(found("wallpaper dark"), [""; 0]);
}

#[test]
fn a_search_that_finds_nothing_says_so() {
    let mut harness = Harness::new();
    harness.send(Message::Search("printer".to_owned()));
    let mut ui = simulator::simulator(harness.app.view());
    assert!(ui.find("No pages found").is_ok());
    assert!(ui.find("Wallpaper").is_err());
}

#[test]
fn a_search_leaves_the_open_page_open() {
    let mut harness = Harness::new();
    harness.send(Message::Search("wall".to_owned()));
    assert_eq!(harness.app.open, 0);
}

#[test]
fn opening_a_page_tells_it_and_its_messages_come_back_to_it() {
    let mut harness = Harness::new();
    assert_eq!(
        harness.log(),
        ["Appearance opened", "Appearance got loaded"]
    );
    harness.send(Message::Open(1));
    assert_eq!(harness.app.open, 1);
    assert_eq!(harness.log(), ["Wallpaper opened", "Wallpaper got loaded"]);
}

#[test]
fn choosing_the_open_page_again_does_nothing() {
    let mut harness = Harness::new();
    harness.log();
    harness.send(Message::Open(0));
    assert_eq!(harness.log(), [""; 0]);
}

#[test]
fn the_keyboard_searches_opens_a_page_and_uses_its_control() {
    let mut harness = Harness::new();
    harness.log();
    // The close button is first in the Tab order, then the search field.
    harness.key(Named::Tab);
    harness.key(Named::Tab);
    harness.write("wall");
    assert_eq!(harness.app.search, "wall");
    harness.key(Named::Tab);
    harness.key(Named::Enter);
    assert_eq!(harness.app.open, 1);
    harness.key(Named::Tab);
    harness.key(Named::Space);
    assert_eq!(
        harness.log(),
        [
            "Wallpaper opened",
            "Wallpaper got loaded",
            "Wallpaper got press"
        ]
    );
}

#[test]
fn a_click_on_a_control_with_a_focus_stop_sends_its_message_once() {
    let mut harness = Harness::new();
    harness.log();
    let mut ui = simulator::simulator(harness.app.view());
    ui.click("Press").expect("the button is on the page");
    let messages: Vec<_> = ui.into_messages().collect();
    for message in messages {
        harness.send(message);
    }
    assert_eq!(harness.log(), ["Appearance got press"]);
}

#[test]
fn shift_tab_goes_back() {
    let mut harness = Harness::new();
    harness.key(Named::Tab);
    harness.key(Named::Tab);
    harness.key(Named::Tab);
    harness.key_with(Key::Named(Named::Tab), Modifiers::SHIFT);
    harness.write("x");
    assert_eq!(harness.app.search, "x");
}

#[test]
fn ctrl_f_selects_the_search_text_so_that_typing_replaces_it() {
    let mut harness = Harness::new();
    let ctrl_f = |harness: &mut Harness| {
        harness.key_with(Key::Character("f".into()), Modifiers::CTRL);
    };
    ctrl_f(&mut harness);
    harness.write("wall");
    harness.key(Named::Tab);
    ctrl_f(&mut harness);
    harness.write("a");
    assert_eq!(harness.app.search, "a");
    ctrl_f(&mut harness);
    harness.key(Named::Backspace);
    assert_eq!(harness.app.search, "");
}

#[test]
fn the_close_button_works_from_the_keyboard() {
    let mut harness = Harness::new();
    harness.key(Named::Tab);
    harness.key(Named::Enter);
    assert_eq!(harness.window_actions, 1);
}

#[test]
fn every_stop_shows_its_focus_in_every_built_in_theme() {
    for theme in [
        Theme::index(Mode::Light),
        Theme::index(Mode::Dark),
        Theme::classic(Mode::Light),
        Theme::classic(Mode::Dark),
    ] {
        let name = format!("{} {:?}", theme.name, theme.mode);
        let log = Log::default();
        let page = entry(TestPage {
            title: "Page",
            keywords: &[],
            log: log.clone(),
        });
        let mut harness = Harness::with_pages(theme, vec![page], log);
        // The close button, the search field, the list and the page's button.
        let mut looks = vec![harness.pixels()];
        for stop in 1..=4 {
            harness.key(Named::Tab);
            let look = harness.pixels();
            assert!(!looks.contains(&look), "{name}: stop {stop} shows no focus");
            looks.push(look);
        }
        // iced then takes one press to leave the last stop, and starts again.
        harness.key(Named::Tab);
        assert!(harness.pixels() == looks[0], "{name}: the focus stays");
        harness.key(Named::Tab);
        assert!(harness.pixels() == looks[1], "{name}: Tab starts again");
    }
}

#[test]
fn a_theme_change_restyles_the_open_window() {
    let mut harness = Harness::new();
    let before = harness.pixels();
    let dark = Arc::new(Theme::classic(Mode::Dark));
    harness.send(Message::Appearance(AppearanceEvent::Changed(dark)));
    assert_eq!(harness.app.theme.mode, Mode::Dark);
    assert!(harness.pixels() != before);
}

#[test]
fn about_is_the_first_page_and_shows_the_version_and_the_theme() {
    let theme = Theme::classic(Mode::Dark);
    let (app, _) = App::new(Arc::new(theme.clone()), pages::registry());
    assert_eq!(app.pages[0].title(), "About");
    let mut ui = simulator::simulator(app.view());
    for shown in [env!("CARGO_PKG_VERSION"), theme.name.as_str(), "Dark"] {
        assert!(ui.find(shown).is_ok(), "{shown} is not on the page");
    }
}

#[test]
fn leaving_a_page_tells_it_and_the_messages_of_its_task_still_reach_it() {
    let mut harness = Harness::leaving(slow_save);
    harness.send(Message::Open(1));
    assert_eq!(harness.log(), ["Displays left", "Displays got saved"]);
    harness.send(Message::Open(0));
    assert_eq!(harness.log(), ["Sound left", "Sound got saved"]);
}

#[test]
fn opening_the_open_page_does_not_leave_it() {
    let mut harness = Harness::leaving(slow_save);
    harness.send(Message::Open(0));
    assert_eq!(harness.log(), [""; 0]);
}

#[test]
fn closing_leaves_the_open_page_and_waits_for_its_task() {
    let mut harness = Harness::leaving(slow_save);
    harness.app.close_limit = Duration::from_secs(60);
    harness.send(Message::Close);
    assert_eq!(
        harness.log(),
        ["Displays left", "Displays got saved", "closed"]
    );
}

#[test]
fn a_task_that_hangs_cannot_keep_the_window_open() {
    let mut harness = Harness::leaving(hanging_save);
    harness.app.close_limit = Duration::from_millis(10);
    harness.send(Message::Close);
    assert_eq!(harness.log(), ["Displays left", "closed"]);
}

#[test]
fn a_window_that_is_closing_does_not_leave_a_page_again() {
    let mut harness = Harness::leaving(hanging_save);
    // The first request, with its task still running.
    let _waiting = harness.app.update(Message::Close);
    assert_eq!(harness.log(), ["Displays left"]);
    harness.send(Message::Close);
    harness.send(Message::Open(1));
    assert_eq!(harness.app.open, 0);
    assert_eq!(harness.log(), [""; 0]);
    assert!(!harness.closed);
}

#[test]
fn the_compositors_close_request_is_left_to_the_app() {
    assert!(!window_settings().exit_on_close_request);
}

#[test]
fn closing_also_waits_for_the_task_of_a_page_left_before() {
    let mut harness = Harness::leaving_each(slow_save, quick_save);
    harness.app.close_limit = Duration::from_secs(60);
    // The first page's task still runs when the window is asked to close.
    let first = harness.app.update(Message::Open(1));
    let close = harness.app.update(Message::Close);
    harness.run(Task::batch([first, close]));
    assert_eq!(
        harness.log(),
        [
            "Displays left",
            "Sound left",
            "Sound got saved",
            "Displays got saved",
            "closed"
        ]
    );
}

#[test]
fn a_task_of_a_page_left_before_that_hangs_cannot_keep_the_window_open() {
    let mut harness = Harness::leaving_each(hanging_save, quick_save);
    harness.app.close_limit = Duration::from_millis(10);
    let _hanging = harness.app.update(Message::Open(1));
    harness.send(Message::Close);
    assert_eq!(
        harness.log(),
        ["Displays left", "Sound left", "Sound got saved", "closed"]
    );
}

#[test]
fn the_controls_of_a_page_do_nothing_while_the_window_closes() {
    let mut harness = Harness::leaving(hanging_save);
    let _waiting = harness.app.update(Message::Close);
    harness.log();
    let mut ui = simulator::simulator(harness.app.view());
    ui.click("Press").expect("the button is on the page");
    let messages: Vec<_> = ui.into_messages().collect();
    for message in messages {
        harness.send(message);
    }
    assert_eq!(harness.log(), [""; 0]);
}

#[test]
fn the_compositors_close_request_asks_the_window_to_close() {
    let harness = Harness::new();
    let request = subscription::Event::Interaction {
        window: harness.window,
        event: Event::Window(window::Event::CloseRequested),
        status: iced::event::Status::Ignored,
    };
    let messages: Vec<_> = subscription::into_recipes(harness.app.events())
        .into_iter()
        .flat_map(|recipe| {
            let events = stream::iter([request.clone()]).boxed();
            block_on(recipe.stream(events).collect::<Vec<_>>())
        })
        .collect();
    assert!(matches!(messages[..], [Message::Close]));
}
