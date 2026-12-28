//! The settings window: its header, the search field, the page list and the open page.
//!
//! The window knows the pages only through the [registry](crate::pages::registry).

#[cfg(test)]
mod tests;

use std::io::{self, Write};
use std::process;
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::Duration;

use iced::keyboard::{self, Key, Modifiers, key::Named};
use iced::widget::scrollable::{Direction, Scrollbar};
use iced::widget::text::Wrapping;
use iced::widget::{
    Space, column, container, keyed_column, mouse_area, operation, row, scrollable,
};
use iced::{Center, Element, Fill, Size, Subscription, Task, window};
use ivaldi::niri::Places;
use ivaldi::store::Store;
use midgard::chrome::{self, ResizeEdge};
use midgard::live::{self, AppearanceEvent};
use midgard::theme::{SIZES, TypeRole};
use midgard::widget::{self, SidebarEntry, text};
use midgard::{Chrome, ColorExt, Icon, Theme, convert, style};

use crate::focus::{PAGE, focusable, scroll_into_view};
use crate::pages::{self, Entry, Late, PageMessage};

const APP_ID: &str = "io.nodetwo.Midgard.Settings";
const TITLE: &str = "Settings";
const CHROME: Chrome = Chrome::Window;

/// How long a program that ends at the time limit tries to say so.
const LAST_WORDS: Duration = Duration::from_millis(200);

/// The widget ids of the search field and the page list.
const SEARCH: &str = "search";
const PAGE_LIST: &str = "pages";

/// Opens the window and returns when the user closes it.
pub fn run() -> iced::Result {
    let theme = live::initial();
    let font = convert::ui_font(&theme);
    let store = Store::new();
    let settings = store.clone();
    let places = Places::from_process();
    let closed = iced::application(
        move || App::start(theme.clone(), &settings, &places, Arc::new(end_program)),
        App::update,
        App::view,
    )
    .title(TITLE)
    .theme(|app: &App| midgard::to_iced_theme(&app.theme, CHROME))
    .style(|_, theme| chrome::transparent_clear(theme))
    .subscription(App::subscription)
    .default_font(font)
    .window(window_settings())
    .run();
    // A save that `App::close` did not wait for, because no `Page::left` gave it. The time
    // limit that started there still runs, and this one is for a window that ended without.
    if !store.finish(pages::CLOSE_LIMIT) {
        end_program();
    }
    closed
}

fn window_settings() -> window::Settings {
    window::Settings {
        // Room for the list beside the narrowest pane.
        min_size: Some(Size::new(
            SIZES.window_sidebar + SIZES.pane_min_width + 3.0 * SIZES.island_gap,
            SIZES.window_header + SIZES.pane_min_width + SIZES.island_gap,
        )),
        // The open page is told first: see `App::close`.
        exit_on_close_request: false,
        // niri draws no title bar, so the window draws its own.
        decorations: false,
        transparent: true,
        minimizable: false,
        platform_specific: window::settings::PlatformSpecific {
            application_id: APP_ID.to_owned(),
            ..Default::default()
        },
        ..Default::default()
    }
}

/// What a closing window does at the time limit.
type End = Arc<dyn Fn() + Send + Sync>;

struct App {
    theme: Arc<Theme>,
    pages: Vec<Entry>,
    /// The index in `pages` of the page on screen.
    open: usize,
    search: String,
    /// How long a closing window waits for the tasks of the pages that were left.
    close_limit: Duration,
    /// Ends the program at `close_limit`, from a thread of its own.
    end: End,
    /// The window was asked to close and waits for those tasks.
    closing: bool,
    /// How many of those tasks still run.
    leaving: usize,
}

#[derive(Clone)]
enum Message {
    Appearance(AppearanceEvent),
    /// The text in the search field changed.
    Search(String),
    ClearSearch,
    /// Go to the search field, with its text selected.
    FocusSearch,
    FocusNext,
    FocusPrevious,
    /// Open the page with this index in `App::pages`.
    Open(usize),
    /// More pages, for the end of the list.
    Late(Late),
    /// A message of the page with this index.
    Page(usize, PageMessage),
    Move,
    Resize(ResizeEdge),
    ToggleMaximize,
    /// The close button, or the compositor's request.
    Close,
    /// The task of a page that was left has ended.
    Left,
    /// A control of a page in a window that is closing.
    Ignored,
}

impl App {
    /// The window with the built-in pages. The task adds those of the page files.
    fn start(
        theme: Arc<Theme>,
        settings: &Store,
        places: &Places,
        end: End,
    ) -> (Self, Task<Message>) {
        let (app, opened) = Self::new(theme, pages::registry(settings, places), end);
        let late = pages::from_files(settings).map(Message::Late);
        (app, Task::batch([opened, late]))
    }

