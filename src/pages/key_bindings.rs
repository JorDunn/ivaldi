//! The Key bindings page: the bindings that Midgard manages for niri, in the
//! `[key-bindings]` table of `config.toml`. `midgard_config::niri::KeyBindings` says how they
//! are written and what niri accepts.
//!
//! A binding is made in an [`Editor`], because keys and action only make sense together, and
//! is saved with one press of **Save**. All the rest is worked out again after each change to
//! the table, to the user's niri config or to what is known about key names: see
//! [`KeyBindings::refresh`].
//!
//! - [`conflicts`] says which binding niri uses, also among the user's own.
//! - [`ivaldi::niri::key_names`] asks niri about names. A binding whose name was not asked
//!   about yet is saved after the answer.

mod arguments;
mod capture;
mod conflicts;
mod editor;
mod view;

use std::mem;
use std::sync::Arc;

use iced::{Element, Subscription, Task};
use ivaldi::niri::key_names::{Judge, KeyNames};
use ivaldi::niri::{self, Places, Snapshot};
use ivaldi::store::{Error, Event, Followed, Store, Table};
use midgard::{Icon, Theme};
use midgard_config::niri::{Action, KeyBindings as Shared, Keys, quoted};
use toml::Value;

use self::capture::{Press, Said};
use self::conflicts::{Config, Outcome};
use self::editor::Editor;
use super::Page;
use super::form::Offer;
use crate::focus::{focus_in, restore, reveal};

pub struct KeyBindings {
    table: Followed<Table<toml::Table>>,
    places: Places,
    /// The niri config at the last look. `None` before the first one.
    found: Option<Arc<Snapshot>>,
    /// What it says about key bindings.
    config: Config,
    judge: Judge,
    names: KeyNames,
    /// niri is being asked about names.
    asking: bool,
    /// The keys whose names niri was asked about in vain since its last answer, and why
    /// the last such question failed.
    tried: Vec<Keys>,
    unanswered: Option<String>,
    rows: Vec<Row>,
    editor: Option<Editor>,
    /// The last removal, and what is to be said about it.
    removal: Option<Removal>,
    /// Where the last save that failed belongs.
    failed: Option<Place>,
    /// The menu of actions.
    actions: Vec<Offer>,
}

/// An entry of the table.
struct Row {
    /// Its key in the table.
    written: String,
    /// `None` when `written` names no keys.
    keys: Option<Keys>,
    /// The action in one line.
    does: String,
    /// Why it is no binding.
    wrong: Option<String>,
    notes: Vec<Note>,
}

/// An entry that was taken out of the table.
struct Removal {
    /// Its key in the table.
    written: String,
    keys: Option<Keys>,
    /// What the removal did, as things are now.
    said: String,
}

/// Something to know about a binding.
#[derive(Clone, Debug, PartialEq)]
struct Note {
    /// The binding has no effect.
    lost: bool,
    words: String,
}

/// The part of the page that a change belongs to.
#[derive(Clone, Debug, PartialEq)]
pub enum Place {
    /// The button that adds a binding.
    Add,
    /// The entry with this key in the table.
    Entry(String),
}

#[derive(Clone, Debug)]
pub enum Message {
    Settings(Event<toml::Table>),
    /// The answer to a save.
    Saved(Place, Event<toml::Table>),
    Found(Arc<Snapshot>),
    /// What niri says about the names of these keys.
    Learned(Vec<Keys>, Result<KeyNames, String>),
    /// The user has read the message at the top.
    Dismiss,
    /// The control with the focus went away, in the message at the top or below it.
    Vanished {
        top: bool,
    },
    /// Open the editor.
    Edit(Place),
    /// Take the entry with this key out of the table.
    Remove(String),
    /// The text in a field of the editor changed.
    Keys(String),
    Action(String),
    Args(String),
    /// The user pressed Enter in a field or left it.
    Commit,
    /// Start or stop waiting for a key press.
    Capture(bool),
    Pressed(Press),
    Save,
    Cancel,
}

