mod displays;
mod input;
mod key_bindings;
mod layout;
mod niri;
mod page_files;
mod themes;
mod wallpaper;

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Barrier, Mutex};
use std::task::{Context, Poll, Waker};
use std::thread;
use std::time::{Duration, Instant};

use iced::advanced::widget::operation::{Focusable, Operation, Outcome, Scrollable};
use iced::advanced::widget::{Id, operate};
use iced::advanced::{clipboard, subscription};
use iced::futures::channel::{mpsc as async_mpsc, oneshot};
use iced::futures::executor::block_on;
use iced::futures::future::{Either, select};
use iced::futures::{StreamExt, stream};
use iced::widget::operation::{AbsoluteOffset, scroll_to};
use iced::widget::{Space, button, column, container, text_input};
use iced::{Event, Font, Pixels, Point, Rectangle, Vector, mouse};
use iced_test::core::renderer::{Headless, Style};
use iced_test::runtime::futures::Runtime;
use iced_test::runtime::user_interface::{Cache, UserInterface};
use iced_test::runtime::{Action, clipboard as clipboard_task, task, window as window_task};
use iced_test::simulator;
use midgard::theme::Mode;
use midgard::widget::{self, SidebarEntry};

use super::*;
use crate::pages::{Page, entry};
use crate::testing;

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

fn panicking_save() -> Task<&'static str> {
    Task::future(async { panic!("a test page's save fails") })
}

/// What iced sends to the UI thread.
type Sent = Action<Message>;

/// The window's messages and tasks on iced's own runtime, with its worker threads, where
/// [`Harness`] runs everything on the test's thread. It has no widgets.
struct Live {
    app: App,
    log: Log,
    runtime: Runtime<iced::executor::Default, async_mpsc::Sender<Sent>, Sent>,
    /// `None` when the time limit would end the program.
    sent: mpsc::Receiver<Option<Sent>>,
    window: window::Id,
    closed: bool,
}

impl Live {
    /// Two pages, the first one open.
    fn leaving_each(first: Last, second: Last, close_limit: Duration) -> Self {
        let log = Log::default();
        let page = |title, last| {
            entry(LeavingPage {
                title,
                log: log.clone(),
                last,
            })
        };
        let pages = vec![page("Displays", first), page("Sound", second)];
        let (to_ui, sent) = mpsc::channel();
        let end = to_ui.clone();
        let end = Arc::new(move || drop(end.send(None)));
        let (mut app, _) = App::new(Arc::new(testing::theme()), pages, end);
        app.close_limit = close_limit;

        // Like iced's `Proxy`, a task on the same runtime passes everything on.
        let (sender, mut receiver) = async_mpsc::channel(100);
        let executor = iced::executor::Default::new().expect("the runtime starts");
        executor.spawn(async move {
            while let Some(action) = receiver.next().await {
                let _ = to_ui.send(Some(action));
            }
        });
        Self {
            app,
            log,
            runtime: Runtime::new(executor, sender),
            sent,
            window: window::Id::unique(),
            closed: false,
        }
    }

    /// What `update` in iced_winit does: each task is polled here until it has to wait,
    /// and is then spawned. The subscriptions follow.
    fn send(&mut self, message: Message) {
        let task = self.runtime.enter(|| self.app.update(message));
        let mut ready = Vec::new();
        if let Some(mut actions) = task::into_stream(task) {
            let mut context = Context::from_waker(Waker::noop());
            loop {
                match self.runtime.enter(|| actions.poll_next_unpin(&mut context)) {
                    Poll::Ready(Some(action)) => ready.push(action),
                    Poll::Ready(None) => break,
                    Poll::Pending => {
                        self.runtime.run(actions);
                        break;
                    }
                }
            }
        }
        let events = self.app.events().map(Action::Output);
        self.runtime.track(subscription::into_recipes(events));
        for action in ready {
            self.act(action);
        }
    }

    fn act(&mut self, action: Sent) {
        match action {
            Action::Output(message) => self.send(message),
            Action::Window(window_task::Action::GetLatest(reply)) => {
                let _ = reply.send(Some(self.window));
            }
            Action::Window(window_task::Action::Close(id)) => {
                assert_eq!(id, self.window);
                self.log.borrow_mut().push("closed".to_owned());
                self.closed = true;
            }
            _ => {}
        }
    }

