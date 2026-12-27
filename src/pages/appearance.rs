//! The Appearance page: the theme, light or dark, reduced motion, and the user's own
//! version of the theme, which [`editor`] does.

mod editor;

use iced::advanced::widget::operation::Focusable;
use iced::advanced::widget::{Id, Operation, operate};
use iced::keyboard::key::Named;
use iced::widget::text::Wrapping;
use iced::widget::{Space, button, column, container, row};
use iced::{Center, Element, Fill, Rectangle, Subscription, Task};
use ivaldi::store::{Choice, Event, Followed, Installed, Store, Themes};
use midgard::convert::ColorExt;
use midgard::style::container::{DashState, Indicator};
use midgard::theme::{Mode, Preference, Selection};
use midgard::widget::{self, SettingsRow, text};
use midgard::{Chrome, Icon, Theme, style};

use self::editor::Editor;
use super::Page;
use crate::focus::focusable;
use crate::notice;

const CHROME: Chrome = Chrome::Window;

/// The id of the part of the page with the mode and the motion.
const LOOK: &str = "appearance-look";

/// Marks the chosen theme when it cannot be used. A theme that can is marked by its fill.
const CHOSEN: &str = "Chosen theme, which cannot be used";

const MODES: [(Preference<Mode>, &str); 3] = [
    (Preference::Auto, "Automatic"),
    (Preference::Fixed(Mode::Light), "Light"),
    (Preference::Fixed(Mode::Dark), "Dark"),
];

const MOTIONS: [(Preference<bool>, &str); 3] = [
    (Preference::Auto, "Automatic"),
    (Preference::Fixed(true), "On"),
    (Preference::Fixed(false), "Off"),
];

pub struct Appearance {
    selection: Followed<Choice>,
    themes: Followed<Themes>,
    editor: Editor,
}

impl Appearance {
    pub fn new(store: &Store) -> Self {
        Self {
            selection: store.selection(),
            themes: store.themes(),
            editor: Editor::default(),
        }
    }
}

#[derive(Clone, Debug)]
pub enum Message {
    Selection(Event<Selection>),
    Themes(Event<Vec<Installed>>),
    Editor(editor::Message),
    /// Use the theme with this id.
    Theme(String),
    Mode(Preference<Mode>),
    Motion(Preference<bool>),
    /// The user has read the message.
    Dismiss,
}

impl Page for Appearance {
    type Message = Message;

    fn title(&self) -> &str {
        "Appearance"
    }

    fn icon(&self) -> Option<Icon> {
        Some(Icon::Sun)
    }

    fn keywords(&self) -> Vec<&str> {
        vec![
            "theme",
            "mode",
            "light",
            "dark",
            "automatic",
            "color",
            "reduced motion",
            "animation",
            "editor",
            "copy",
            "rename",
        ]
    }

    fn subscription(&self) -> Subscription<Message> {
        Subscription::batch([
            self.selection.events().map(Message::Selection),
            self.themes.events().map(Message::Themes),
        ])
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        let chosen = self.selection.value();
        let save = match message {
            Message::Selection(event) => {
                self.selection.update(event);
                self.editor.settle(&self.selection, &self.themes);
                return Task::none();
            }
            Message::Themes(event) => {
                self.themes.update(event);
                self.editor.settle(&self.selection, &self.themes);
                return Task::none();
            }
            Message::Editor(message) => {
                let task = self
                    .editor
                    .update(message, &mut self.selection, &mut self.themes);
                return task.map(Message::Editor);
            }
            Message::Dismiss => {
                // The one that is shown.
                if self.selection.error().is_some() {
                    self.selection.dismiss();
                } else {
                    self.themes.dismiss();
                }
                // The message is gone with the button that had the focus.
                if self.selection.error().or(self.themes.error()).is_none() {
                    return operate(FocusFirst::new(LOOK)).discard();
                }
                return Task::none();
            }
            // What is chosen already is not a change, so nothing is saved.
            Message::Theme(id) if chosen.is_some_and(|chosen| chosen.theme != id) => self
                .selection
                .save(move |choice| choice.theme.clone_from(&id)),
            Message::Mode(mode) if chosen.is_some_and(|chosen| chosen.mode != mode) => {
                self.selection.save(move |choice| choice.mode = mode)
            }
            Message::Motion(motion)
                if chosen.is_some_and(|chosen| chosen.reduce_motion != motion) =>
            {
                self.selection
                    .save(move |choice| choice.reduce_motion = motion)
            }
            Message::Theme(_) | Message::Mode(_) | Message::Motion(_) => return Task::none(),
        };
        save.map(Message::Selection)
    }