/// The widget ids: the button that adds, the editor and the line under it.
const ADD: &str = "keys-add";
const EDITOR: &str = "keys-edit";
const EDITOR_NOTE: &str = "keys-edit-note";
/// The button that waits for a key press.
const CAPTURE: &str = "keys-edit-capture";

/// The widget id of the buttons of a row.
fn row_id(row: usize) -> String {
    format!("keys-row-{row}")
}

/// The widget id of what is said under a row, or under the button that adds.
fn note_id(place: &str) -> String {
    format!("{place}-note")
}

impl KeyBindings {
    pub fn new(store: &Store, places: &Places) -> Self {
        Self::with_judge(store, places, Judge::program("niri"))
    }

    /// As [`KeyBindings::new`], with another judge of key names than the installed niri.
    pub fn with_judge(store: &Store, places: &Places, judge: Judge) -> Self {
        Self {
            table: store.table(Shared::TABLE),
            places: places.clone(),
            found: None,
            config: Config::default(),
            judge,
            names: KeyNames::default(),
            asking: false,
            tried: Vec::new(),
            unanswered: None,
            rows: Vec::new(),
            editor: None,
            removal: None,
            failed: None,
            actions: Action::names()
                .map(|name| Offer {
                    value: Some(Value::String(name.to_owned())),
                    label: name.to_owned(),
                })
                .collect(),
        }
    }

    /// Works out what the page says, after a change to anything that it depends on.
    fn refresh(&mut self) {
        let Some(table) = self.table.value() else {
            return;
        };
        self.rows = rows(table);
        // What was removed may be back, by a change from outside.
        if let Some(removal) = self.removal.take()
            && self.rows.iter().all(|row| row.written != removal.written)
        {
            let said = self.removed(&removal.written, removal.keys.as_ref());
            self.removal = Some(Removal { said, ..removal });
        }
        // The bindings that niri gets, in the order in which it gets them.
        let used = self.rows.iter_mut().filter(|row| row.wrong.is_none());
        let used: Vec<_> = used
            .filter_map(|row| Some((row.keys.clone()?, row)))
            .collect();
        let mine: Vec<_> = used.iter().map(|(keys, _)| keys.clone()).collect();
        let outcomes = self.config.outcomes(&self.names, &mine);
        let others: Vec<_> = used
            .iter()
            .map(|(_, row)| format!("{} ({})", row.written, row.does))
            .collect();
        for ((keys, row), outcome) in used.into_iter().zip(outcomes) {
            row.notes = if self.names.knows(&keys) == Some(false) {
                vec![unknown(&keys)]
            } else {
                said(&outcome, &others).into_iter().collect()
            };
        }
        if let Some(editor) = &self.editor {
            let notes = self.draft_notes(editor);
            if let Some(editor) = &mut self.editor {
                editor.notes = notes;
            }
        }
    }

    /// Whether the last save from here failed, and the page still shows the message.
    fn unsaved(&self, place: &Place) -> bool {
        self.failed.as_ref() == Some(place) && matches!(self.table.error(), Some(Error::Save(_)))
    }

    /// The other entry that is pressed with these keys.
    fn double(&self, keys: &Keys, of: &Place) -> Option<&Row> {
        let pressed = |keys: &Keys| self.config.pressed(&self.names, keys);
        let own = |row: &&Row| *of == Place::Entry(row.written.clone());
        let mut others = self.rows.iter().filter(|row| !own(row));
        let keys = pressed(keys);
        others.find(|row| {
            row.keys
                .as_ref()
                .is_some_and(|other| pressed(other) == keys)
        })
    }