    /// Runs until the window is closed. The wait is far longer than any limit in the
    /// tests, so that only a window that stays open reaches it.
    fn run_until_closed(&mut self) {
        while !self.closed {
            let action = self
                .sent
                .recv_timeout(Duration::from_secs(20))
                .expect("the window stays open");
            match action {
                Some(action) => self.act(action),
                None => {
                    self.log.borrow_mut().push("closed".to_owned());
                    self.closed = true;
                }
            }
        }
    }
}

/// The window without a display. It runs widget operations and messages, and keeps the
/// window actions in `window_actions`.
struct Harness {
    app: App,
    log: Log,
    cache: Cache,
    renderer: iced::Renderer,
    /// The size of the window.
    room: Size,
    window_actions: usize,
    /// What was put on the clipboard, in order.
    copied: Vec<String>,
    window: window::Id,
    /// Gets a value when the time limit would end the program.
    ended: async_mpsc::UnboundedReceiver<()>,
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
        Self::with_pages(testing::theme(), pages, log.clone())
    }

    fn with_pages(theme: Theme, pages: Vec<Entry>, log: Log) -> Self {
        let renderer = block_on(<iced::Renderer as Headless>::new(
            Font::with_name("Fira Sans"),
            Pixels(16.0),
            Some("tiny-skia"),
        ))
        .expect("the software renderer needs no display");
        let (end, ended) = async_mpsc::unbounded();
        let end = Arc::new(move || drop(end.unbounded_send(())));
        let (app, opened) = App::new(Arc::new(theme), pages, end);
        let mut harness = Self {
            app,
            log,
            cache: Cache::default(),
            renderer,
            room: ROOM,
            window_actions: 0,
            copied: Vec::new(),
            window: window::Id::unique(),
            ended,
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
        let mut ui = UserInterface::build(self.app.view(), self.room, cache, &mut self.renderer);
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
            let action = match block_on(select(actions.next(), self.ended.next())) {
                Either::Left((Some(action), _)) => action,
                // A closing window stays until its last task ends or the limit passes.
                Either::Left((None, _)) if !self.app.closing => break,
                Either::Left((None, ended)) => {
                    block_on(ended);
                    self.log.borrow_mut().push("closed".to_owned());
                    self.closed = true;
                    break;
                }
                Either::Right(_) => {
                    self.log.borrow_mut().push("closed".to_owned());
                    self.closed = true;
                    break;
                }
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
                Action::Clipboard(clipboard_task::Action::Write { contents, .. }) => {
                    self.copied.push(contents);
                }
                _ => {}
            }
        }
    }

    /// Hands events to the widgets, then to the shortcuts where no widget took them.
    fn events(&mut self, events: &[Event]) {
        self.events_at(events, mouse::Cursor::Unavailable);
    }

    /// The left button goes down or up here.
    fn button(&mut self, position: Point, down: bool) {
        let left = mouse::Button::Left;
        let event = if down {
            mouse::Event::ButtonPressed(left)
        } else {
            mouse::Event::ButtonReleased(left)
        };
        let cursor = mouse::Cursor::Available(position);
        self.events_at(&[Event::Mouse(event)], cursor);
    }

    fn events_at(&mut self, events: &[Event], cursor: mouse::Cursor) {
        let mut messages = Vec::new();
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
        let room = self.room;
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
                Size::new(room.width as u32, room.height as u32),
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
        Self::with_pages(testing::theme(), pages, log.clone())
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
    // The button that clears the search is between the field and the list.
    harness.key(Named::Tab);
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
    // Classic too: it draws the ring inside the control.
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
    // To Classic and to the other mode, so that both show that the window took the theme.
    let light = Arc::new(Theme::classic(Mode::Light));
    harness.send(Message::Appearance(AppearanceEvent::Changed(light.clone())));
    assert_eq!(harness.app.theme.name, light.name);
    assert_eq!(harness.app.theme.mode, Mode::Light);
    assert!(harness.pixels() != before);
}

