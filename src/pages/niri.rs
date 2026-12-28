//! The niri page: whether the user's niri config includes the two files that Midgard owns,
//! and the lines to add where it does not. It reads the config through
//! [`ivaldi::niri`] and writes nothing.

#[cfg(test)]
mod tests;

use std::sync::Arc;

use iced::widget::text::Wrapping;
use iced::widget::{Space, column, container, row};
use iced::{Center, Element, Fill, Subscription, Task, clipboard};
use ivaldi::niri::{self, Item, Midgard, Node, Places, Snapshot, State};
use midgard::convert::mono_font;
use midgard::widget::{self, BannerStatus, text};
use midgard::{Chrome, Icon, Theme, style};

use super::{Page, clip};
use crate::focus::focusable;
use crate::notice::banner;

const CHROME: Chrome = Chrome::Window;

/// The most settings that a message names, and the most letters of each name.
const NAMED: usize = 6;
const NAME: usize = 60;

pub struct Niri {
    places: Places,
    /// What the config was at the last look. `None` before the first one.
    found: Option<Arc<Snapshot>>,
}

impl Niri {
    pub fn new(places: &Places) -> Self {
        Self {
            places: places.clone(),
            found: None,
        }
    }

    /// The config that the lines go into: the user's own, also while niri reads the
    /// system's.
    fn target(&self) -> String {
        let found = self.found.as_deref();
        let read = found
            .filter(|found| !found.system)
            .and_then(|found| found.config.clone());
        read.or_else(|| self.places.niri_config.clone())
            .or_else(|| self.places.user_config())
            .map_or_else(
                || "your niri config".to_owned(),
                |path| path.display().to_string(),
            )
    }

    /// What is said when niri reads the system's config, which is not for editing.
    fn system<'a>(&'a self, theme: &Theme) -> Element<'a, Message> {
        let found = self.found.as_deref().filter(|found| found.system);
        let Some(system) = found.and_then(|found| found.config.as_deref()) else {
            return Space::new().into();
        };
        let words = format!(
            "You have no niri config of your own, so niri reads {}. Copy it to {} and add the \
             lines there.",
            system.display(),
            self.target()
        );
        banner(theme, BannerStatus::Info, words)
    }

    /// One of Midgard's files: what niri makes of it, and its line.
    fn part<'a>(&'a self, theme: &'a Theme, file: Midgard) -> Element<'a, Message> {
        let title = match file {
            Midgard::Outputs => "Monitors",
            Midgard::Main => "Input, layout and key bindings",
        };
        let state = self.found.as_deref().map(|found| found.state(file));
        let (status, words) = message(file, state);
        let code = text::body(theme, CHROME, line(file))
            .font(mono_font(theme))
            .width(Fill);
        let code = container(code)
            .width(Fill)
            .padding(theme.sizes.pill_gap)
            .style(style::container::inset(theme, CHROME));
        let copy = Message::Copy(file);
        let button = widget::pill_button(theme, CHROME, "Copy", Some(copy.clone()), false);
        let copy = focusable(theme, CHROME, copy, button);
        // The same widgets in every state, so that the focus stays on its button.
        column![
            widget::section_heading(theme, CHROME, None, title),
            banner(theme, status, words),
            wrapped(theme, place(file, state, &self.target())),
            row![code, copy]
                .spacing(theme.sizes.pill_gap)
                .align_y(Center),
        ]
        .spacing(theme.sizes.pill_gap)
        .into()
    }
}

#[derive(Clone, Debug)]
pub enum Message {
    Found(Arc<Snapshot>),
    /// Put the line of this file on the clipboard.
    Copy(Midgard),
}

impl Page for Niri {
    type Message = Message;

    fn title(&self) -> &str {
        "niri"
    }

    fn icon(&self) -> Option<Icon> {
        Some(Icon::AppWindow)
    }

    fn keywords(&self) -> Vec<&str> {
        vec![
            "overview",
            "include",
            "config.kdl",
            Midgard::Outputs.file_name(),
            Midgard::Main.file_name(),
            "compositor",
            "monitors",
            "key bindings",
        ]
    }

    fn subscription(&self) -> Subscription<Message> {
        Subscription::run_with(self.places.clone(), niri::follow).map(Message::Found)
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Found(found) => self.found = Some(found),
            Message::Copy(file) => return clipboard::write(line(file)),
        }
        Task::none()
    }

    fn view<'a>(&'a self, theme: &'a Theme) -> Element<'a, Message> {
        column![
            wrapped(
                theme,
                "niri follows Midgard's settings only when your niri config includes two files \
                 that Midgard owns. This page only reads your config."
            ),
            self.system(theme),
            self.part(theme, Midgard::Outputs),
            self.part(theme, Midgard::Main),
            wrapped(
                theme,
                "Some settings of yours win wherever the lines are: a layout block in an output \
                 or in a named workspace, and a window rule, win over Midgard's layout."
            ),
        ]
        .spacing(theme.sizes.island_gap)
        .into()
    }
}

