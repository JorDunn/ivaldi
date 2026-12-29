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
//! changed. [`values`] is what they share: the value that a control shows, when it is saved
//! through [`Followed::change`], how it is reset, and where a failed save shows.
//! [`colors`] is the first of them, [`types`] the one for fonts and type sizes,
//! [`shapes`] the one for corners, strokes and shadows, and [`motion`] the one for
//! transitions. What their rows share is here too:
//! what a row knows ([`Row`]) and says about where its value comes from ([`origin`]), a row
//! with its Reset button ([`line`]) and its failed save ([`noted`]), a part that opens
//! ([`opener`]), and a slider for a number ([`number_control`]) inside its [`Range`]. [`rows`]
//! moves a control under the words of its row in a narrow window.
//!
//! iced knows the control with the focus by its place. So the section has its controls and
//! texts in the same places in every state: see [`Editor::view`].

mod colors;
mod motion;
mod rows;
mod shapes;
mod types;
pub mod values;

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fmt::Display;

use iced::keyboard::key::Named;
use iced::widget::Id;
use iced::widget::text::{LineHeight, Wrapping};
use iced::widget::{Column, Space, column, container, row, slider, text_input};
use iced::{Center, Element, Fill, Task};
use ivaldi::store::{
    Choice, Error, Event, Followed, From, Installed, Key, Source, Themes, Written,
};
use midgard::convert::ui_font;
use midgard::fonts::FontFamilies;
use midgard::theme::{Mode, PADDINGS, Selection, TypeRole};
use midgard::widget::text::TextTier;
use midgard::widget::{self, SettingsRow, text};
use midgard::{Theme, style};
use toml::Value;

pub use self::colors::Section;
pub use self::shapes::Part;
use self::values::Values;
use super::CHROME;
use crate::focus::{focus_in, focusable, on_vanish, restore, reveal};
use crate::notice;

/// The id of the field for the name.
const FIELD: &str = "theme-name";
/// The id of the part of the section with the name.
const NAME: &str = "theme-name-part";
/// The id of the message about a failed save.
const FAILURE: &str = "theme-value-failure";

#[derive(Default)]
pub struct Editor {
    /// What the user typed in the field, and the id of the theme it was typed for.
    draft: Option<(String, String)>,
    /// The id of the theme that a save is running for, and the name that it saves.
    saving: Option<(String, String)>,
    /// What to say about a copy that is not built on the theme it was made from.
    made: Option<Made>,
    /// The values of the theme file that are being changed.
    values: Values,
    /// The sections of colors that are open.
    open: BTreeSet<Section>,
    /// The type roles that are open.
    open_roles: HashSet<TypeRole>,
    /// The corners, strokes and grounds that are open.
    open_shapes: BTreeSet<Part>,
    /// The transitions that are open, by name.
    open_motion: BTreeSet<&'static str>,
    /// The shadows that were taken away, by theme and key, to be given back.
    shadows: BTreeMap<(String, Key), Value>,
    /// The installed font families, once they were read.
    fonts: Option<FontFamilies>,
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
    /// Open or close a section of colors.
    Toggle(Section),
    /// Open or close a type role.
    ToggleRole(TypeRole),
    /// Open or close the corners, the strokes or the shadows of a ground.
    ToggleShapes(Part),
    /// Open or close the transition of this name.
    ToggleMotion(&'static str),
    Fonts(FontFamilies),
    /// The user chose a value in the theme with the id `theme`.
    Set {
        theme: String,
        key: Key,
        value: Value,
    },
    /// Take the value out of the user's file.
    Reset {
        theme: String,
        key: Key,
    },
    Values(values::Message),
    /// The user has read the message about a failed save.
    DismissFailure,
    /// The control with the focus may have gone away.
    Lost,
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

/// What the files of the theme with this id say, if it is the user's own and loads.
fn written<'a>(themes: &'a Followed<Themes>, id: &str) -> Option<&'a Written> {
    let installed = themes.value()?.iter().find(|theme| theme.id == id)?;
    installed.written.as_deref()
}