    /// What is to be known about the binding in the editor before it is saved.
    fn draft_notes(&self, editor: &Editor) -> Vec<Note> {
        let Ok(keys) = editor.keys() else {
            return Vec::new();
        };
        if let Some(other) = self.double(&keys, &editor.place) {
            return vec![Note {
                lost: true,
                words: doubled(other),
            }];
        }
        match self.names.knows(&keys) {
            Some(false) => return vec![unknown(&keys)],
            None if self.tried.contains(&keys) => {
                return vec![Note {
                    lost: false,
                    words: format!(
                        "niri could not be asked whether it knows the key name \"{}\". If it does \
                         not, this binding has no effect.",
                        keys.key()
                    ),
                }];
            }
            _ => {}
        }
        // Where it would be in the list, which is in the order of the keys as written.
        let own = |row: &&Row| editor.place != Place::Entry(row.written.clone());
        let used = self.rows.iter().filter(|row| row.wrong.is_none());
        let used = used.filter(own);
        let mut mine: Vec<_> = used
            .filter_map(|row| Some((row.written.clone(), row.keys.clone()?)))
            .collect();
        let written = editor.written(&keys);
        let at = mine.partition_point(|(other, _)| *other < written);
        mine.insert(at, (written, keys));
        let mine: Vec<_> = mine.into_iter().map(|(_, keys)| keys).collect();
        let outcome = self.config.outcomes(&self.names, &mine).swap_remove(at);
        said(&outcome, &[]).into_iter().collect()
    }

    /// Asks niri about the names that are new, when it is not being asked already.
    fn ask(&mut self) -> Task<Message> {
        if self.asking {
            return Task::none();
        }
        let new = self.unknown_keys();
        let new = new.filter(|keys| !self.tried.contains(keys));
        let new: Vec<_> = new.cloned().collect();
        if new.is_empty() {
            return Task::none();
        }
        self.asking = true;
        self.learn(new)
    }

    /// The keys in the file, in the user's niri config and in the editor whose names niri
    /// has not told about.
    fn unknown_keys(&self) -> impl Iterator<Item = &Keys> {
        let own = self.rows.iter().filter_map(|row| row.keys.as_ref());
        let draft = self
            .editor
            .as_ref()
            .and_then(|editor| editor.asked.as_ref());
        let all = own.chain(self.config.keys()).chain(draft);
        all.filter(|keys| self.names.knows(keys).is_none())
    }

    fn learn(&self, keys: Vec<Keys>) -> Task<Message> {
        let learned = self.names.clone().learned(keys.clone(), self.judge.clone());
        Task::perform(learned, move |learned| {
            Message::Learned(keys.clone(), learned)
        })
    }

    /// Keeps what is in the editor, with the reason why it is not saved.
    fn refuse(&mut self, reason: &str) -> Task<Message> {
        if let Some(editor) = &mut self.editor {
            editor.trouble = Some(format!("Not saved: {reason}"));
            editor.saving = false;
        }
        reveal(EDITOR_NOTE)
    }

    /// Saves the binding in the editor, or says why not. Where niri has to be asked about
    /// the keys first, the answer does it.
    fn save_draft(&mut self) -> Task<Message> {
        let Some(editor) = &mut self.editor else {
            return Task::none();
        };
        editor.trouble = None;
        editor.capturing = false;
        editor.nameless = false;
        let made = editor.keys().and_then(|keys| Ok((keys, editor.action()?)));
        let (keys, action) = match made {
            Ok(made) => made,
            Err(reason) => return self.refuse(&reason),
        };
        editor.asked = Some(keys.clone());
        if self.names.knows(&keys).is_none() && !self.tried.contains(&keys) {
            editor.saving = true;
            return Task::none();
        }
        editor.saving = false;
        let shown = editor.notes.clone();
        let place = editor.place.clone();
        let written = editor.written(&keys);
        if let Some(other) = self.double(&keys, &place) {
            let reason = doubled(other);
            return self.refuse(&reason);
        }
        if self.names.knows(&keys) == Some(false) {
            return self.refuse(&unknown(&keys).words);
        }
        // What the answer brought is said before the binding is saved.
        let notes = self.editor.as_ref().map(|editor| self.draft_notes(editor));
        if let (Some(editor), Some(notes)) = (&mut self.editor, notes)
            && notes != shown
        {
            editor.notes = notes;
            editor.trouble = Some("Not saved yet. Press Save again to save it.".to_owned());
            return reveal(EDITOR_NOTE);
        }
        self.editor = None;
        let save = self.write(place, &written, &action);
        self.refresh();
        let row = self.rows.iter().position(|row| row.written == written);
        Task::batch([save, focus_in(row.map_or_else(|| ADD.to_owned(), row_id))])
    }