#[test]
fn about_is_the_first_page_and_shows_the_version_and_the_theme() {
    let theme = testing::theme();
    let dir = tempfile::tempdir().unwrap();
    let pages = pages::registry(&Store::in_dir(dir.path()), &Places::in_dir(dir.path()));
    let (app, _) = App::new(Arc::new(theme.clone()), pages, Arc::new(|| {}));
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

#[test]
fn a_task_that_panics_cannot_keep_the_window_open() {
    let limit = Duration::from_millis(50);
    let mut live = Live::leaving_each(panicking_save, quick_save, limit);
    live.send(Message::Close);
    live.run_until_closed();
    assert_eq!(live.log.take(), ["Displays left", "closed"]);
}

#[test]
fn a_task_that_blocks_its_thread_cannot_keep_the_window_open() {
    static BUSY: Mutex<()> = Mutex::new(());
    fn blocking_save() -> Task<&'static str> {
        Task::future(async {
            drop(BUSY.lock());
            "saved"
        })
    }
    let limit = Duration::from_millis(50);
    let mut live = Live::leaving_each(blocking_save, quick_save, limit);
    // The save blocks until this is dropped, which is before `live` waits for its threads.
    let _busy = BUSY.lock();
    live.send(Message::Close);
    live.run_until_closed();
    assert_eq!(live.log.take(), ["Displays left", "closed"]);
}

#[test]
fn a_task_that_sends_a_message_and_then_blocks_cannot_keep_the_window_open() {
    static BUSY: Mutex<()> = Mutex::new(());
    fn blocking_save() -> Task<&'static str> {
        let steps = stream::iter(["started", "saved"]).map(|step| {
            if step == "saved" {
                drop(BUSY.lock());
            }
            step
        });
        Task::run(steps, |step| step)
    }
    let limit = Duration::from_millis(50);
    let mut live = Live::leaving_each(blocking_save, quick_save, limit);
    let _busy = BUSY.lock();
    live.send(Message::Close);
    live.run_until_closed();
    // The blocked thread may hold up the message, but not the limit.
    assert_eq!(live.log.take().last().map(String::as_str), Some("closed"));
}

#[test]
fn a_task_of_a_page_left_before_that_panicked_cannot_keep_the_window_open() {
    let limit = Duration::from_millis(50);
    let mut live = Live::leaving_each(panicking_save, quick_save, limit);
    live.send(Message::Open(1));
    live.send(Message::Close);
    live.run_until_closed();
    assert_eq!(
        live.log.take(),
        ["Displays left", "Sound left", "Sound got saved", "closed"]
    );
}

#[test]
fn a_task_that_ends_on_the_real_runtime_closes_the_window_before_the_limit() {
    let mut live = Live::leaving_each(slow_save, quick_save, Duration::from_secs(600));
    live.send(Message::Close);
    live.run_until_closed();
    assert_eq!(
        live.log.take(),
        ["Displays left", "Displays got saved", "closed"]
    );
}

/// Says to a test that it is the second process of itself.
const CHILD: &str = "IVALDI_TEST_CHILD";

/// Closes a window while a page that was left before has the thread that `save` blocks. The
/// time limit ends the program.
fn close_with_a_blocked_thread(save: Last, blocked: &Barrier) -> ! {
    let limit = Duration::from_millis(50);
    let mut live = Live::leaving_each(save, quick_save, limit);
    live.app.end = Arc::new(end_program);
    live.send(Message::Open(1));
    blocked.wait();
    live.send(Message::Close);
    // The runtime waits here for the blocked thread, as it does when iced ends.
    drop(live);
    unreachable!("the runtime does not wait for the blocked thread");
}

/// Runs the test with this name again in a second process, because the time limit ends the
/// program.
fn second_process(name: &str) -> std::process::Output {
    let program = std::env::current_exe().expect("the test has a program");
    assert_cmd::Command::new(program)
        .args([name, "--exact", "--nocapture"])
        .env(CHILD, "1")
        .timeout(Duration::from_secs(20))
        .output()
        .expect("the second process starts")
}

#[test]
fn a_blocked_thread_cannot_keep_the_program_running_after_the_limit() {
    static BLOCKED: Barrier = Barrier::new(2);
    fn endless_save() -> Task<&'static str> {
        Task::future(async {
            BLOCKED.wait();
            loop {
                thread::park();
            }
        })
    }
    if std::env::var_os(CHILD).is_some() {
        close_with_a_blocked_thread(endless_save, &BLOCKED);
    }
    let output = second_process(
        "window::tests::a_blocked_thread_cannot_keep_the_program_running_after_the_limit",
    );
    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("closed before the work"), "{stderr}");
}