/// What a row needs to know about its value.
struct Row {
    key: Key,
    /// Whether the user's file writes the key.
    in_file: bool,
    /// What the apps draw.
    drawn: Value,
    /// Whether the theme still loads without what the user's file writes for the key.
    resettable: bool,
}

/// Where the value in force comes from, in words.
fn origin(written: &Written, key: &Key, mine: Option<bool>, has_default: bool) -> String {
    let (from, value) = written.source(key);
    let palette = value
        .and_then(Value::as_str)
        .filter(|value| value.starts_with('@'))
        .map(|name| format!(", the palette color {name}"));
    let from = match (mine, from) {
        // What waits to be saved.
        (Some(true), _) => return "Set in your theme".to_owned(),
        (_, From::Own) => "Set in your theme".to_owned(),
        (_, From::Base(base)) => format!("From {base}"),
        (_, From::Ground { ground, base: None }) => {
            format!("From the ground {ground} in your theme")
        }
        (
            _,
            From::Ground {
                ground,
                base: Some(base),
            },
        ) => format!("From the ground {ground} of {base}"),
        (_, From::Derived) if has_default => "Midgard's own value".to_owned(),
        (_, From::Derived) => "Worked out from other colors".to_owned(),
    };
    from + palette.as_deref().unwrap_or_default()
}

/// What the row of `key` knows, whichever editor has it.
fn row_of(written: &Written, key: &Key) -> Option<Row> {
    colors::row_of(written, key)
        .or_else(|| types::row_of(written, key))
        .or_else(|| shapes::row_of(written, key))
        .or_else(|| motion::row_of(written, key))
}

/// The id of the part of the page with the row of `key`.
fn row_id_of(key: &Key) -> String {
    if shapes::is_shape(key) {
        shapes::row_id(key)
    } else if types::is_type(key) {
        types::row_id(key)
    } else if motion::is_motion(key) {
        motion::row_id(key)
    } else {
        colors::first_row_id(key)
    }
}

/// The limits of a number, and what one press of an arrow key changes.
#[derive(Clone, Copy)]
struct Range {
    min: f64,
    max: f64,
    step: f64,
    /// A value far over `max`, which is one more step of the slider.
    beyond: Option<f64>,
}

/// A number as a theme file would have it: a whole one without a point.
fn number(value: f64) -> Value {
    // Takes off what the steps of a slider add in the last places.
    let value = (value * 10_000.0).round() / 10_000.0;
    if value.fract() == 0.0 {
        Value::Integer(value as i64)
    } else {
        Value::Float(value)
    }
}

fn as_number(value: &Value) -> Option<f64> {
    value
        .as_float()
        .or_else(|| value.as_integer().map(|whole| whole as f64))
}

/// A number of the theme, without the places that widening from `f32` adds.
fn exact(value: f32) -> Value {
    number(value.to_string().parse().unwrap_or(f64::from(value)))
}

/// `value` as a number inside `range`. `None` for what is not a finite number.
fn limited(
    Range {
        min, max, beyond, ..
    }: Range,
    value: &Value,
) -> Option<Value> {
    let chosen = as_number(value).filter(|chosen| chosen.is_finite())?;
    Some(number(chosen.clamp(min, beyond.unwrap_or(max))))
}