    fn new(theme: Arc<Theme>, pages: Vec<Entry>, end: End) -> (Self, Task<Message>) {
        let mut app = Self {
            theme,
            pages,
            open: 0,
            search: String::new(),
            close_limit: pages::CLOSE_LIMIT,
            end,
            closing: false,
            leaving: 0,
        };
        let opened = app.open(0);
        (app, opened)
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Appearance(AppearanceEvent::Changed(theme)) => self.theme = theme,
            // The window keeps the theme that it has.
            Message::Appearance(AppearanceEvent::Rejected { error, .. }) => {
                eprintln!("ivaldi: the theme cannot be used: {error}");
            }
            Message::Search(text) => self.search = text,
            Message::ClearSearch => {
                self.search.clear();
                return operation::focus(SEARCH);
            }
            Message::FocusSearch => {
                return operation::focus(SEARCH).chain(operation::select_all(SEARCH));
            }
            Message::FocusNext => return operation::focus_next().chain(scroll_into_view(PAGE)),
            Message::FocusPrevious => {
                return operation::focus_previous().chain(scroll_into_view(PAGE));
            }
            // A closing window has left its page, so it stays on that one.
            Message::Open(index) if index == self.open || self.closing => {}
            Message::Open(index) => {
                let left = self.leave();
                return Task::batch([left, self.open(index)]);
            }
            // After the others, so that every index in use keeps its page.
            Message::Late(late) => self.pages.extend(late.entries()),
            Message::Page(index, message) => {
                return self.pages[index]
                    .update(message)
                    .map(move |message| Message::Page(index, message));
            }
            Message::Move => return window::latest().and_then(window::drag),
            Message::Resize(edge) => {
                return window::latest()
                    .and_then(move |id| window::drag_resize(id, edge.direction()));
            }
            Message::ToggleMaximize => return window::latest().and_then(window::toggle_maximize),
            Message::Close if self.closing => {}
            Message::Close => return self.close(),
            Message::Left => {
                self.leaving -= 1;
                if self.closing && self.leaving == 0 {
                    return close_window();
                }
            }
            Message::Ignored => {}
        }
        Task::none()
    }

    fn open(&mut self, index: usize) -> Task<Message> {
        self.open = index;
        self.pages[index]
            .opened()
            .map(move |message| Message::Page(index, message))
    }

    /// Tells the open page that the user leaves it.
    fn leave(&mut self) -> Task<Message> {
        let index = self.open;
        self.leaving += 1;
        self.pages[index]
            .left()
            .map(move |message| Message::Page(index, message))
            .chain(Task::done(Message::Left))
    }

    /// Leaves the open page. The window closes when the tasks of all pages that were left
    /// have ended, or the program ends at the time limit, whichever is first.
    fn close(&mut self) -> Task<Message> {
        self.closing = true;
        // The limit cannot be a message or a task. A page that panics or blocks a thread
        // can stop those, and iced waits for blocked threads before the window goes away.
        // It starts before the page is told, so it also covers `Page::left` itself.
        let (limit, end) = (self.close_limit, self.end.clone());
        thread::spawn(move || {
            thread::sleep(limit);
            end();
        });
        self.leave()
    }

    fn subscription(&self) -> Subscription<Message> {
        Subscription::batch([live::subscription().map(Message::Appearance), self.events()])
    }

    /// What the window follows besides the theme: its own events and the open page's.
    /// Apart from `subscription`, so that a test can run it without libmidgard's file
    /// watcher.
    fn events(&self) -> Subscription<Message> {
        let page = self.pages[self.open]
            .subscription()
            .with(self.open)
            .map(|(index, message)| Message::Page(index, message));
        Subscription::batch([
            window::close_requests().map(|_| Message::Close),
            // Only the presses that no widget took.
            keyboard::listen().filter_map(shortcut),
            page,
        ])
    }

    /// The indexes of the pages that the search finds, in the order of the list: each word
    /// is part of the title or of a keyword.
    fn found(&self) -> Vec<usize> {
        let search = self.search.to_lowercase();
        let finds = |page: &Entry| {
            let mut texts = page.keywords();
            texts.push(page.title());
            let texts: Vec<_> = texts.into_iter().map(str::to_lowercase).collect();
            search
                .split_whitespace()
                .all(|word| texts.iter().any(|text| text.contains(word)))
        };
        (0..self.pages.len())
            .filter(|&index| finds(&self.pages[index]))
            .collect()
    }

    fn view(&self) -> Element<'_, Message> {
        let gap = self.theme.sizes.island_gap;
        let content = row![self.sidebar(), self.page()]
            .spacing(gap)
            .padding(iced::Padding::new(gap).top(0.0));
        let frame = chrome::window_frame(&self.theme, CHROME, self.header(), content.into());
        chrome::with_resize_grips(frame, Message::Resize)
    }

    /// `chrome::window_header`, with a close button that takes the keyboard focus.
    fn header(&self) -> Element<'_, Message> {
        let theme = &*self.theme;
        let close = widget::icon_button(
            theme,
            CHROME,
            Icon::X,
            None,
            theme.ground(CHROME).text.primary.into_iced(),
            Some(Message::Close),
        );
        let bar = row![
            text::role(
                theme,
                CHROME,
                TypeRole::Body,
                text::TextTier::Secondary,
                TITLE
            ),
            Space::new().width(Fill),
            focusable(theme, CHROME, Message::Close, close),
        ]
        .align_y(Center);
        mouse_area(
            container(bar)
                .height(theme.sizes.window_header)
                .padding([0.0, chrome::HEADER_INSET])
                .align_y(Center),
        )
        .on_press(Message::Move)
        .on_double_click(Message::ToggleMaximize)
        .into()
    }

    fn sidebar(&self) -> Element<'_, Message> {
        let theme = &*self.theme;
        let search = widget::search_field(
            theme,
            CHROME,
            Icon::Search,
            "Search",
            &self.search,
            Message::Search,
            Message::ClearSearch,
            SEARCH.into(),
        );
        let found = self.found();
        let list = if found.is_empty() {
            container(widget::empty_state(theme, CHROME, "No pages found"))
                .style(style::container::inset(theme, CHROME))
                .into()
        } else {
            let entries = found.iter().map(|&index| SidebarEntry {
                title: self.pages[index].title().into(),
                icon: self.pages[index].icon(),
            });
            let selected = found.iter().position(|&index| index == self.open);
            let entries: Vec<_> = entries.collect();
            widget::sidebar_list(theme, CHROME, PAGE_LIST, entries, selected, move |row| {
                Message::Open(found[row])
            })
        };
        column![search, list]
            .width(theme.sizes.window_sidebar)
            .spacing(theme.sizes.pill_gap)
            .into()
    }

    fn page(&self) -> Element<'_, Message> {
        let theme = &*self.theme;
        let index = self.open;
        let page = &self.pages[index];
        let title = text::role(
            theme,
            CHROME,
            TypeRole::Heading,
            text::TextTier::Primary,
            page.title(),
        )
        .width(Fill)
        .wrapping(Wrapping::WordOrGlyph);
        // A closing window has left the page, so a change made now would be neither
        // undone nor waited for.
        let closing = self.closing;
        let body = page.view(theme).map(move |message| {
            if closing {
                Message::Ignored
            } else {
                Message::Page(index, message)
            }
        });
        let rail = theme.sizes.progress_girth;
        let page = scrollable(
            column![title, body]
                .width(Fill)
                .spacing(theme.sizes.island_gap),
        )
        .id(PAGE)
        .direction(Direction::Vertical(
            Scrollbar::new()
                .width(rail)
                .scroller_width(rail)
                .spacing(theme.sizes.gap_tight),
        ))
        .width(Fill)
        .height(Fill)
        .style(style::scrollable::rest(theme, CHROME));
        // For a control that the pointer scrolled out of view and a key then uses: without
        // this, what it opens is never drawn and the focus can be lost. `scroll_into_view`
        // still runs after the focus moves, and agrees with it.
        let page = widget::keep_focus_in_view(page);
        // The key gives each page widget state of its own, such as how far it is scrolled.
        keyed_column([(index, page)])
            .width(Fill)
            .height(Fill)
            .into()
    }
}

