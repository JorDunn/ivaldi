//! The page that is drawn from a form model, such as that of a page file.
//!
//! `docs/PAGE-FORMAT.md` says what each control type is and how it saves. A [`Form`] gets
//! the model and does not know where it comes from.

pub(super) mod view;

use iced::{Element, Subscription, Task};
use ivaldi::page::{self, Control, Kind, Reading};
use ivaldi::store::{Error, Event, Followed, Store, Table};
use midgard::{Icon, Theme};
use midgard_config::Edit;
use toml::Value;

use super::{Page, clip};
use crate::file_picker::{self, Want};
use crate::focus::{focus_in, restore, reveal};

/// The most letters of a title that are used. The page list measures a title in full each
/// time that it is drawn.
const TITLE: usize = 200;

/// A page of controls that save to one table of `config.toml`.
pub struct Form {
    model: page::Page,
    table: Followed<Table<toml::Table>>,
    /// One for each control of the model, over all sections.
    fields: Vec<Field>,
    /// The control whose save failed last.
    failed: usize,
}

/// A control, and what it shows.
struct Field {
    /// The widget id of the control. No two pages have the same one: a late answer to a
    /// page that was left would otherwise move the page that is open.
    id: String,
    control: Control,
    /// What a `choice` offers, in the order of the list. The first one is "unset".
    offers: Vec<Offer>,
    reading: Reading,
    /// Where a step starts while the key is unset or has a wrong value.
    start: Option<Value>,
    /// The last value of a `choice` that was typed and is not one of the choices. The menu
    /// keeps it, so that a press of an arrow key does not lose it.
    typed: Option<String>,
    /// What a `list` shows.
    entries: Vec<ListEntry>,
    /// The places in `choices` of the values that a `list` does not have.
    others: Vec<usize>,
    /// What the user typed and did not save yet.
    draft: Option<String>,
    /// Why the draft was not saved, or why there is no file picker.
    trouble: Option<String>,
    /// The last save of this control failed, and the page still shows the message.
    unsaved: bool,
}

/// One line of the menu of a `choice`.
#[derive(Clone, PartialEq)]
pub(super) struct Offer {
    pub(super) value: Option<Value>,
    pub(super) label: String,
}

impl std::fmt::Display for Offer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.label)
    }
}

/// A value that is in a `list`.
struct ListEntry {
    value: Value,
    label: String,
    /// Whether it is in `choices`. The user's file may have others.
    known: bool,
}

/// What the user can do with a control. The first number is always its place in the form.
#[derive(Clone, Debug)]
pub enum Message {
    Settings(Event<toml::Table>),
    /// The answer to a save of this control.
    Saved(usize, Event<toml::Table>),
    /// The control lost the focus because a part of it went away. `None` is for the message
    /// at the top.
    Vanished(Option<usize>),
    /// Save this value, or make the key unset.
    Set(usize, Option<Value>),
    /// As `Set` without a value, by a button that then goes away.
    Reset(usize),
    /// The text in the field changed.
    Typed(usize, String),
    /// The user pressed Enter in the field or left it.
    Commit(usize),
    /// One step up, or down.
    Step(usize, bool),
    /// Move the entry at this place of the list up, or down.
    Move(usize, usize, bool),
    /// Take the entry at this place out of the list.
    Remove(usize, usize),
    /// Add the choice with this number to the list.
    Add(usize, usize),
    /// Open the file picker.
    Browse(usize),
    Picked(usize, Result<Option<String>, String>),
    /// The user has read the message.
    Dismiss,
}

impl Form {
    /// `place` tells this page apart from the other pages of page files.
    pub fn new(store: &Store, model: page::Page, place: usize) -> Self {
        Self::with_id(store, model, &format!("form-{place}"))
    }

    /// As [`Form::new`], with widget ids that start with `id`, which no other page's do.
    pub(super) fn with_id(store: &Store, mut model: page::Page, id: &str) -> Self {
        model.title = clip(&model.title, TITLE);
        let controls = model.sections.iter().flat_map(|section| &section.controls);
        Self {
            fields: controls
                .cloned()
                .enumerate()
                .map(|(index, control)| Field::new(format!("{id}-control-{index}"), control))
                .collect(),
            table: store.table(&model.table),
            model,
            failed: 0,
        }
    }

