//! Messages inside a page.

use iced::widget::{Space, container};
use iced::{Element, Padding};
use ivaldi::store::Error;
use midgard::widget::{self, Banner, BannerStatus};
use midgard::{Chrome, Theme};

/// What went wrong with the settings that a page shows, with a button that sends
/// `on_dismiss`. Nothing when `error` is `None`.
///
/// Put it at the top of the page, in a column without spacing: it brings its own gap. Keep
/// it there also without an error, because iced knows the widgets after it by their place.
pub fn failure<'a, M: Clone + 'a>(
    theme: &Theme,
    error: Option<&Error>,
    on_dismiss: M,
) -> Element<'a, M> {
    let Some(error) = error else {
        return Space::new().into();
    };
    let banner = Banner {
        status: BannerStatus::Danger,
        text: error.to_string().into(),
        action: None,
        on_dismiss: Some(on_dismiss),
    };
    container(widget::banner(theme, Chrome::Window, banner))
        .padding(Padding::ZERO.bottom(theme.sizes.island_gap))
        .into()
}

/// A message without buttons, so it takes no focus.
pub fn banner<'a, M: Clone + 'a>(
    theme: &Theme,
    status: BannerStatus,
    words: String,
) -> Element<'a, M> {
    let banner = Banner {
        status,
        text: words.into(),
        action: None,
        on_dismiss: None,
    };
    widget::banner(theme, Chrome::Window, banner)
}