    fn view<'a>(&'a self, theme: &'a Theme) -> Element<'a, Message> {
        let error = self.selection.error().or_else(|| self.themes.error());
        let body: Element<'a, Message> = match self.selection.value() {
            Some(chosen) => {
                let themes = column![
                    widget::section_heading(theme, CHROME, None, "Theme"),
                    self.theme_list(theme, &chosen.theme),
                ]
                .spacing(theme.sizes.pill_gap);
                let editor = self.themes.value().map(|installed| {
                    let section = self.editor.view(theme, &chosen.theme, installed);
                    section.map(Message::Editor)
                });
                column![container(look(theme, chosen)).id(LOOK), themes]
                    .push(editor)
                    .spacing(theme.sizes.island_gap)
                    .into()
            }
            // Nothing to show until the file was read.
            None => Space::new().into(),
        };
        column![notice::failure(theme, error, Message::Dismiss), body].into()
    }
}

impl Appearance {
    /// Every installed theme, and the chosen one also when it is not installed.
    fn theme_list<'a>(&'a self, theme: &'a Theme, chosen: &'a str) -> Element<'a, Message> {
        let Some(themes) = self.themes.value() else {
            return Space::new().into();
        };
        let mut list = column![].spacing(theme.sizes.pill_gap);
        for installed in themes {
            let id = installed.id.as_str();
            list = list.push(match &installed.looks {
                Ok(looks) => tile(theme, id, looks.in_mode(theme.mode), id == chosen),
                Err(reason) => unusable(theme, id, reason.to_string(), id == chosen),
            });
        }
        if themes.iter().all(|installed| installed.id != chosen) {
            let reason = format!("no theme with id `{chosen}` was found");
            list = list.push(unusable(theme, chosen, reason, true));
        }
        list.into()
    }
}

/// Gives the focus to the first control in the container with the id `target`.
struct FocusFirst {
    target: Id,
    /// The container that was just met is the target, so its content comes next.
    entering: bool,
    inside: bool,
    given: bool,
}

impl FocusFirst {
    fn new(target: &'static str) -> Self {
        Self {
            target: target.into(),
            entering: false,
            inside: false,
            given: false,
        }
    }
}

impl Operation for FocusFirst {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
        let outer = self.inside;
        self.inside |= std::mem::take(&mut self.entering);
        operate(self);
        self.inside = outer;
    }

    fn container(&mut self, id: Option<&Id>, _bounds: Rectangle) {
        self.entering = id == Some(&self.target);
    }

    fn focusable(&mut self, _id: Option<&Id>, _bounds: Rectangle, state: &mut dyn Focusable) {
        if self.inside && !self.given {
            self.given = true;
            state.focus();
        } else {
            state.unfocus();
        }
    }
}

/// Light or dark, and reduced motion.
fn look<'a>(theme: &'a Theme, chosen: &Selection) -> Element<'a, Message> {
    let mode = widget::settings_row(
        theme,
        CHROME,
        SettingsRow {
            label: "Mode".into(),
            help: Some("Automatic follows the system".into()),
            ..SettingsRow::default()
        },
        segments(theme, &MODES, &chosen.mode, Message::Mode),
    );
    let motion = widget::settings_row(
        theme,
        CHROME,
        SettingsRow {
            label: "Reduced motion".into(),
            help: Some("Automatic follows the system".into()),
            ..SettingsRow::default()
        },
        segments(theme, &MOTIONS, &chosen.reduce_motion, Message::Motion),
    );
    widget::settings_group(theme, CHROME, "Look", [mode, motion])
}

