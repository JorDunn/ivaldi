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
//!
//! iced knows the control with the focus by its place. So the section has its controls and
//! texts in the same places in every state: see [`Editor::view`].

use iced::widget::text::{LineHeight, Wrapping};
use iced::widget::{Column, Space, column, text_input};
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
    /// The id of the theme that a save is running for, and the name that it saves.
    saving: Option<(String, String)>,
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
    /// The id is that of the copy, if its file was written.
    Created(Option<String>, Event<Vec<Installed>>, Event<Selection>),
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

    /// Forgets what was typed once it says what the file says, so that the field follows
    /// the file again. Not while a save runs: the file is about to say something else.
    pub fn settle(&mut self, selection: &Followed<Choice>, themes: &Followed<Themes>) {
        if self.saving() {
            return;
        }
        let Some((id, text)) = &self.draft else {
            return;
        };
        let chosen = selection.value().map(|chosen| &chosen.theme);
        let target = themes.value().and_then(|themes| target(themes, id));
        if chosen == Some(id) && target.is_some_and(|target| target.suggestion() == *text) {
            self.draft = None;
        }
    }

    pub fn update(
        &mut self,
        message: Message,
        selection: &mut Followed<Choice>,
        themes: &mut Followed<Themes>,
    ) -> Task<Message> {
        match message {
            Message::Typed(text) => {
                // With no theme to edit the field shows nothing of what is typed, so it
                // must not take the place of a name that was typed before.
                let chosen = selection.value().map(|chosen| &chosen.theme);
                if let (Some(chosen), Some(themes)) = (chosen, themes.value())
                    && target(themes, chosen).is_some()
                {
                    self.draft = Some((chosen.clone(), text));
                }
            }
            Message::Submit => return self.submit(selection, themes),
            Message::Created(copy, new, choice) => {
                themes.update(new);
                selection.update(choice);
                let saved = self.saving.take();
                match (copy, saved) {
                    (Some(copy), Some((picked, name))) => {
                        if let Some(made) = &mut self.made {
                            made.id.clone_from(&copy);
                        }
                        // Still `picked` while the save of another part of the choice,
                        // such as the mode, has not answered.
                        let moved = selection.error().is_none()
                            && selection.value().is_some_and(|chosen| {
                                chosen.theme == copy || chosen.theme == picked
                            });
                        self.take_saved(&picked, &name, moved, &copy);
                    }
                    _ => self.made = None,
                }
            }
            Message::Renamed(new) => {
                themes.update(new);
                if let Some((id, name)) = self.saving.take() {
                    self.take_saved(&id, &name, false, &id);
                }
            }
        }
        self.settle(selection, themes);
        Task::none()
    }

    /// The save of `name` for the theme `id` has ended. The field then shows what the file
    /// says. What the user typed since is kept, and goes with them to a `copy` that is now
    /// chosen.
    fn take_saved(&mut self, id: &str, name: &str, moved: bool, copy: &str) {
        match &mut self.draft {
            Some((of, text)) if of == id && text.trim() == name => self.draft = None,
            Some((of, _)) if of == id && moved => copy.clone_into(of),
            _ => {}
        }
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
                self.saving = Some((chosen.clone(), name.clone()));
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
                self.saving = Some((chosen.clone(), name.clone()));
                themes
                    .create(selection, chosen, name)
                    .map(|(copy, themes, choice)| Message::Created(copy, themes, choice))
            }
        }
    }

    /// The section has the same controls in the same places whatever the theme is and
    /// whatever runs: iced knows the control with the focus by its place, so one that came
    /// or went would take the focus with it. Text that is not always there is a space when
    /// it is not, and a button with nothing to do is still a stop.
    pub fn view<'a>(
        &'a self,
        theme: &'a Theme,
        chosen: &str,
        themes: &'a [Installed],
    ) -> Element<'a, Message> {
        let target = target(themes, chosen);
        let (button, explanation) = explain(target.as_ref());
        let text = target
            .as_ref()
            .map(|target| self.text(chosen, target))
            .unwrap_or_default();
        let empty = target.is_some() && text.trim().is_empty();
        let ready = target
            .as_ref()
            .is_some_and(|target| self.name(chosen, target).is_some());
        let press = widget::pill_button(
            theme,
            CHROME,
            button,
            ready.then_some(Message::Submit),
            false,
        );
        let made = self.made.as_ref().filter(|made| made.id == chosen);
        let label = text::role(
            theme,
            CHROME,
            TypeRole::BodyStrong,
            TextTier::Primary,
            "Name",
        );
        let section: Column<'a, Message> = column![
            widget::section_heading(theme, CHROME, None, "Your theme"),
            label,
            // Not a settings row: that gives a control half of its width, which is too
            // little to read a name in. The button is under the field for the same reason.
            field(theme, &text),
            focusable(theme, CHROME, Message::Submit, press),
            or_space(empty.then(|| words(theme, "Give the theme a name.".to_owned()))),
            words(theme, explanation),
            or_space(made.map(|made| words(theme, made.note.clone()))),
        ];
        section.spacing(theme.sizes.pill_gap).into()
    }
}

/// The label of the button, and what the section says about the chosen theme.
fn explain(target: Option<&Target>) -> (&'static str, String) {
    match target {
        None => (
            "Make my copy",
            "The chosen theme cannot be used, so it cannot be copied or changed. Choose \
             another one."
                .to_owned(),
        ),
        Some(Target::Own { .. }) => (
            "Save name",
            "This is your own theme. A new name is saved with Enter or with the button.".to_owned(),
        ),
        Some(Target::Copy { name, base, linked }) => {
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
                    "{name} is built on {base}, and a theme cannot be built on it. Your copy \
                     is built on {base} too, with the changes of {name}, so it looks the \
                     same. Later changes to {name} will not reach it."
                ),
                None => format!(
                    "Makes a theme of your own that starts as {name}, and uses it. Nothing \
                     looks different."
                ),
            });
            ("Make my copy", says)
        }
    }
}

/// The text, or else a space that keeps its place in the section.
fn or_space<'a>(text: Option<iced::widget::Text<'a>>) -> Element<'a, Message> {
    text.map_or_else(|| Space::new().into(), Element::from)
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