    /// The lines of the menu at `index`, and the one that is chosen.
    #[cfg(test)]
    pub(super) fn menu(&self, index: usize) -> (Vec<&str>, Option<&str>) {
        let field = &self.fields[index];
        let labels = field.offers.iter().map(|offer| offer.label.as_str());
        let chosen = field.offer().map(|at| field.offers[at].label.as_str());
        (labels.collect(), chosen)
    }

    /// The place of the control that sets `key`.
    pub(super) fn index_of(&self, key: &str) -> Option<usize> {
        let mut fields = self.fields.iter();
        fields.position(|field| field.control.key == key)
    }

    /// The place of the section that has a control whose key starts with `prefix`.
    pub(super) fn section_of(&self, prefix: &str) -> Option<usize> {
        let mut sections = self.model.sections.iter();
        sections.position(|section| {
            let mut controls = section.controls.iter();
            controls.any(|control| control.key.starts_with(prefix))
        })
    }

    /// Why the settings cannot be read or were not saved, as the top of the page says.
    pub(super) fn error(&self) -> Option<&Error> {
        self.table.error()
    }

    /// Saves a change to a key that no control of the form has: `change` makes it in the
    /// table that is shown, and `edit` in the file. `None` before the settings are there.
    /// Give the answer to [`Form::answer`].
    pub(super) fn change(
        &mut self,
        change: impl FnOnce(&mut toml::Table),
        edit: impl for<'a> FnOnce(Edit<'a>) -> Edit<'a> + Send + 'static,
    ) -> Option<Task<Event<toml::Table>>> {
        let mut table = self.table.value()?.clone();
        change(&mut table);
        let save = self.table.save(table, edit);
        self.refresh();
        self.forget_failures();
        Some(save)
    }

    /// Takes in the answer to a save of [`Form::change`].
    pub(super) fn answer(&mut self, event: Event<toml::Table>) {
        self.table.update(event);
        self.refresh();
    }

    /// The page's table, as the controls show it.
    pub(super) fn settings(&self) -> Option<&toml::Table> {
        self.table.value()
    }

    /// Draws the `toggle` at `index` as a menu of unset, on and off, for a key whose app
    /// does not treat unset as `false`.
    pub(super) fn offer_off(&mut self, index: usize) {
        let field = &mut self.fields[index];
        let offer = |value: Option<bool>, label: &str| Offer {
            value: value.map(Value::Boolean),
            label: label.to_owned(),
        };
        field.offers = vec![
            offer(None, unset(&field.control)),
            offer(Some(true), "On"),
            offer(Some(false), "Off"),
        ];
    }

    /// Where a step starts for the number at `index` while it is unset or has a wrong value,
    /// so that the first step is next to what the app does then. The field shows as it did.
    pub(super) fn set_step_start(&mut self, index: usize, start: Value) {
        self.fields[index].start = Some(start);
    }

    /// What the menu at `index` says for a key that is not set.
    pub(super) fn set_unset_label(&mut self, index: usize, label: &str) {
        if let Some(offer) = self.fields[index].offers.first_mut() {
            label.clone_into(&mut offer.label);
        }
    }

    /// The choices of the `choice` at `index`, when they are known after the page is made.
    pub(super) fn set_choices(&mut self, index: usize, new: Vec<page::Choice>) {
        let field = &mut self.fields[index];
        let Kind::Choice { choices, .. } = &mut field.control.kind else {
            return;
        };
        *choices = new;
        // It may be one of the new ones.
        let typed = field.typed.take();
        field.keep(typed);
    }

    /// The words under the title of the section at `section`.
    pub(super) fn set_section_help(&mut self, section: usize, help: String) {
        self.model.sections[section].help = Some(help);
    }

    /// Reads all controls again, after the table changed.
    fn refresh(&mut self) {
        if let Some(table) = self.table.value() {
            for field in &mut self.fields {
                field.read(table);
            }
        }
    }

    /// Saves `value` for the control `index`, when that is a change.
    fn save(&mut self, index: usize, value: Option<Value>) -> Task<Message> {
        let field = &mut self.fields[index];
        field.draft = None;
        field.trouble = None;
        let same = match (&field.reading, &value) {
            (Reading::Unset, None) => true,
            (Reading::Fits(now), Some(value)) => now == value,
            _ => false,
        };
        // Nothing can be changed before the settings are there to be shown.
        let Some(mut table) = self.table.value().filter(|_| !same).cloned() else {
            return Task::none();
        };
        field.unsaved = false;
        let key = field.control.key.clone();
        page::set(&mut table, &key, value.clone());
        let save = self.table.save(table, move |edit| match value {
            Some(value) => edit.set(&key, value),
            None => edit.remove(&key),
        });
        self.refresh();
        self.forget_failures();
        save.map(move |event| Message::Saved(index, event))
    }

    /// Takes the notes about failed saves away when the message at the top is gone.
    fn forget_failures(&mut self) {
        if !matches!(self.table.error(), Some(Error::Save(_))) {
            for field in &mut self.fields {
                field.unsaved = false;
            }
        }
    }

    /// The widget id of the container with the first control of `index`, which is there
    /// whatever the settings are.
    fn first_stop(&self, index: usize) -> String {
        let field = &self.fields[index];
        match field.control.kind {
            // It has an entry or a choice to add, because `choices` is not empty.
            Kind::List { .. } => row_id(&field.id, 0),
            _ => field.id.clone(),
        }
    }

    /// Saves what the user typed. Text that the control does not take stays in the field,
    /// with the reason.
    fn commit(&mut self, index: usize) -> Task<Message> {
        let field = &mut self.fields[index];
        let Some(draft) = field.draft.take() else {
            return Task::none();
        };
        // Also when the value in the file does not fit: the user did not change it.
        if draft == field.text() {
            field.trouble = None;
            return Task::none();
        }
        match field.control.typed(&draft) {
            Ok(value) => self.save(index, value),
            Err(reason) => {
                field.draft = Some(draft);
                field.trouble = Some(format!("Not saved: {reason}"));
                reveal(note_id(&self.fields[index].id))
            }
        }
    }

    /// Saves the list that `change` makes of the one that is shown.
    fn change_list(&mut self, index: usize, change: impl FnOnce(&mut Vec<Value>)) -> Task<Message> {
        let entries = self.fields[index].entries.iter();
        let mut list = entries.map(|entry| entry.value.clone()).collect();
        change(&mut list);
        self.save(index, Some(Value::Array(list)))
    }
}