/// The line that includes `file`. niri takes the path from the folder of the config.
fn line(file: Midgard) -> String {
    format!("include optional=true \"{}\"", file.file_name())
}

/// The message about `file`.
fn message(file: Midgard, state: Option<&State>) -> (BannerStatus, String) {
    let name = file.file_name();
    match state {
        None => (BannerStatus::Info, "Checking your niri config.".to_owned()),
        Some(State::Included) => (BannerStatus::Success, format!("niri includes {name}.")),
        Some(State::NotIncluded) => {
            let lost = match file {
                Midgard::Outputs => "your monitors do not follow Midgard's settings",
                Midgard::Main => "input, layout and key bindings do not follow Midgard's settings",
            };
            let words = format!("niri does not include {name}, so {lost}.");
            (BannerStatus::Warning, words)
        }
        Some(State::Misplaced(settings)) => {
            let names = list(settings);
            let words = match file {
                Midgard::Outputs => format!(
                    "{name} is included, but these blocks come before the line, so Midgard's \
                     settings for those monitors do not apply: {names}."
                ),
                Midgard::Main => format!(
                    "{name} is included, but these settings come after the line and win over \
                     Midgard's: {names}."
                ),
            };
            (BannerStatus::Warning, words)
        }
        Some(State::Unknown(reason)) => {
            let words = format!("It cannot be told whether niri includes {name}. {reason}");
            (BannerStatus::Danger, words)
        }
    }
}

/// The user's settings after the last line that includes `midgard.kdl`, where a later
/// setting wins over Midgard's. Empty without such a line.
pub(super) fn after_line(items: &[Item]) -> &[Item] {
    let line = items
        .iter()
        .rposition(|item| *item == Item::Include(Midgard::Main));
    line.map_or(&[], |line| &items[line + 1..])
}

/// ` (in x.kdl)` for a setting that is not in the file that niri was given.
pub(super) fn elsewhere(found: &Snapshot, node: &Node) -> String {
    match node.file.file_name() {
        Some(name) if Some(&*node.file) != found.config.as_deref() => {
            format!(" (in {})", name.to_string_lossy())
        }
        _ => String::new(),
    }
}

/// What a page says when niri does not read its settings from `midgard.kdl` at all, or
/// when that cannot be told.
pub(super) fn unfollowed(found: &Snapshot) -> Option<(BannerStatus, String)> {
    let name = Midgard::Main.file_name();
    match found.state(Midgard::Main) {
        State::Included | State::Misplaced(_) => None,
        State::NotIncluded => Some((
            BannerStatus::Warning,
            format!(
                "niri does not include {name}, so the settings on this page have no effect. \
                 The niri page shows the line to add."
            ),
        )),
        State::Unknown(_) => Some((
            BannerStatus::Info,
            format!(
                "It cannot be told whether niri includes {name}, so these settings may have \
                 no effect. The niri page says why."
            ),
        )),
    }
}

/// The names, cut where there are many or long ones.
pub(super) fn list(settings: &[String]) -> String {
    let shown = settings.iter().take(NAMED);
    let shown: Vec<_> = shown.map(|setting| clip(setting, NAME)).collect();
    let mut names = shown.join(", ");
    if let Some(more @ 1..) = settings.len().checked_sub(NAMED) {
        names.push_str(&format!(" and {more} more"));
    }
    names
}

/// The words over the line: what to do with it, or where it belongs.
fn place(file: Midgard, state: Option<&State>, config: &str) -> String {
    let (end, rule) = match file {
        Midgard::Outputs => ("top", "before every `output` block"),
        Midgard::Main => ("end", "after your `input`, `layout` and `binds`"),
    };
    match state {
        Some(State::NotIncluded) => {
            format!("Add this line at the {end} of {config}, {rule}:")
        }
        Some(State::Misplaced(_)) => {
            format!("Move the line to the {end} of {config}, {rule}:")
        }
        _ => format!("The line, which belongs at the {end} of {config}, {rule}:"),
    }
}

/// A quiet line that also breaks inside a word that is too long for it, such as a path.
fn wrapped<'a>(
    theme: &Theme,
    words: impl iced::widget::text::IntoFragment<'a>,
) -> Element<'a, Message> {
    text::secondary(theme, CHROME, words)
        .width(Fill)
        .wrapping(Wrapping::WordOrGlyph)
        .into()
}
