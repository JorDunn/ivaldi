//! The theme editor section: the user's own version of the chosen theme.
//!
//! For a theme that is built in, or that a package installed, it offers to make a copy
//! under a name, which [`Followed::create`] writes and chooses. For a theme file of the
//! user's own it edits that file, and makes no second copy. A name is saved when the user
//! presses Enter or the button, not on each key, because every save restyles every app.
//!
//! # Where the value editors plug in
//!
//! The editors for colors, type, shapes and motion go at the end of [`Editor::view`], after
//! the rows for the name, and only for [`Target::Own`]: that is the one file that may be
//! changed. They save through a method of `Followed<Themes>` beside
//! [`Followed::rename`], so that their saves keep their order with the others and a failed
//! one shows at the top of the page.

use iced::widget::text::{LineHeight, Wrapping};
use iced::widget::{Column, column, text_input};
use iced::{Element, Fill, Task};
use ivaldi::store::{Choice, Event, Followed, Installed, Source, Themes};
use midgard::convert::ui_font;
use midgard::theme::{Mode, PADDINGS, Selection, TypeRole};
use midgard::widget::text::TextTier;
use midgard::widget::{self, text};
use midgard::{Theme, style};

use super::CHROME;
use crate::focus::focusable;

/// The id of the field for the name.
const FIELD: &str = "theme-name";

#[derive(Default)]
pub struct Editor {
    /// What the user typed in the field, and the id of the theme it was typed for.
    draft: Option<(String, String)>,
    /// The id of the theme that a save is running for.
    saving: Option<String>,
    /// What to say about a copy that is not built on the theme it was made from.
    made: Option<Made>,
}

struct Made {
    /// The id of the copy.
    id: String,
    note: String,
}

#[derive(Clone, Debug)]
pub enum Message {
    Typed(String),
    /// Enter in the field, or the button.
    Submit,
    Created(Event<Vec<Installed>>, Event<Selection>),
    Renamed(Event<Vec<Installed>>),
}

/// What the section can do with the chosen theme.
enum Target<'a> {
    Own {
        name: &'a str,
    },
    Copy {
        name: &'a str,
        /// The name of the theme that the chosen one extends.
        base: Option<&'a str>,
        linked: bool,
    },
}

/// The chosen theme, if it can be used.
fn target<'a>(themes: &'a [Installed], chosen: &str) -> Option<Target<'a>> {
    let installed = themes.iter().find(|theme| theme.id == chosen)?;
    let name = |theme: &'a Installed| {
        let looks = theme.looks.as_ref().ok()?;
        Some(looks.in_mode(Mode::Light).name.as_str())
    };
    let own = name(installed)?;
    Some(match installed.source {
        Source::Own => Target::Own { name: own },
        source => Target::Copy {
            name: own,
            base: installed.base.as_deref().map(|id| {
                let base = themes.iter().find(|theme| theme.id == id);
                base.and_then(name).unwrap_or(id)
            }),
            linked: source == Source::Linked,
        },
    })
}

impl Target<'_> {
    /// What the field holds before the user types.
    fn suggestion(&self) -> String {
        match self {
            Self::Own { name } => (*name).to_owned(),
            Self::Copy { name, .. } => format!("My {name}"),
        }
    }
}

impl Editor {
    /// Whether a save that the section asked for still runs.
    pub fn saving(&self) -> bool {
        self.saving.is_some()
    }

    fn text(&self, chosen: &str, target: &Target) -> String {
        match &self.draft {
            Some((id, text)) if id == chosen => text.clone(),
            _ => target.suggestion(),
        }
    }

    /// The name that the button would save, if it can save one.
    fn name(&self, chosen: &str, target: &Target) -> Option<String> {
        let text = self.text(chosen, target);
        let name = text.trim();
        let same = matches!(target, Target::Own { name: old } if *old == name);
        (!name.is_empty() && !same && !self.saving()).then(|| name.to_owned())
    }

    pub fn update(
        &mut self,
        message: Message,
        selection: &mut Followed<Choice>,
        themes: &mut Followed<Themes>,
    ) -> Task<Message> {
        match message {
            Message::Typed(text) => {
                if let Some(chosen) = selection.value() {
                    self.draft = Some((chosen.theme.clone(), text));
                }
            }
            Message::Submit => return self.submit(selection, themes),
            Message::Created(new, choice) => {
                themes.update(new);
                selection.update(choice);
                let from = self.saving.take();
                let chosen = selection.value().map(|chosen| chosen.theme.clone());
                // The copy was made and chosen.
                if chosen != from && themes.error().is_none() && selection.error().is_none() {
                    self.draft = None;
                    if let Some(made) = &mut self.made {
                        made.id = chosen.unwrap_or_default();
                    }
                } else {
                    self.made = None;
                }
            }
            Message::Renamed(new) => {
                themes.update(new);
                // The field shows what the file says, unless the user went on to type
                // for another theme.
                let renamed = self.saving.take();
                if self.draft.as_ref().map(|(id, _)| id) == renamed.as_ref() {
                    self.draft = None;
                }
            }
        }
        Task::none()
    }