/// Ends the program, and with it the window, when a page's work outlasts the time limit.
fn end_program() {
    // From a thread of its own, because the write can block, such as while a page's thread
    // that hangs holds stderr. Nothing may hold up the end.
    let (written, wait) = mpsc::channel::<()>();
    let _ = thread::Builder::new().spawn(move || {
        // `eprintln!` would panic when it cannot write.
        let _ = writeln!(
            io::stderr(),
            "ivaldi: closed before the work of a page had ended"
        );
        drop(written);
    });
    let _ = wait.recv_timeout(LAST_WORDS);
    process::exit(1);
}

fn close_window() -> Task<Message> {
    window::latest().and_then(window::close)
}

/// The keys that work anywhere in the window. iced leaves the Tab key to the app.
fn shortcut(event: keyboard::Event) -> Option<Message> {
    let keyboard::Event::KeyPressed { key, modifiers, .. } = event else {
        return None;
    };
    match key.as_ref() {
        Key::Named(Named::Tab) if modifiers.is_empty() => Some(Message::FocusNext),
        Key::Named(Named::Tab) if modifiers == Modifiers::SHIFT => Some(Message::FocusPrevious),
        Key::Character("f") if modifiers == Modifiers::CTRL => Some(Message::FocusSearch),
        _ => None,
    }
}