    /// Saves `action` for the keys `written`, in place of the entry at `place`. Of an entry
    /// that stays, only what changes is written, so that its comments and what else it holds
    /// stay too.
    fn write(&mut self, place: Place, written: &str, action: &Action) -> Task<Message> {
        let Some(table) = self.table.value() else {
            return Task::none();
        };
        let mut table = table.clone();
        let old = match &place {
            Place::Add => None,
            Place::Entry(old) => table.remove(old).map(|entry| (old.clone(), entry)),
        };
        let new = with_action(old.as_ref().map(|(_, entry)| entry), action);
        table.insert(written.to_owned(), new.clone());
        if self.table.value() == Some(&table) {
            return Task::none();
        }
        let key = quoted(written);
        let entry = new.clone();
        let save = self.table.save(table, move |edit| match old {
            Some((old, Value::Table(_))) if quoted(&old) == key => {
                let edit = edit.set(&format!("{key}.{ACTION}"), entry.get(ACTION));
                match entry.get(ARGS) {
                    Some(args) => edit.set(&format!("{key}.{ARGS}"), args),
                    None => edit.remove(&format!("{key}.{ARGS}")),
                }
            }
            Some((old, _)) if quoted(&old) != key => edit.remove(&quoted(&old)).set(&key, entry),
            _ => edit.set(&key, entry),
        });
        save.map(move |event| Message::Saved(place.clone(), event))
    }

    /// What to say once the entry `written` is gone. Nothing here can unbind keys in niri.
    fn removed(&self, written: &str, keys: Option<&Keys>) -> String {
        let place = Place::Entry(written.to_owned());
        let other = keys.and_then(|keys| self.double(keys, &place));
        if let Some(other) = other.filter(|other| other.wrong.is_none()) {
            let other = &other.written;
            return format!("{written} was removed. {other}, which has the same keys, stays.");
        }
        match keys.and_then(|keys| self.config.without(&self.names, keys)) {
            Some(theirs) => format!(
                "Midgard no longer binds {written}. Your niri config still binds these keys, so \
                 {theirs} applies."
            ),
            None => format!(
                "Midgard no longer binds {written}. Nothing else changed: this page cannot \
                 remove a binding of niri or of your niri config."
            ),
        }
    }

    fn remove(&mut self, written: String) -> Task<Message> {
        let Some(at) = self.rows.iter().position(|row| row.written == written) else {
            return Task::none();
        };
        let Some(mut table) = self.table.value().cloned() else {
            return Task::none();
        };
        table.remove(&written);
        // `refresh` says what it did.
        self.removal = Some(Removal {
            written: written.clone(),
            keys: self.rows[at].keys.clone(),
            said: String::new(),
        });
        let place = Place::Entry(written.clone());
        if self
            .editor
            .as_ref()
            .is_some_and(|editor| editor.place == place)
        {
            self.editor = None;
        }
        let key = quoted(&written);
        let save = self.table.save(table, move |edit| edit.remove(&key));
        self.refresh();
        // What was after it is now in its place. After the last one, that is the one before.
        let next = match self.rows.len().checked_sub(1) {
            Some(last) => row_id(at.min(last)),
            None => ADD.to_owned(),
        };
        let save = save.map(move |event| Message::Saved(place.clone(), event));
        Task::batch([save, focus_in(next)])
    }

    /// The widget id of the buttons at a place.
    fn stop_of(&self, place: &Place) -> String {
        let row = match place {
            Place::Add => None,
            Place::Entry(written) => self.rows.iter().position(|row| row.written == *written),
        };
        row.map_or_else(|| ADD.to_owned(), row_id)
    }

