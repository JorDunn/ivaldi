//! The About page: the app's version and the theme in use.

use std::borrow::Cow;

use iced::widget::{Space, column, container, row};
use iced::{Center, Element, Fill, Subscription, Task};
use ivaldi::store::{Choice, Event, Followed, Store};
use midgard::theme::{Mode, Preference, Selection};
use midgard::widget::{list_row_container, text};
use midgard::{Chrome, Icon, Theme, style};

use super::Page;
use crate::notice;

pub struct About {
    selection: Followed<Choice>,
}

impl About {
    pub fn new(store: &Store) -> Self {
        Self {
            selection: store.selection(),
        }
    }
}

#[derive(Clone)]
pub enum Message {
    Selection(Event<Selection>),
    /// The user has read the message about the file.
    Dismiss,
}

impl Page for About {
    type Message = Message;

    fn title(&self) -> &str {
        "About"
    }

    fn icon(&self) -> Option<Icon> {
        Some(Icon::Info)
    }

    fn keywords(&self) -> Vec<&str> {
        vec![
            "version",
            "theme",
            "mode",
            "reduced motion",
            "midgard",
            env!("CARGO_PKG_NAME"),
        ]
    }

    fn subscription(&self) -> Subscription<Message> {
        self.selection.events().map(Message::Selection)
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Selection(event) => self.selection.update(event),
            Message::Dismiss => self.selection.dismiss(),
        }
        Task::none()
    }

    fn view<'a>(&'a self, theme: &'a Theme) -> Element<'a, Message> {
        let in_mode = match theme.mode {
            Mode::Light => "Light",
            Mode::Dark => "Dark",
        };
        let reduced = if theme.reduce_motion { "On" } else { "Off" };
        // The theme is what the page is drawn in, so until the file was read, and where
        // the choice is left to the system, it says what is in force.
        let choice = self.selection.value();
        let mode = match choice.map(|choice| choice.mode) {
            Some(Preference::Fixed(Mode::Light)) => "Light".into(),
            Some(Preference::Fixed(Mode::Dark)) => "Dark".into(),
            Some(Preference::Auto) => automatic(in_mode),
            None => in_mode.into(),
        };
        let motion = match choice.map(|choice| choice.reduce_motion) {
            Some(Preference::Fixed(true)) => "On".into(),
            Some(Preference::Fixed(false)) => "Off".into(),
            Some(Preference::Auto) => automatic(reduced),
            None => reduced.into(),
        };
        let facts = column![
            fact(theme, "Version", env!("CARGO_PKG_VERSION")),
            fact(theme, "Theme", &*theme.name),
            fact(theme, "Mode", mode),
            fact(theme, "Reduced motion", motion),
        ];
        let page = column![
            text::secondary(theme, Chrome::Window, env!("CARGO_PKG_DESCRIPTION")),
            container(facts)
                .width(Fill)
                .padding(theme.sizes.popover_padding)
                .style(style::container::card(theme, Chrome::Window)),
        ]
        .spacing(theme.sizes.island_gap);
        column![
            notice::failure(theme, self.selection.error(), Message::Dismiss),
            page,
        ]
        .into()
    }
}

/// A value that the system decides.
fn automatic(value: &str) -> Cow<'static, str> {
    format!("{value} (automatic)").into()
}

/// One line: what it is at the left, its value at the right.
fn fact<'a>(theme: &Theme, name: &'a str, value: impl Into<Cow<'a, str>>) -> Element<'a, Message> {
    let line = row![
        text::secondary(theme, Chrome::Window, name),
        Space::new().width(Fill),
        text::body(theme, Chrome::Window, value.into()),
    ]
    .spacing(theme.sizes.pill_gap)
    .align_y(Center);
    list_row_container(theme, line).into()
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::sync::mpsc::{Receiver, channel};
    use std::thread;
    use std::time::{Duration, Instant};

    use iced::advanced::subscription::into_recipes;
    use iced::futures::executor::block_on;
    use iced::futures::{StreamExt, stream};
    use iced_test::simulator;

    use super::*;

    /// The messages that an open page gets.
    fn follow(page: &About) -> Receiver<Message> {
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
        messages
    }

    fn shows(page: &About, text: &str) -> bool {
        // In dark mode, without reduced motion.
        let theme = Theme::classic(Mode::Dark);
        simulator::simulator(page.view(&theme)).find(text).is_ok()
    }

    /// Runs the page until it shows `text`. The limit is far longer than this takes.
    fn until_shown(page: &mut About, messages: &Receiver<Message>, text: &str) {
        let end = Instant::now() + Duration::from_secs(20);
        while !shows(page, text) {
            let left = end.saturating_duration_since(Instant::now());
            let message = messages
                .recv_timeout(left)
                .unwrap_or_else(|_| panic!("the page does not show {text}"));
            let _ = page.update(message);
        }
    }

    #[test]
    fn the_page_follows_an_edit_of_the_theme_choice() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("theme.toml");
        fs::write(&file, "mode = \"auto\"\n").unwrap();
        let mut page = About::new(&Store::in_dir(dir.path()));
        let messages = follow(&page);
        until_shown(&mut page, &messages, "Dark (automatic)");
        assert!(shows(&page, "Off (automatic)"));

        // The look stays the same, but not the choice.
        fs::write(&file, "mode = \"dark\"\nreduce_motion = \"off\"\n").unwrap();
        until_shown(&mut page, &messages, "Dark");
        assert!(shows(&page, "Off"));
    }

    #[test]
    fn a_broken_theme_choice_is_a_message_that_can_be_dismissed() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("theme.toml"), "mode = \"blue\"\n").unwrap();
        let mut page = About::new(&Store::in_dir(dir.path()));
        let messages = follow(&page);
        let error = "The settings cannot be read: theme.toml: invalid value at `mode`: \
                     expected \"auto\", \"light\" or \"dark\"";
        until_shown(&mut page, &messages, error);
        let _ = page.update(Message::Dismiss);
        assert!(!shows(&page, error));
    }
}