#[test]
fn a_blocked_thread_that_holds_stderr_cannot_keep_the_program_running() {
    static BLOCKED: Barrier = Barrier::new(2);
    fn endless_save() -> Task<&'static str> {
        Task::future(async {
            let _held = io::stderr().lock();
            BLOCKED.wait();
            loop {
                thread::park();
            }
        })
    }
    if std::env::var_os(CHILD).is_some() {
        close_with_a_blocked_thread(endless_save, &BLOCKED);
    }
    let output = second_process(
        "window::tests::a_blocked_thread_that_holds_stderr_cannot_keep_the_program_running",
    );
    assert_eq!(output.status.code(), Some(1));
}

#[test]
fn the_limit_also_holds_when_the_method_of_the_page_does_not_return() {
    static ENDED: AtomicBool = AtomicBool::new(false);
    fn waits_on_the_ui_thread() -> Task<&'static str> {
        let start = Instant::now();
        while !ENDED.load(Ordering::SeqCst) {
            assert!(start.elapsed() < Duration::from_secs(20), "no limit");
            thread::sleep(Duration::from_millis(5));
        }
        Task::none()
    }
    let limit = Duration::from_millis(50);
    let mut live = Live::leaving_each(waits_on_the_ui_thread, quick_save, limit);
    live.app.end = Arc::new(|| ENDED.store(true, Ordering::SeqCst));
    live.send(Message::Close);
    assert!(ENDED.load(Ordering::SeqCst));
}

/// A page much taller than the window, with each kind of control that takes the focus.
/// The controls are apart by more than the window's height, except for the first two.
struct TallPage;

impl Page for TallPage {
    type Message = &'static str;

    fn title(&self) -> &str {
        "Tall"
    }

    fn view<'a>(&'a self, theme: &'a Theme) -> Element<'a, Self::Message> {
        let stop = |label| {
            let press = button(label).on_press("press");
            focusable(theme, CHROME, "press", press)
        };
        let apart = || Space::new().height(ROOM.height);
        let field = text_input("Field", "").on_input(|_| "typed");
        let search = widget::search_field(
            theme,
            CHROME,
            Icon::Search,
            "Filter",
            "",
            |_| "typed",
            "cleared",
            "filter".into(),
        );
        let tall = button("Tall").height(2.0 * ROOM.height).on_press("press");
        let entries = ["One", "Two"].map(|title| SidebarEntry {
            title: title.into(),
            icon: None,
        });
        let list = widget::sidebar_list(theme, CHROME, "choices", entries, None, |_| "chosen");
        column![
            stop("First"),
            stop("Second"),
            apart(),
            field,
            apart(),
            search,
            apart(),
            focusable(theme, CHROME, "press", tall),
            apart(),
            container(list).height(ROOM.height / 2.0),
            apart(),
            stop("Last"),
        ]
        .into()
    }
}

/// The stops of the header and the sidebar, which come before those of the page.
const OUTSIDE: usize = 3;
/// The stops of [`TallPage`].
const INSIDE: usize = 7;
/// The place of the tall control among the stops of [`TallPage`].
const TALL: usize = 4;

/// The scrolling part of the page, and the control with the focus if it is in there.
#[derive(Clone, Copy, Default)]
struct Shown {
    view: Rectangle,
    offset: f32,
    /// Where the control is on the screen. For a control that scrolls its own content,
    /// such as a list, this is its scrolling part.
    control: Option<Rectangle>,
}

/// Reads [`Shown`].
#[derive(Clone, Default)]
struct Look {
    shown: Shown,
    /// The scrollable that was just met is the page's.
    entering: bool,
    inside: bool,
    /// How far the page is scrolled.
    scrolled: Vector,
    /// A scrollable inside the page, on the screen, and how far it is scrolled.
    nested: Option<(Rectangle, Vector)>,
}

impl Operation<Shown> for Look {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation<Shown>)) {
        let outer = (self.inside, self.nested);
        self.inside |= std::mem::take(&mut self.entering);
        operate(self);
        (self.inside, self.nested) = outer;
    }

    fn scrollable(
        &mut self,
        id: Option<&Id>,
        bounds: Rectangle,
        _content: Rectangle,
        translation: Vector,
        _state: &mut dyn Scrollable,
    ) {
        if id == Some(&Id::from(PAGE)) {
            self.entering = true;
            self.scrolled = translation;
            self.shown.view = bounds;
            self.shown.offset = translation.y;
        } else if self.inside {
            self.nested = Some((bounds - self.scrolled, translation));
        }
    }

    fn focusable(&mut self, _id: Option<&Id>, bounds: Rectangle, state: &mut dyn Focusable) {
        if self.inside && state.is_focused() {
            self.shown.control = Some(match self.nested {
                Some((part, _)) => part,
                None => bounds - self.scrolled,
            });
        }
    }

    fn finish(&self) -> Outcome<Shown> {
        Outcome::Some(self.shown)
    }
}