impl Form {
    /// What is wrong at the control `index`, for the line under it.
    fn note(&self, index: usize) -> Option<String> {
        if self.fields[index].unsaved {
            // The top of a long page is out of view.
            return Some("Not saved. The top of the page says why.".to_owned());
        }
        self.fields[index].note()
    }
}

impl Page for Form {
    type Message = Message;

    fn title(&self) -> &str {
        &self.model.title
    }

    fn icon(&self) -> Option<Icon> {
        Some(Icon::Settings)
    }

    fn keywords(&self) -> Vec<&str> {
        self.model.keywords.iter().map(String::as_str).collect()
    }

    /// Text that was typed and not saved is saved now. Text that does not fit is dropped,
    /// because nobody is left to correct it.
    fn left(&mut self) -> Task<Message> {
        let mut saves = Vec::new();
        for index in 0..self.fields.len() {
            saves.push(self.commit(index));
            self.fields[index].draft = None;
            self.fields[index].trouble = None;
        }
        Task::batch(saves)
    }

    fn subscription(&self) -> Subscription<Message> {
        self.table.events().map(Message::Settings)
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Settings(event) => {
                self.table.update(event);
                self.refresh();
            }
            Message::Saved(index, event) => {
                let failed = event.is_failed_save();
                self.table.update(event);
                self.refresh();
                if failed {
                    self.fields[index].unsaved = true;
                    self.failed = index;
                    return reveal(note_id(&self.fields[index].id));
                }
            }
            Message::Dismiss => {
                self.table.dismiss();
                self.forget_failures();
            }
            Message::Vanished(index) => {
                return restore(self.first_stop(index.unwrap_or(self.failed)));
            }
            Message::Set(index, value) => return self.save(index, value),
            Message::Reset(index) => {
                let save = self.save(index, None);
                // At once, so that the next key finds a control.
                return Task::batch([save, focus_in(self.first_stop(index))]);
            }
            Message::Typed(index, text) => {
                let field = &mut self.fields[index];
                field.draft = Some(text);
                field.trouble = None;
            }
            Message::Commit(index) => return self.commit(index),
            Message::Step(index, up) => {
                let field = &self.fields[index];
                if let Some(value) = field.stepped(up) {
                    return self.save(index, Some(value));
                }
            }
            Message::Move(index, from, up) => {
                let to = if up {
                    from.checked_sub(1)
                } else {
                    Some(from + 1)
                };
                let count = self.fields[index].entries.len();
                if let Some(to) = to.filter(|&to| to < count && from < count) {
                    let save = self.change_list(index, |list| list.swap(from, to));
                    let next = button_id(&self.fields[index].id, to, if up { UP } else { DOWN });
                    return Task::batch([save, focus_in(next)]);
                }
            }
            Message::Remove(index, at) => {
                if at < self.fields[index].entries.len() {
                    let save = self.change_list(index, |list| drop(list.remove(at)));
                    // What was after it is now in its place. After the last row, that is the
                    // one before it.
                    let field = &self.fields[index];
                    let rows = field.entries.len() + field.others.len();
                    let next = row_id(&field.id, at.min(rows.saturating_sub(1)));
                    return Task::batch([save, focus_in(next)]);
                }
            }
            Message::Add(index, choice) => {
                let field = &self.fields[index];
                if let Kind::List { choices, .. } = &field.control.kind
                    && let Some(choice) = choices.get(choice)
                {
                    let value = Value::String(choice.value.clone());
                    let next = row_id(&field.id, field.entries.len());
                    let save = self.change_list(index, |list| list.push(value));
                    return Task::batch([save, focus_in(next)]);
                }
            }
            Message::Browse(index) => {
                let control = &self.fields[index].control;
                let want = match &control.kind {
                    Kind::File { extensions, .. } => Want::File(extensions.clone()),
                    _ => Want::Folder,
                };
                let picked = file_picker::pick(control.label.clone(), want);
                return Task::perform(picked, move |picked| Message::Picked(index, picked));
            }
            Message::Picked(_, Ok(None)) => {}
            Message::Picked(index, Ok(Some(path))) => {
                self.fields[index].draft = Some(path);
                return self.commit(index);
            }
            Message::Picked(index, Err(trouble)) => {
                self.fields[index].trouble = Some(trouble);
                return reveal(note_id(&self.fields[index].id));
            }
        }
        Task::none()
    }

    fn view<'a>(&'a self, theme: &'a Theme) -> Element<'a, Message> {
        view::page(self, theme)
    }
}