    /// Changes what is in the editor.
    fn draft(&mut self, change: impl FnOnce(&mut Editor)) {
        if let Some(editor) = &mut self.editor {
            change(editor);
            editor.trouble = None;
            // The answer that it waits for is about other keys.
            editor.saving = false;
        }
        self.refresh();
    }

    fn answer(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Settings(event) => {
                self.table.update(event);
                self.refresh();
            }
            Message::Saved(place, event) => {
                let failed = event.is_failed_save();
                self.table.update(event);
                self.refresh();
                if failed {
                    // The binding is still there.
                    self.removal = None;
                    let note = note_id(&self.stop_of(&place));
                    self.failed = Some(place);
                    return reveal(note);
                }
            }
            Message::Found(found) => {
                self.config = Config::read(&found);
                self.found = Some(found);
                self.refresh();
            }
            Message::Learned(keys, learned) => {
                self.asking = false;
                match learned {
                    Ok(names) => {
                        self.names = names;
                        // niri answers again, so what it was asked in vain is asked once
                        // more. Until that is answered, the names stay said to be unchecked.
                        let tried = mem::take(&mut self.tried);
                        if !self.unknown_keys().any(|keys| tried.contains(keys)) {
                            self.unanswered = None;
                        }
                    }
                    Err(reason) => {
                        self.tried.extend(keys);
                        self.unanswered = Some(reason);
                    }
                }
                // Before the editor says what is new.
                let save = if self.editor.as_ref().is_some_and(|editor| editor.saving) {
                    self.save_draft()
                } else {
                    Task::none()
                };
                self.refresh();
                return save;
            }
            Message::Dismiss => {
                self.table.dismiss();
                self.refresh();
            }
            Message::Vanished { top } => {
                let failed = self.failed.as_ref().filter(|_| top);
                return restore(match (failed, &self.editor) {
                    (Some(place), _) => self.stop_of(place),
                    (None, Some(_)) => EDITOR.to_owned(),
                    (None, None) => ADD.to_owned(),
                });
            }
            Message::Edit(place) => {
                let entry = match &place {
                    Place::Add => None,
                    Place::Entry(written) => {
                        self.table.value().and_then(|table| table.get(written))
                    }
                };
                self.editor = Some(Editor::new(place, entry));
                self.removal = None;
                self.refresh();
                return focus_in(EDITOR);
            }
            Message::Remove(written) => return self.remove(written),
            Message::Keys(text) => self.draft(|editor| {
                editor.keys = text;
                editor.nameless = false;
            }),
            Message::Action(text) => self.draft(|editor| editor.action = text),
            Message::Args(text) => self.draft(|editor| editor.args = text),
            Message::Commit => {
                if let Some(editor) = &mut self.editor {
                    editor.asked = editor.keys().ok();
                }
            }
            Message::Capture(start) => {
                let Some(editor) = &mut self.editor else {
                    return Task::none();
                };
                editor.capturing = start;
                editor.nameless = false;
                if start {
                    // A click gives a button no focus that Tab could go on from.
                    return focus_in(CAPTURE);
                }
            }
            Message::Pressed(press) => {
                let said = press.said(self.config.modifier());
                self.draft(|editor| match said {
                    Said::Held => {}
                    Said::Keys(keys) => {
                        editor.keys = keys.to_string();
                        editor.asked = Some(keys);
                        editor.capturing = false;
                    }
                    Said::Nameless => {
                        editor.capturing = false;
                        editor.nameless = true;
                    }
                });
            }
            Message::Save => return self.save_draft(),
            Message::Cancel => {
                if let Some(editor) = self.editor.take() {
                    return focus_in(self.stop_of(&editor.place));
                }
            }
        }
        Task::none()
    }
}

impl Page for KeyBindings {
    type Message = Message;

    fn title(&self) -> &str {
        "Key bindings"
    }

    fn icon(&self) -> Option<Icon> {
        Some(Icon::Keyboard)
    }

    fn keywords(&self) -> Vec<&str> {
        vec![
            "shortcuts",
            "hotkeys",
            "keyboard",
            "binds",
            "actions",
            "spawn",
            "launch",
            "screenshot",
        ]
    }