impl Harness {
    fn tall() -> Self {
        Self::with_pages(testing::theme(), vec![entry(TallPage)], Log::default())
    }

    fn shown(&mut self) -> Shown {
        let task: Task<Shown> = operate(Look::default());
        let mut actions = task::into_stream(task).expect("the task has an operation");
        let Some(Action::Widget(mut look)) = block_on(actions.next()) else {
            panic!("the task has no widget operation");
        };
        self.with_ui(|ui, renderer| ui.operate(renderer, look.as_mut()));
        look.finish();
        drop(look);
        block_on(actions.next()).map_or_else(
            || panic!("the operation has no result"),
            |action| match action {
                Action::Output(shown) => shown,
                _ => panic!("the operation did something else"),
            },
        )
    }

    fn scroll(&mut self, offset: f32) {
        self.run(scroll_to(
            PAGE,
            AbsoluteOffset {
                x: None,
                y: Some(offset),
            },
        ));
    }

    fn shift_tab(&mut self) {
        self.key_with(Key::Named(Named::Tab), Modifiers::SHIFT);
    }

    /// The control of the page's stop `stop` has the focus and can be seen.
    #[track_caller]
    fn assert_stop_in_view(&mut self, stop: usize) {
        let Shown { view, control, .. } = self.shown();
        let control = control.unwrap_or_else(|| panic!("stop {stop} has no focus"));
        let top = control.y - view.y;
        if stop == TALL {
            assert!(control.height > view.height);
            assert!(top.abs() < 1.0, "stop {stop}: its top is at {top}");
        } else {
            let below = control.y + control.height - (view.y + view.height);
            assert!(
                top >= 0.0 && below <= 0.0,
                "stop {stop}: {control:?} is not in {view:?}"
            );
        }
    }
}

#[test]
fn tab_brings_each_kind_of_control_into_view_and_again_after_wrapping() {
    let mut harness = Harness::tall();
    for _ in 0..OUTSIDE {
        harness.key(Named::Tab);
    }
    for stop in 0..INSIDE {
        harness.key(Named::Tab);
        harness.assert_stop_in_view(stop);
    }
    // One press leaves the last stop, then the header and the sidebar come first again.
    for _ in 0..=OUTSIDE {
        harness.key(Named::Tab);
    }
    harness.key(Named::Tab);
    harness.assert_stop_in_view(0);
}

#[test]
fn shift_tab_brings_each_kind_of_control_into_view_and_again_after_wrapping() {
    let mut harness = Harness::tall();
    for stop in (0..INSIDE).rev() {
        harness.shift_tab();
        harness.assert_stop_in_view(stop);
    }
    for _ in 0..=OUTSIDE {
        harness.shift_tab();
    }
    harness.shift_tab();
    harness.assert_stop_in_view(INSIDE - 1);
}

#[test]
fn a_control_that_is_already_in_view_does_not_move_the_page() {
    let mut harness = Harness::tall();
    for _ in 0..OUTSIDE {
        harness.key(Named::Tab);
    }
    // Far enough to move the first control up, and not out of view.
    harness.scroll(1.0);
    harness.key(Named::Tab);
    let first = harness.shown();
    assert!(first.control.is_some_and(|c| c.y >= first.view.y));
    assert_eq!(first.offset, 1.0);
    harness.key(Named::Tab);
    assert_eq!(harness.shown().offset, 1.0);
    harness.shift_tab();
    assert_eq!(harness.shown().offset, 1.0);
}

#[test]
fn the_focus_in_the_header_or_the_page_list_does_not_scroll_the_page() {
    let mut harness = Harness::tall();
    harness.scroll(ROOM.height);
    for stop in 0..OUTSIDE {
        harness.key(Named::Tab);
        assert_eq!(harness.shown().offset, ROOM.height, "stop {stop}");
    }
    harness.shift_tab();
    assert_eq!(harness.shown().offset, ROOM.height);
}