impl Field {
    fn new(id: String, control: Control) -> Self {
        Self {
            offers: offers(&control, None),
            id,
            control,
            reading: Reading::Unset,
            start: None,
            typed: None,
            entries: Vec::new(),
            others: Vec::new(),
            draft: None,
            trouble: None,
            unsaved: false,
        }
    }

    /// The number one step from the one that is shown, or from where the steps start.
    fn stepped(&self, up: bool) -> Option<Value> {
        match (&self.reading, &self.start) {
            (Reading::Unset | Reading::Misfit { .. }, Some(start)) => {
                self.control.stepped(&Reading::Fits(start.clone()), up)
            }
            _ => self.control.stepped(&self.reading, up),
        }
    }

    /// Puts `value` in the menu of a `choice` that takes any text, when it is a text that
    /// the choices do not have.
    fn keep(&mut self, value: Option<String>) {
        let Kind::Choice {
            choices,
            custom: true,
            ..
        } = &self.control.kind
        else {
            return;
        };
        self.typed = value.filter(|value| choices.iter().all(|choice| choice.value != *value));
        self.offers = offers(&self.control, self.typed.as_deref());
    }

    fn read(&mut self, table: &toml::Table) {
        self.reading = self.control.read(table);
        if let Reading::Fits(Value::String(text)) = &self.reading {
            let listed = self.offer().is_some();
            if !listed {
                self.keep(Some(text.clone()));
            }
        }
        let Kind::List { default, choices } = &self.control.kind else {
            return;
        };
        let values = match &self.reading {
            Reading::Fits(Value::Array(values)) => values.clone(),
            _ => default.iter().cloned().map(Value::String).collect(),
        };
        let mut others: Vec<_> = (0..choices.len()).collect();
        let entries = values.into_iter().map(|value| {
            let choice = choices
                .iter()
                .position(|choice| value.as_str() == Some(&choice.value));
            if let Some(choice) = choice {
                others.retain(|&other| other != choice);
            }
            ListEntry {
                label: choice.map_or_else(|| page::shown(&value), |at| choices[at].label.clone()),
                known: choice.is_some(),
                value,
            }
        });
        self.entries = entries.collect();
        self.others = others;
    }