/// A slider for a number, which is one stop of the Tab key, and the number beside it.
fn number_control(
    theme: &Theme,
    Range {
        min,
        max,
        step,
        beyond,
    }: Range,
    now: Option<f64>,
    unit: &'static str,
    set: impl Fn(Value) -> Message + Clone + 'static,
) -> Element<'static, Message> {
    let now = now.unwrap_or(min);
    // The slider counts in steps, so that it lands on round numbers.
    let at = move |value: f64| (value / step).round() as i32;
    let last = at(max) + i32::from(beyond.is_some());
    let position = if now > max { last } else { at(now.max(min)) };
    let by_slider = set.clone();
    let control = slider(at(min)..=last, position, move |steps| {
        let value = beyond.filter(|_| steps > at(max));
        by_slider(number(value.unwrap_or_else(|| f64::from(steps) * step)))
    })
    .width(Fill)
    .style(style::slider::rest(theme, CHROME));
    let control = widget::focus_stop(theme, CHROME, control, move |key| {
        let next = match key {
            Named::ArrowLeft | Named::ArrowDown => now - step,
            Named::ArrowRight | Named::ArrowUp => now + step,
            Named::PageDown => now - 10.0 * step,
            Named::PageUp => now + 10.0 * step,
            Named::Home => min,
            Named::End => beyond.unwrap_or(max),
            _ => return None,
        };
        // From over `max` a step down comes to `max`, and a step up goes beyond it.
        let next = match next {
            next if next <= max => next.max(min),
            next if next < now => max,
            _ => beyond.unwrap_or(max),
        };
        Some(set(number(next)))
    });
    let says = match number(now) {
        Value::Integer(whole) => format!("{whole}{unit}"),
        other => format!("{}{unit}", as_number(&other).unwrap_or_default()),
    };
    row![control, text::secondary(theme, CHROME, says)]
        .spacing(theme.sizes.pill_gap)
        .align_y(Center)
        .into()
}

/// What the rows of an editor are drawn from.
#[derive(Clone, Copy)]
struct Shown<'a> {
    theme: &'a Theme,
    id: &'a str,
    written: &'a Written,
    values: &'a Values,
    /// The failed save, and the key to show it at.
    failure: Option<(&'a Error, &'a Key)>,
}

impl Shown<'_> {
    /// What the control of `key` sends with the value that was chosen.
    fn set(&self, key: &Key) -> impl Fn(Value) -> Message + Clone + use<> {
        let (theme, key) = (self.id.to_owned(), key.clone());
        move |value| Message::Set {
            theme: theme.clone(),
            key: key.clone(),
            value,
        }
    }
}

/// A row with the name, the key and the source of a value, its control and its Reset.
/// A control that `fills` takes the width that is left. The others keep their own, so in a
/// narrow window Reset goes under them. See [`rows`] for where the two go under the name.
fn line(
    shown: Shown,
    row: &Row,
    name: &'static str,
    control: Element<'static, Message>,
    fills: bool,
) -> Element<'static, Message> {
    let theme = shown.theme;
    let key = &row.key;
    let written = shown.values.is_written(shown.id, key, row.in_file);
    let reset = Message::Reset {
        theme: shown.id.to_owned(),
        key: key.clone(),
    };
    let press = widget::pill_button(
        theme,
        CHROME,
        "Reset",
        (written && row.resettable).then(|| reset.clone()),
        false,
    );
    let mine = shown
        .values
        .is_written(shown.id, key, false)
        .then_some(true);
    let source = origin(shown.written, key, mine, true);
    let controls = row![control, focusable(theme, CHROME, reset, press)]
        .spacing(theme.sizes.pill_gap)
        .align_y(Center);
    let controls: Element<'static, Message> = if fills {
        controls.into()
    } else {
        controls.wrap().into()
    };
    let help = format!("{} · {source}", shown_key(key));
    named(theme, name, help, controls)
}

/// A dotted key as a row shows it. A key is one long word to the layout, which would break
/// it anywhere in a narrow window, so this gives it a place to break after each dot: a
/// space of no width. Only for what is shown, never for a key that is saved or compared.
fn shown_key(key: impl Display) -> String {
    key.to_string().replace('.', ".\u{200b}")
}

/// A settings row of the window.
fn named(
    theme: &Theme,
    name: &'static str,
    help: String,
    controls: Element<'static, Message>,
) -> Element<'static, Message> {
    widget::settings_row(
        theme,
        CHROME,
        SettingsRow {
            label: name.into(),
            help: Some(help.into()),
            ..SettingsRow::default()
        },
        rows::make_room(theme, controls),
    )
}