    fn submit(
        &mut self,
        selection: &mut Followed<Choice>,
        themes: &mut Followed<Themes>,
    ) -> Task<Message> {
        let Some(chosen) = selection.value().map(|chosen| chosen.theme.clone()) else {
            return Task::none();
        };
        let Some(target) = themes.value().and_then(|themes| target(themes, &chosen)) else {
            return Task::none();
        };
        let Some(name) = self.name(&chosen, &target) else {
            return Task::none();
        };
        match target {
            Target::Own { .. } => {
                self.saving = Some(chosen.clone());
                themes.rename(chosen, name).map(Message::Renamed)
            }
            Target::Copy {
                name: picked, base, ..
            } => {
                self.made = base.map(|base| Made {
                    id: String::new(),
                    note: format!(
                        "Your copy of {picked} is built on {base} and holds the changes of \
                         {picked}, so it looks the same. Later changes to {picked} will not \
                         reach it."
                    ),
                });
                self.saving = Some(chosen.clone());
                themes
                    .create(selection, chosen, name)
                    .map(|(themes, choice)| Message::Created(themes, choice))
            }
        }
    }

    pub fn view<'a>(
        &'a self,
        theme: &'a Theme,
        chosen: &str,
        themes: &'a [Installed],
    ) -> Element<'a, Message> {
        let section = column![widget::section_heading(theme, CHROME, None, "Your theme")]
            .spacing(theme.sizes.pill_gap);
        let Some(target) = target(themes, chosen) else {
            let why = "The chosen theme cannot be used, so it cannot be copied or changed. \
                       Choose another one.";
            return section.push(words(theme, why.to_owned())).into();
        };
        let (button, explanation) = match &target {
            Target::Own { .. } => (
                "Save name",
                "This is your own theme. A new name is saved with Enter or with the button."
                    .to_owned(),
            ),
            Target::Copy { name, base, linked } => {
                let mut says = if *linked {
                    format!(
                        "{name} is a link to a file outside your themes folder, so it is not \
                         changed here. "
                    )
                } else {
                    String::new()
                };
                says.push_str(&match base {
                    Some(base) => format!(
                        "{name} is built on {base}, and a theme cannot be built on it. Your \
                         copy is built on {base} too, with the changes of {name}, so it looks \
                         the same. Later changes to {name} will not reach it."
                    ),
                    None => format!(
                        "Makes a theme of your own that starts as {name}, and uses it. \
                         Nothing looks different."
                    ),
                });
                ("Make my copy", says)
            }
        };
        let text = self.text(chosen, &target);
        let empty = text.trim().is_empty();
        let ready = self.name(chosen, &target).is_some();
        let press = widget::pill_button(
            theme,
            CHROME,
            button,
            ready.then_some(Message::Submit),
            false,
        );
        let press: Element<'a, Message> = if ready {
            focusable(theme, CHROME, Message::Submit, press)
        } else {
            press
        };
        let made = self.made.as_ref().filter(|made| made.id == chosen);
        let label = text::role(
            theme,
            CHROME,
            TypeRole::BodyStrong,
            TextTier::Primary,
            "Name",
        );
        let rows: Column<'a, Message> = section
            .push(label)
            // Not a settings row: that gives a control half of its width, which is too
            // little to read a name in. The button is under the field for the same reason.
            .push(field(theme, &text))
            // The notes come after the field: iced knows it by its place.
            .push(empty.then(|| words(theme, "Give the theme a name.".to_owned())))
            .push(press)
            .push(words(theme, explanation))
            .push(made.map(|made| words(theme, made.note.clone())));
        rows.into()
    }
}

fn words<'a>(theme: &Theme, says: String) -> iced::widget::Text<'a> {
    text::secondary(theme, CHROME, says)
        .width(Fill)
        .wrapping(Wrapping::WordOrGlyph)
}

/// The field for the theme's name.
fn field<'a>(theme: &Theme, name: &str) -> Element<'a, Message> {
    let body = theme.typography.role(TypeRole::Body).size;
    let line = LineHeight::default().to_absolute(body.into()).0;
    let above = (theme.sizes.hit_target_bar - line) / 2.0;
    text_input("Name", name)
        .id(FIELD)
        .on_input(Message::Typed)
        .on_submit(Message::Submit)
        .font(ui_font(theme))
        .size(body)
        .padding([above.max(0.0), PADDINGS.strip[1]])
        .width(Fill)
        .style(style::text_input::rest(theme, CHROME))
        .into()
}
