//! The About page: the app's version and the theme in use.

use std::convert::Infallible;

use iced::widget::{Space, column, container, row};
use iced::{Center, Element, Fill};
use midgard::theme::Mode;
use midgard::widget::{list_row_container, text};
use midgard::{Chrome, Icon, Theme, style};

use super::Page;

pub struct About;

impl Page for About {
    type Message = Infallible;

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
            "midgard",
            env!("CARGO_PKG_NAME"),
        ]
    }

    fn view<'a>(&'a self, theme: &'a Theme) -> Element<'a, Infallible> {
        let mode = match theme.mode {
            Mode::Light => "Light",
            Mode::Dark => "Dark",
        };
        let facts = column![
            fact(theme, "Version", env!("CARGO_PKG_VERSION")),
            fact(theme, "Theme", &theme.name),
            fact(theme, "Mode", mode),
        ];
        column![
            text::secondary(theme, Chrome::Window, env!("CARGO_PKG_DESCRIPTION")),
            container(facts)
                .width(Fill)
                .padding(theme.sizes.popover_padding)
                .style(style::container::card(theme, Chrome::Window)),
        ]
        .spacing(theme.sizes.island_gap)
        .into()
    }
}

/// One line: what it is at the left, its value at the right.
fn fact<'a>(theme: &Theme, name: &'a str, value: &'a str) -> Element<'a, Infallible> {
    let line = row![
        text::secondary(theme, Chrome::Window, name),
        Space::new().width(Fill),
        text::body(theme, Chrome::Window, value),
    ]
    .spacing(theme.sizes.pill_gap)
    .align_y(Center);
    list_row_container(theme, line).into()
}