    /// What is in the editor is dropped, unless the user pressed Save and niri is still
    /// being asked about the keys: then the answer saves it.
    fn left(&mut self) -> Task<Message> {
        self.removal = None;
        let saving = self.editor.as_ref().filter(|editor| editor.saving);
        if let Some(keys) = saving.and_then(|editor| editor.asked.clone()) {
            // Asked again, because a closing window waits only for a task from here.
            return self.learn(vec![keys]);
        }
        self.editor = None;
        Task::none()
    }

    fn subscription(&self) -> Subscription<Message> {
        Subscription::batch([
            self.table.events().map(Message::Settings),
            Subscription::run_with(self.places.clone(), niri::follow).map(Message::Found),
        ])
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        let task = self.answer(message);
        Task::batch([task, self.ask()])
    }

    fn view<'a>(&'a self, theme: &'a Theme) -> Element<'a, Message> {
        view::page(self, theme)
    }
}

/// The keys of an entry.
const ACTION: &str = "action";
const ARGS: &str = "args";

/// `old` with `action` in it. What else the entry holds stays.
fn with_action(old: Option<&Value>, action: &Action) -> Value {
    let mut entry = match old {
        Some(Value::Table(entry)) => entry.clone(),
        _ => toml::Table::new(),
    };
    entry.remove(ARGS);
    if let Ok(new) = toml::Table::try_from(action) {
        entry.extend(new);
    }
    Value::Table(entry)
}

/// The entries of the table, in the order in which niri gets them.
fn rows(table: &toml::Table) -> Vec<Row> {
    let read = Value::Table(table.clone()).try_into::<Shared>();
    let read = read.unwrap_or_default();
    let mut written: Vec<_> = table.keys().collect();
    written.sort();
    let rows = written.into_iter().map(|written| {
        let binding = read.list.iter().find(|binding| binding.written == *written);
        let wrong = binding.is_none().then(|| {
            let key = format!("{}.{}", Shared::TABLE, quoted(written));
            let mut warnings = read.warnings.iter();
            let warning = warnings.find_map(|warning| {
                let part = warning.key.strip_prefix(&key)?;
                match part.strip_prefix('.') {
                    Some(part) => Some(format!("{part} {}", warning.message)),
                    None => part.is_empty().then(|| warning.message.clone()),
                }
            });
            warning.unwrap_or_else(|| "it cannot be read".to_owned())
        });
        Row {
            keys: written.parse().ok(),
            does: match binding {
                Some(binding) => arguments::action(&binding.action),
                None => String::new(),
            },
            written: written.clone(),
            wrong,
            notes: Vec::new(),
        }
    });
    rows.collect()
}

/// What to say about what becomes of a binding. `others` are the page's.
fn said(outcome: &Outcome, others: &[String]) -> Option<Note> {
    let (lost, words) = match outcome {
        Outcome::Alone => return None,
        Outcome::TakesOver(theirs) => (
            false,
            format!(
                "Takes the place of a binding in your niri config: {theirs}. Without this one, \
                 that one applies."
            ),
        ),
        Outcome::Beaten(theirs) => (
            true,
            format!(
                "Has no effect: your niri config binds the same keys, and its binding is in \
                 charge: {theirs}. Change it there."
            ),
        ),
        Outcome::Behind(other) => (
            true,
            format!(
                "Has no effect: {} is pressed with the same keys and comes first.",
                others.get(*other).map_or("another binding", String::as_str)
            ),
        ),
    };
    Some(Note { lost, words })
}

fn unknown(keys: &Keys) -> Note {
    Note {
        lost: true,
        words: format!(
            "niri does not know a key with the name \"{}\", so it does not take this binding.",
            keys.key()
        ),
    }
}

fn doubled(other: &Row) -> String {
    let does = if other.does.is_empty() {
        String::new()
    } else {
        format!(" ({})", other.does)
    };
    format!(
        "{}{does} has the same keys on this page. Change or remove that one first.",
        other.written
    )
}