/// A segmented row that is one stop of the Tab key: Left and Right choose.
fn segments<'a, T>(
    theme: &Theme,
    options: &'static [(T, &'static str)],
    selected: &T,
    on_select: fn(T) -> Message,
) -> Element<'a, Message>
where
    T: Clone + PartialEq + 'static,
{
    let at = options.iter().position(|(value, _)| value == selected);
    let control = widget::segmented_row(theme, CHROME, options, selected, on_select);
    widget::focus_stop(theme, CHROME, control, move |key| {
        let next = match key {
            Named::ArrowLeft => at?.checked_sub(1)?,
            Named::ArrowRight => at? + 1,
            _ => return None,
        };
        options.get(next).map(|(value, _)| on_select(value.clone()))
    })
}

/// A theme that can be chosen: its preview and its name.
fn tile<'a>(theme: &Theme, id: &'a str, looks: &'a Theme, chosen: bool) -> Element<'a, Message> {
    let mut name = text::body(theme, CHROME, looks.name.as_str());
    let mut under = text::secondary(theme, CHROME, id);
    if chosen {
        let on_selection = theme.ground(CHROME).interaction.on_selection.into_iced();
        name = name.color(on_selection);
        under = under.color(on_selection);
    }
    let words = column![wrapped(name), wrapped(under)].spacing(theme.sizes.gap_tight);
    let line = row![preview(looks), words.width(Fill)]
        .spacing(theme.sizes.island_gap)
        .align_y(Center);
    let choose = Message::Theme(id.to_owned());
    let tile = button(line)
        .width(Fill)
        .padding(theme.sizes.pill_gap)
        .style(style::button::selection_tile(theme, CHROME, chosen, false))
        .on_press(choose.clone());
    focusable(theme, CHROME, choose, tile)
}

/// A theme that cannot be chosen, with the reason. It is no button. It is a Tab stop that
/// does nothing, so that the keyboard scrolls to it.
fn unusable<'a>(theme: &Theme, id: &'a str, reason: String, chosen: bool) -> Element<'a, Message> {
    let off = theme.ground(CHROME).text.disabled.into_iced();
    let words = column![
        wrapped(text::body(theme, CHROME, id).color(off)),
        wrapped(text::secondary(theme, CHROME, reason)),
    ]
    .push(chosen.then(|| text::body(theme, CHROME, CHOSEN)))
    .spacing(theme.sizes.gap_tight);
    let entry = container(words).width(Fill).padding(theme.sizes.pill_gap);
    widget::focus_stop(theme, CHROME, entry, |_| None)
}

/// A line that also breaks inside a word that is too long for it.
fn wrapped(line: iced::widget::Text<'_>) -> iced::widget::Text<'_> {
    line.width(Fill).wrapping(Wrapping::WordOrGlyph)
}

/// A small piece of a window in the theme's own colors: its text, a card, its accent and the three
/// category colors.
fn preview<'a>(looks: &Theme) -> Element<'a, Message> {
    let size = looks.sizes.dash_height;
    let marks = row![
        widget::dot(size, style::container::badge(looks, CHROME)),
        widget::dot(
            size,
            style::container::dash(looks, CHROME, DashState::Focused)
        ),
        mark(looks, Indicator::Category(1)),
        mark(looks, Indicator::Category(2)),
        mark(looks, Indicator::Category(3)),
    ]
    .spacing(looks.sizes.gap_tight);
    let card = container(marks)
        .padding(looks.sizes.gap_tight)
        .style(style::container::card(looks, CHROME));
    let window = row![text::body(looks, CHROME, "Aa"), card]
        .spacing(looks.sizes.pill_gap)
        .align_y(Center);
    container(window)
        .padding(looks.sizes.pill_gap)
        .style(style::container::surface(looks, CHROME))
        .into()
}

fn mark<'a>(looks: &Theme, kind: Indicator) -> Element<'a, Message> {
    widget::dot(
        looks.sizes.dash_height,
        style::container::indicator(looks, CHROME, kind),
    )
}

#[cfg(test)]
mod tests;
