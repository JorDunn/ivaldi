//! The settings window: its header, the search field, the page list and the open page.
//!
//! The window knows the pages only through the [registry](crate::pages::registry).

#[cfg(test)]
mod tests;

use std::sync::Arc;
use std::thread;
use std::time::Duration;

use iced::futures::channel::oneshot;
use iced::keyboard::{self, Key, Modifiers, key::Named};
use iced::widget::scrollable::{Direction, Scrollbar};
use iced::widget::{
    Space, column, container, keyed_column, mouse_area, operation, row, scrollable,
};
use iced::{Center, Element, Fill, Size, Subscription, Task, window};
use midgard::chrome::{self, ResizeEdge};
use midgard::live::{self, AppearanceEvent};
use midgard::theme::{SIZES, TypeRole};
use midgard::widget::{self, SidebarEntry, text};
use midgard::{Chrome, ColorExt, Icon, Theme, convert, style};

use crate::focus::focusable;
use crate::pages::{self, Entry, PageMessage};

const APP_ID: &str = "io.nodetwo.Midgard.Settings";
const TITLE: &str = "Settings";
const CHROME: Chrome = Chrome::Window;

/// The widget ids of the search field and the page list.
const SEARCH: &str = "search";
const PAGE_LIST: &str = "pages";

/// Opens the window and returns when the user closes it.
pub fn run() -> iced::Result {
    let theme = live::initial();
    let font = convert::ui_font(&theme);
    iced::application(
        move || App::new(theme.clone(), pages::registry()),
        App::update,
        App::view,
    )
    .title(TITLE)
    .theme(|app: &App| midgard::to_iced_theme(&app.theme, CHROME))
    .style(|_, theme| chrome::transparent_clear(theme))
    .subscription(App::subscription)
    .default_font(font)
    .window(window_settings())
    .run()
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

struct App {
    theme: Arc<Theme>,
    pages: Vec<Entry>,
    /// The index in `pages` of the page on screen.
    open: usize,
    search: String,
    /// How long the window waits for the page's last task.
    close_limit: Duration,
    /// The window was asked to close and waits for the open page.
    closing: bool,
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
    /// A message of the page with this index.
    Page(usize, PageMessage),
    Move,
    Resize(ResizeEdge),
    ToggleMaximize,
    /// The close button, or the compositor's request.
    Close,
    /// The open page is done, or its time is up.
    Closed,
}

impl App {
    fn new(theme: Arc<Theme>, pages: Vec<Entry>) -> (Self, Task<Message>) {
        let mut app = Self {
            theme,
            pages,
            open: 0,
            search: String::new(),
            close_limit: pages::CLOSE_LIMIT,
            closing: false,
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
            Message::FocusNext => return operation::focus_next(),
            Message::FocusPrevious => return operation::focus_previous(),
            // A closing window has left its page, so it stays on that one.
            Message::Open(index) if index == self.open || self.closing => {}
            Message::Open(index) => {
                let left = self.leave();
                return Task::batch([left, self.open(index)]);
            }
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
            Message::Closed => return window::latest().and_then(window::close),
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
        self.pages[index]
            .left()
            .map(move |message| Message::Page(index, message))
    }

    /// Leaves the open page, and closes the window when the page's task ends or the time
    /// limit passes, whichever is first.
    fn close(&mut self) -> Task<Message> {
        self.closing = true;
        let left = self.leave().chain(Task::done(Message::Closed));
        let limit = self.close_limit;
        // A thread and not an async timer, so that no executor has to drive it.
        let late = Task::future(async move {
            let (up, wait) = oneshot::channel();
            thread::spawn(move || {
                thread::sleep(limit);
                let _ = up.send(());
            });
            let _ = wait.await;
            Message::Closed
        });
        Task::batch([left, late])
    }

    fn subscription(&self) -> Subscription<Message> {
        let page = self.pages[self.open]
            .subscription()
            .with(self.open)
            .map(|(index, message)| Message::Page(index, message));
        Subscription::batch([
            live::subscription().map(Message::Appearance),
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
        );
        let body = page
            .view(theme)
            .map(move |message| Message::Page(index, message));
        let rail = theme.sizes.progress_girth;
        let page = scrollable(
            column![title, body]
                .width(Fill)
                .spacing(theme.sizes.island_gap),
        )
        .direction(Direction::Vertical(
            Scrollbar::new()
                .width(rail)
                .scroller_width(rail)
                .spacing(theme.sizes.gap_tight),
        ))
        .width(Fill)
        .height(Fill)
        .style(style::scrollable::rest(theme, CHROME));
        // The key gives each page widget state of its own, such as how far it is scrolled.
        keyed_column([(index, page.into())])
            .width(Fill)
            .height(Fill)
            .into()
    }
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