/// The rows of `key` in the container with the id `id`, and under them a failed save of it.
fn noted(
    shown: Shown,
    key: &Key,
    id: String,
    rows: Element<'static, Message>,
) -> Element<'static, Message> {
    let failure = shown.failure.filter(|(_, failed)| *failed == key);
    let note = notice::failure(
        shown.theme,
        failure.map(|failure| failure.0),
        Message::DismissFailure,
    );
    let note = match failure {
        Some(_) => container(note).id(FAILURE).into(),
        None => note,
    };
    container(column![rows, note]).id(id).into()
}

/// The heading of a part that opens and closes, and under it `rows` while it is open.
fn opener(
    theme: &Theme,
    heading: String,
    open: bool,
    toggle: Message,
    rows: impl FnOnce() -> Element<'static, Message>,
) -> Element<'static, Message> {
    let label = if open { "Hide" } else { "Show" };
    let button = widget::pill_button(theme, CHROME, label, Some(toggle.clone()), false);
    let heading = text::role(
        theme,
        CHROME,
        TypeRole::BodyStrong,
        TextTier::Primary,
        heading,
    )
    .width(Fill)
    .wrapping(Wrapping::WordOrGlyph);
    let line = row![heading, focusable(theme, CHROME, toggle, button)]
        .spacing(theme.sizes.pill_gap)
        .align_y(Center);
    let rows = if open { rows() } else { Space::new().into() };
    column![line, rows].spacing(theme.sizes.pill_gap).into()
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
    /// The page is opened: the fonts are read, once.
    pub fn opened(&self) -> Task<Message> {
        match self.fonts {
            Some(_) => Task::none(),
            None => FontFamilies::installed().map(Message::Fonts),
        }
    }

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

    /// Whether a value waits to be saved or is being saved.
    #[cfg(test)]
    pub fn busy(&self) -> bool {
        self.values.busy()
    }

    /// The user leaves the page: what waits is saved now.
    pub fn leave(&mut self, themes: &mut Followed<Themes>) -> Task<Message> {
        self.values.flush(themes).map(Message::Values)
    }

    /// The key whose failed save shows at its row, if that row is on the page.
    pub fn failure_at<'a>(&'a self, chosen: &str, themes: &Followed<Themes>) -> Option<&'a Key> {
        let written = written(themes, chosen)?;
        let key = self.values.failed(chosen, themes)?;
        let shown = colors::is_shown(written, &self.open, key)
            || types::is_shown(written, &self.open_roles, key)
            || shapes::is_shown(written, &self.open_shapes, key)
            || motion::is_shown(written, &self.open_motion, key);
        shown.then_some(key)
    }

    /// Forgets what was typed once it says what the file says, so that the field follows
    /// the file again. Not while a save runs: the file is about to say something else.
    pub fn settle(&mut self, selection: &Followed<Choice>, themes: &Followed<Themes>) {
        self.values.settled(themes);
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
            Message::Toggle(section) => {
                if !self.open.remove(&section) {
                    self.open.insert(section);
                }
            }
            Message::ToggleRole(role) => {
                if !self.open_roles.remove(&role) {
                    self.open_roles.insert(role);
                }
            }
            Message::ToggleShapes(part) => {
                if !self.open_shapes.remove(&part) {
                    self.open_shapes.insert(part);
                }
            }
            Message::ToggleMotion(name) => {
                if !self.open_motion.remove(name) {
                    self.open_motion.insert(name);
                }
            }
            Message::Fonts(fonts) => self.fonts = Some(fonts),
            Message::Set { theme, key, value } => {
                let row = written(themes, &theme).and_then(|w| row_of(w, &key));
                // A number out of its limits is brought inside them, or dropped.
                let range = types::range(&key)
                    .or_else(|| shapes::range(&key))
                    .or_else(|| motion::range(&key));
                let value = match range {
                    Some(range) => limited(range, &value),
                    None => row.as_ref().and_then(|row| {
                        let now = self.values.shown(&theme, &key).unwrap_or(&row.drawn);
                        shapes::limited_shadow(&key, value, now)
                    }),
                };
                if let (Some(row), Some(value)) = (row, value) {
                    // A shadow that is taken away can be given back.
                    if shapes::is_shadow(&key) && value.as_str() == Some("none") {
                        let now = self.values.shown(&theme, &key).unwrap_or(&row.drawn);
                        if now.is_table() {
                            let at = (theme.clone(), key.clone());
                            self.shadows.insert(at, now.clone());
                        }
                    }
                    let save = self.values.set(&theme, row.key, value, row.drawn, themes);
                    return save.map(Message::Values);
                }
            }
            Message::Reset { theme, key } => {
                let row = written(themes, &theme).and_then(|w| row_of(w, &key));
                if let Some(row) = row {
                    let in_file = row.in_file;
                    // Enter on a button with nothing to do sends nothing to be done.
                    if row.resettable && self.values.is_written(&theme, &key, in_file) {
                        let save = self.values.reset(&theme, row.key, in_file, themes);
                        return save.map(Message::Values);
                    }
                }
            }
            Message::Values(message) => {
                let saved = matches!(message, values::Message::Saved(..));
                let task = self.values.update(message, themes).map(Message::Values);
                if saved && themes.error().is_some() {
                    return Task::batch([task, reveal(FAILURE)]);
                }
                return task;
            }
            Message::DismissFailure => {
                let chosen = selection.value().map(|chosen| chosen.theme.as_str());
                // Only a row that is on the page can take the focus.
                let at = chosen
                    .and_then(|chosen| self.failure_at(chosen, themes))
                    .map(|key| Id::from(row_id_of(key)));
                themes.dismiss();
                // The message is gone with the button that had the focus.
                if let Some(at) = at {
                    return focus_in(at);
                }
            }
            Message::Lost => return restore(NAME),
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
                self.values.forget_failure();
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
                self.values.forget_failure();
                themes
                    .create(selection, chosen, name)
                    .map(|(copy, themes, choice)| Message::Created(copy, themes, choice))
            }
        }
    }

    /// The name, and under it the colors, the type, the shapes and the motion of a theme of
    /// the user's own.
    pub fn view<'a>(
        &'a self,
        theme: &'a Theme,
        chosen: &'a str,
        themes: &'a Followed<Themes>,
    ) -> Element<'a, Message> {
        let installed = themes.value().map(Vec::as_slice).unwrap_or_default();
        let written = written(themes, chosen);
        let failure = themes.error().zip(self.failure_at(chosen, themes));
        let shown = written.map(|written| Shown {
            theme,
            id: chosen,
            written,
            values: &self.values,
            failure,
        });
        let colors = shown.map(|shown| colors::View {
            theme,
            id: chosen,
            written: shown.written,
            values: &self.values,
            open: &self.open,
            failure,
        });
        let types = shown.map(|shown| types::View {
            shown,
            open: &self.open_roles,
            fonts: self.fonts.as_ref(),
        });
        let shapes = shown.map(|shown| shapes::View {
            shown,
            open: &self.open_shapes,
            removed: &self.shadows,
        });
        let motion = shown.map(|shown| motion::View {
            shown,
            open: &self.open_motion,
        });
        let parts = column![
            container(self.name_part(theme, chosen, installed)).id(NAME),
            colors::all(colors, theme.sizes.island_gap),
            types::all(types),
            shapes::all(shapes),
            motion::all(motion),
        ]
        .spacing(theme.sizes.island_gap);
        on_vanish(parts, Message::Lost)
    }

    /// The section has the same controls in the same places whatever the theme is and
    /// whatever runs: iced knows the control with the focus by its place, so one that came
    /// or went would take the focus with it. Text that is not always there is a space when
    /// it is not, and a button with nothing to do is still a stop.
    fn name_part<'a>(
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