    /// The text in the field for the value in the file. Empty when the key is unset.
    fn text(&self) -> String {
        match &self.reading {
            // It is chosen in the menu. A typed one stays in its field too.
            Reading::Fits(value)
                if self.offer().is_some() && value.as_str() != self.typed.as_deref() =>
            {
                String::new()
            }
            Reading::Unset
            | Reading::Misfit {
                value: Value::Array(_) | Value::Table(_),
                ..
            } => String::new(),
            Reading::Fits(value) | Reading::Misfit { value, .. } => page::shown(value),
        }
    }

    /// The place in `offers` of the value in the file.
    fn offer(&self) -> Option<usize> {
        let value = match &self.reading {
            Reading::Unset => None,
            Reading::Fits(value) => Some(value),
            Reading::Misfit { .. } => return None,
        };
        let mut offers = self.offers.iter();
        offers.position(|offer| offer.value.as_ref() == value)
    }

    /// What is wrong, for the line under the control.
    fn note(&self) -> Option<String> {
        if let Some(trouble) = &self.trouble {
            return Some(trouble.clone());
        }
        let Reading::Misfit { value, reason } = &self.reading else {
            return None;
        };
        Some(format!(
            "The settings file has a value that does not fit, {}: {reason}. It stays there \
             until you change it.",
            clip(&page::shown(value), 60)
        ))
    }
}

/// The menu of a `choice`. Empty for every other control.
fn offers(control: &Control, typed: Option<&str>) -> Vec<Offer> {
    let mut offers = Vec::new();
    if let Kind::Choice {
        choices, default, ..
    } = &control.kind
    {
        let label = match default {
            Some(default) => {
                let choice = choices.iter().find(|choice| choice.value == *default);
                let label = choice.map_or(default, |choice| &choice.label);
                format!("Default ({label})")
            }
            None => unset(control).to_owned(),
        };
        offers.push(Offer { value: None, label });
        offers.extend(typed.map(|typed| Offer {
            value: Some(Value::String(typed.to_owned())),
            label: clip(typed, 60),
        }));
        offers.extend(choices.iter().map(|choice| Offer {
            value: Some(Value::String(choice.value.clone())),
            label: choice.label.clone(),
        }));
    }
    offers
}

/// What to say for a key that is not set.
fn unset(control: &Control) -> &str {
    control.unset_label.as_deref().unwrap_or("Not set")
}

const UP: usize = 0;
const DOWN: usize = 1;

/// The widget id of an entry of the list that the control with the id `control` has.
fn row_id(control: &str, row: usize) -> String {
    format!("{control}-row-{row}")
}

/// The widget id of the line that says what is wrong at a control.
fn note_id(control: &str) -> String {
    format!("{control}-note")
}

fn button_id(control: &str, row: usize, button: usize) -> String {
    format!("{control}-row-{row}-button-{button}")
}

#[cfg(test)]
mod tests;
