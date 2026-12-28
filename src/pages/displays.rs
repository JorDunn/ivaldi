//! The Displays page: the mode, scale, position and rotation of each monitor, and whether it
//! is on, in the `[displays]` table of `config.toml`. `midgard_config::niri::Displays` says
//! what the keys are. The page only asks niri which monitors there are; it changes nothing
//! but `config.toml`.
//!
//! # A change is kept or undone
//!
//! A wrong value can leave a screen black, so each change has to be confirmed. The states:
//!
//! - **Nothing to answer.** The controls show what the file says.
//! - **Counting.** A change is on its way to the file, or in it. The page asks to keep it, and
//!   [`LIMIT`] after the last save that worked it undoes all changes since the question came
//!   up. Another change, to the same monitor or another one, joins them and starts the time
//!   again. So one answer is for all of them.
//! - **Undoing.** The save that puts everything back is on its way. No change is taken until
//!   it ends.
//! - **Undoing failed.** The changes are still in the file. The page says so and tries again
//!   every [`AGAIN`], until it works or the user keeps the changes.
//!
//! | In | What happens | What comes of it |
//! |---|---|---|
//! | Nothing, Counting | The user changes a value | Counting, from the start |
//! | Counting | The save fails | The value of the file shows again. With no other change in the file there is nothing to answer |
//! | Counting | A change brings back what was there first | With no other change there is nothing to answer |
//! | Counting, failed | Keep | Nothing to answer |
//! | Counting | Keep, and a change joined after the button was pressed | Counting, and the page says why. See [`keep`] |
//! | Counting, failed | Revert, the page is left, or the window closes | Undoing |
//! | Counting | The time is over | Undoing |
//! | Undoing | The save works | Nothing to answer, also when the page is left by then |
//! | Undoing | The save fails | Undoing failed |
//! | Undoing failed | [`AGAIN`] is over | Undoing |
//!
//! What to put back is noted by the save itself, on the store's thread: see [`check`]. So it is
//! what the file said right before, whatever the page showed. A key that somebody else changed
//! since is left alone, and so is everything else in the file. When the file or the table of
//! the monitor is gone, the changes are gone with it, and it is not made again. The page then
//! says that not all was put back. A file that cannot be read or written is a failed undoing.
//!
//! A monitor that is unplugged meanwhile changes nothing: its settings are undone by name.
//!
//! The time is counted by a thread, not by frames, because a display that is off asks for
//! none. While the page is open that is a subscription. When it is left, the task of
//! [`Page::left`] goes on with it until the undoing works, and a closing window waits for that
//! within its limit. When the program ends in another way that still frees the page, such as
//! when the compositor goes away, [`Drop`] asks for the save. When the program is killed,
//! nothing is undone.

mod check;
mod keep;
#[cfg(test)]
mod tests;
mod view;

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use iced::futures::channel::mpsc;
use iced::{Element, Subscription, Task};
use ivaldi::niri::outputs::{self, Answer, Output};
use ivaldi::niri::{self, Item, Midgard, Places, Snapshot};
use ivaldi::page::{self, Kind, Reading};
use ivaldi::store::{Event, Followed, Store, Table};
use midgard::{Icon, Theme};
use midgard_config::niri::{Displays as Shared, Mode, SCALE, Transform, quoted};
use toml::Value;

use super::Page;
use super::form::Offer;
use crate::focus::{focus_in, restore, reveal};
use check::{Check, End, Ledger, Phase, ticks};

pub use check::Clock;

/// How long a change waits for an answer.
const LIMIT: Duration = Duration::from_secs(15);
/// How long after an undoing that failed the next one is.
const AGAIN: Duration = Duration::from_secs(2);
/// How often the time is looked at.
const TICK: Duration = Duration::from_millis(200);

/// The widget id of the question.
const QUESTION: &str = "displays-question";

/// A key of a monitor's table.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Key {
    Off,
    Mode,
    Scale,
    Position,
    Transform,
}

impl Key {
    const ALL: [Self; 5] = [
        Self::Off,
        Self::Mode,
        Self::Scale,
        Self::Position,
        Self::Transform,
    ];

    fn name(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Mode => "mode",
            Self::Scale => "scale",
            Self::Position => "position",
            Self::Transform => "transform",
        }
    }
}

/// The control for a key of the monitor at a connector.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Control {
    connector: String,
    key: Key,
}

impl Control {
    /// The widget id of its container.
    fn id(&self) -> String {
        format!("displays-{}-{}", self.connector, self.key.name())
    }

    /// The widget id of the line that says what is wrong at it.
    fn note_id(&self) -> String {
        format!("{}-note", self.id())
    }
}

/// What the user began at a control and did not save yet.
#[derive(Debug, Clone, PartialEq)]
enum Draft {
    /// The line of a menu that the arrow keys went to.
    Pick(Option<Value>),
    /// The text in the fields. A position has two. `None` was not touched.
    Text([Option<String>; 2]),
}

/// A monitor that niri reports, with what the file says for it.
struct Monitor {
    output: Output,
    /// The name of its table in the file, or the one that it will get.
    name: String,
    /// In the order of [`Key::ALL`].
    readings: [Reading; 5],
}

impl Monitor {
    fn reading(&self, key: Key) -> &Reading {
        &self.readings[key as usize]
    }

    /// Some setting is there, so niri gets Midgard's block for it.
    fn is_set(&self) -> bool {
        let mut readings = self.readings.iter();
        readings.any(|reading| matches!(reading, Reading::Fits(_)))
    }

    /// It shows something now, and the settings do not turn it off.
    fn stays_on(&self) -> bool {
        let off = Reading::Fits(Value::Boolean(true));
        self.output.shown.is_some() && *self.reading(Key::Off) != off
    }

    fn control(&self, key: Key) -> Control {
        Control {
            connector: self.output.connector.clone(),
            key,
        }
    }
}

pub struct Displays {
    table: Followed<Table<toml::Table>>,
    places: Places,
    clock: Clock,
    /// The monitors that niri reported last, also while it cannot be reached.
    monitors: Vec<Monitor>,
    /// Whether niri was asked, and why it did not answer the last time.
    asked: Option<Result<(), String>>,
    /// The saved monitors that niri does not report.
    away: Vec<String>,
    /// The user's niri config. `None` before the first look.
    config: Option<Arc<Snapshot>>,
    drafts: BTreeMap<Control, Draft>,
    /// Why the last change at a control was not taken or not saved.
    troubles: BTreeMap<Control, String>,
    check: Option<Check>,
    checks: u64,
    /// How many changes the user has made, in all checks.
    changes: u64,
    /// The last undoing, when there is something to say about it and nothing was changed since.
    undone: Option<Undone>,
    /// The clocks that go on after the page was left.
    waiting: Vec<mpsc::UnboundedSender<Message>>,
}

#[derive(Clone, Debug)]
pub enum Message {
    Settings(Event<toml::Table>),
    Outputs(Arc<Answer>),
    Config(Arc<Snapshot>),
    /// Time to look at the clock.
    Tick,
    /// The answer to the save of a change, of the check with this number.
    Saved(u64, Control, Event<toml::Table>),
    /// The answer to the save that undoes the changes.
    Undone(Event<toml::Table>),
    /// The arrow keys went to this line of the menu.
    Pick(Control, Option<Value>),
    /// Save this value, or make the key unset.
    Set(Control, Option<Value>),
    /// The text in the field with this number changed.
    Typed(Control, usize, String),
    /// Save what the user began at the control.
    Commit(Control),
    /// Drop it.
    Forget(Control),
    /// Keep the changes, when there were this many as the user chose it.
    Keep(u64),
    Revert,
    /// The user has read the message.
    Dismiss,
    /// The control with the focus went away.
    Vanished,
}

impl Displays {
    pub fn new(store: &Store, places: &Places) -> Self {
        Self::with_clock(store, places, Clock::real())
    }

    /// As [`Displays::new`], with a time of its own.
    pub fn with_clock(store: &Store, places: &Places, clock: Clock) -> Self {
        Self {
            table: store.table(Shared::TABLE),
            places: places.clone(),
            clock,
            monitors: Vec::new(),
            asked: None,
            away: Vec::new(),
            config: None,
            drafts: BTreeMap::new(),
            troubles: BTreeMap::new(),
            check: None,
            checks: 0,
            changes: 0,
            undone: None,
            waiting: Vec::new(),
        }
    }

    /// Reads the settings of each of these monitors again.
    fn refresh(&mut self, outputs: Vec<Output>) {
        let empty = toml::Table::new();
        let table = self.table.value().unwrap_or(&empty);
        // Never an error: a wrong value is a warning.
        let shared: Shared = Value::Table(table.clone()).try_into().unwrap_or_default();
        let monitor = |output: &Output| {
            let name = name_of(output, &outputs, table, &shared);
            let readings = Key::ALL.map(|key| read(table, &shared, &name, key));
            Monitor {
                output: output.clone(),
                name,
                readings,
            }
        };
        let monitors: Vec<_> = outputs.iter().map(monitor).collect();
        let away = shared.list.iter().map(|display| &display.name);
        self.away = away
            .filter(|name| !outputs.iter().any(|output| output.is_named(name)))
            .cloned()
            .collect();
        self.monitors = monitors;
    }

    /// As [`refresh`](Self::refresh), after the file changed.
    fn refresh_settings(&mut self) {
        let monitors = std::mem::take(&mut self.monitors);
        let outputs = monitors.into_iter().map(|monitor| monitor.output);
        self.refresh(outputs.collect());
    }

    fn take_outputs(&mut self, answer: &Answer) {
        match answer {
            Ok(outputs) => {
                self.asked = Some(Ok(()));
                self.refresh(outputs.clone());
                let mut drafts = std::mem::take(&mut self.drafts);
                let mut troubles = std::mem::take(&mut self.troubles);
                drafts.retain(|control, draft| match draft {
                    // The menu may be another one now.
                    Draft::Pick(value) => {
                        let mut offers = self.offers(control).into_iter();
                        offers.any(|offer| offer.value == *value)
                    }
                    Draft::Text(_) => self.monitor(control).is_some(),
                });
                troubles.retain(|control, _| self.monitor(control).is_some());
                (self.drafts, self.troubles) = (drafts, troubles);
            }
            // The last ones stay, so that nothing jumps while niri is only slow.
            Err(reason) => self.asked = Some(Err(reason.clone())),
        }
    }

    fn monitor(&self, control: &Control) -> Option<&Monitor> {
        let mut monitors = self.monitors.iter();
        monitors.find(|monitor| monitor.output.connector == control.connector)
    }

    /// Whether another monitor stays on without this one. Two changes in a row count, also
    /// when niri did not follow the first one yet.
    fn can_turn_off(&self, control: &Control) -> bool {
        let mut others = self.monitors.iter();
        others.any(|other| other.output.connector != control.connector && other.stays_on())
    }

    /// The lines of a menu. The first one is "unset".
    fn offers(&self, control: &Control) -> Vec<Offer> {
        let Some(monitor) = self.monitor(control) else {
            return Vec::new();
        };
        let offer = |value: Value, label: String| Offer {
            value: Some(value),
            label,
        };
        let mut offers = vec![Offer {
            value: None,
            label: "Not set".to_owned(),
        }];
        match control.key {
            Key::Off => {
                offers.push(offer(false.into(), "On".to_owned()));
                let is_off = *monitor.reading(Key::Off) == Reading::Fits(true.into());
                if is_off || self.can_turn_off(control) {
                    offers.push(offer(true.into(), "Off".to_owned()));
                }
            }
            Key::Mode => offers.extend(monitor.output.modes.iter().map(|mode| {
                // As it is in the file, where the file means this one.
                let saved = match monitor.reading(Key::Mode) {
                    Reading::Fits(Value::String(text)) if text.parse() == Ok(*mode) => text.clone(),
                    _ => mode.to_string(),
                };
                offer(saved.into(), mode_label(mode))
            })),
            Key::Transform => offers.extend(
                Transform::ALL
                    .iter()
                    .map(|&transform| offer(transform.as_str().into(), transform_label(transform))),
            ),
            Key::Scale | Key::Position => {}
        }
        offers
    }

    /// The text in the fields for the values in the file.
    fn texts(&self, control: &Control) -> [String; 2] {
        let Some(monitor) = self.monitor(control) else {
            return Default::default();
        };
        let value = match monitor.reading(control.key) {
            Reading::Unset => return Default::default(),
            Reading::Fits(value) | Reading::Misfit { value, .. } => value,
        };
        match value {
            Value::Table(both) => {
                ["x", "y"].map(|key| both.get(key).map(page::shown).unwrap_or_default())
            }
            value => [page::shown(value), String::new()],
        }
    }

    /// What the user typed in the fields, as a value.
    fn typed(
        &self,
        control: &Control,
        texts: &[Option<String>; 2],
    ) -> Result<Option<Value>, String> {
        let saved = self.texts(control);
        let text = |at: usize| texts[at].as_deref().unwrap_or(&saved[at]);
        if control.key == Key::Scale {
            return number(Kind::Decimal {
                default: None,
                min: Some(*SCALE.start()),
                max: Some(*SCALE.end()),
                step: 1.0,
                step_start: None,
                unit: None,
            })
            .typed(text(0));
        }
        let whole = number(Kind::Integer {
            default: None,
            min: Some(i32::MIN.into()),
            max: Some(i32::MAX.into()),
            step: 1,
            step_start: None,
            unit: None,
        });
        let (x, y) = (whole.typed(text(0))?, whole.typed(text(1))?);
        if x.is_none() && y.is_none() {
            return Ok(None);
        }
        // niri needs both. The one that is missing stays as it is on the screen.
        let shown = self
            .monitor(control)
            .and_then(|it| it.output.shown.as_ref());
        let (now_x, now_y) = shown.map_or((0, 0), |shown| (shown.x, shown.y));
        let mut both = match self.monitor(control).map(|it| it.reading(Key::Position)) {
            // With what else the user has in it.
            Some(
                Reading::Fits(Value::Table(both))
                | Reading::Misfit {
                    value: Value::Table(both),
                    ..
                },
            ) => both.clone(),
            _ => toml::Table::new(),
        };
        both.insert("x".to_owned(), x.unwrap_or(now_x.into()));
        both.insert("y".to_owned(), y.unwrap_or(now_y.into()));
        Ok(Some(Value::Table(both)))
    }

    /// Saves what the user began at the control.
    fn commit(&mut self, control: Control) -> Task<Message> {
        let to = match self.drafts.remove(&control) {
            None => return Task::none(),
            Some(Draft::Pick(value)) => value,
            Some(Draft::Text(texts)) => {
                let saved = self.texts(&control);
                let mut both = texts.iter().zip(&saved);
                // Also when the value in the file does not fit: the user did not change it.
                if both.all(|(text, saved)| text.as_ref().is_none_or(|text| text == saved)) {
                    self.troubles.remove(&control);
                    return Task::none();
                }
                match self.typed(&control, &texts) {
                    Ok(value) => value,
                    Err(reason) => {
                        self.drafts.insert(control.clone(), Draft::Text(texts));
                        return self.refuse(control, format!("Not saved: {reason}"));
                    }
                }
            }
        };
        self.change(control, to)
    }

    fn refuse(&mut self, control: Control, reason: String) -> Task<Message> {
        let note = control.note_id();
        self.troubles.insert(control, reason);
        reveal(note)
    }

    /// Saves `to` for the control, when that is a change, and asks whether to keep it.
    fn change(&mut self, control: Control, to: Option<Value>) -> Task<Message> {
        self.drafts.remove(&control);
        self.troubles.remove(&control);
        let Some(monitor) = self.monitor(&control) else {
            return Task::none();
        };
        let name = monitor.name.clone();
        let same = match (monitor.reading(control.key), &to) {
            (Reading::Unset, None) => true,
            (Reading::Fits(now), Some(to)) => now == to,
            _ => false,
        };
        // Nothing can be changed before the settings are there to be shown.
        let Some(mut table) = self.table.value().filter(|_| !same).cloned() else {
            return Task::none();
        };
        if control.key == Key::Off && to == Some(true.into()) && !self.can_turn_off(&control) {
            let reason = "Not saved: no other monitor is on.";
            return self.refuse(control, reason.to_owned());
        }
        let end = self.clock.now() + LIMIT;
        let check = match &mut self.check {
            Some(check) => {
                let Phase::Counting { end: now } = &mut check.phase else {
                    let reason = "Not saved: the previous settings have to be put back first.";
                    return self.refuse(control, reason.to_owned());
                };
                *now = end;
                check.control = control.clone();
                check.more = false;
                check
            }
            None => {
                self.checks += 1;
                self.check.insert(Check {
                    number: self.checks,
                    phase: Phase::Counting { end },
                    ledger: Ledger::default(),
                    saving: 0,
                    control: control.clone(),
                    unasked: false,
                    more: false,
                })
            }
        };
        check.saving += 1;
        self.changes += 1;
        let (number, ledger) = (check.number, check.ledger.clone());
        self.undone = None;
        check::put(&mut table, &name, control.key, to.clone());
        let key = control.key;
        let save = self.table.save_with(table, move |now, edit, again| {
            ledger.change(now.as_ref(), &edit, again, &name, key, to)
        });
        self.refresh_settings();
        Task::batch([
            save.map(move |event| Message::Saved(number, control.clone(), event)),
            // At once, so that the next key answers the question.
            focus_in(QUESTION),
        ])
    }

    fn saved(&mut self, number: u64, control: Control, event: Event<toml::Table>) -> Task<Message> {
        let failed = event.is_failed_save();
        self.table.update(event);
        self.refresh_settings();
        let now = self.clock.now();
        let mut back = Task::none();
        if let Some(check) = self.check.as_mut().filter(|check| check.number == number) {
            check.saving -= 1;
            if let Phase::Counting { end } = &mut check.phase {
                if !failed {
                    *end = now + LIMIT;
                }
                if check.saving == 0 && check.ledger.is_empty() {
                    self.check = None;
                    back = self.give_back(&control);
                }
            }
        }
        if !failed {
            return back;
        }
        let reason = "Not saved. The top of the page says why.".to_owned();
        back.chain(self.refuse(control, reason))
    }

    /// Keeps all changes, when the user knew them all.
    fn keep(&mut self, changes: u64) -> Task<Message> {
        let Some(check) = &mut self.check else {
            return Task::none();
        };
        // It is too late: the save is on its way.
        if matches!(check.phase, Phase::Undoing) {
            return Task::none();
        }
        if changes != self.changes {
            // That change has given the question the focus.
            check.more = true;
            return Task::none();
        }
        self.settle()
    }

    /// Puts everything back.
    fn undo(&mut self, asked: bool) -> Task<Message> {
        let (Some(check), Some(table)) = (&mut self.check, self.table.value()) else {
            return Task::none();
        };
        if matches!(check.phase, Phase::Undoing) {
            return Task::none();
        }
        // A later try is for the same reason as the first one.
        if matches!(check.phase, Phase::Counting { .. }) {
            check.unasked = !asked;
        }
        check.phase = Phase::Undoing;
        let ledger = check.ledger.clone();
        let table = ledger.undone(table);
        // After the saves of the changes, because the store does one after the other.
        let save = self
            .table
            .save_with(table, move |now, edit, _| ledger.undo(now.as_ref(), &edit));
        self.refresh_settings();
        save.map(Message::Undone)
    }

    fn after_undo(&mut self, event: Event<toml::Table>) -> Task<Message> {
        let failed = event.is_failed_save();
        self.table.update(event);
        self.refresh_settings();
        let Some(check) = &mut self.check else {
            return Task::none();
        };
        if failed {
            let again = self.clock.now() + AGAIN;
            check.phase = Phase::Failed { again };
            return Task::none();
        }
        let undone = Undone {
            unasked: check.unasked,
            end: check.ledger.end(),
        };
        // The user who asked for it and got it needs no message.
        self.undone = (undone.unasked || undone.end != End::All).then_some(undone);
        self.settle()
    }

    /// There is nothing more to answer.
    fn settle(&mut self) -> Task<Message> {
        for clock in self.waiting.drain(..) {
            clock.close_channel();
        }
        match self.check.take() {
            Some(check) => self.give_back(&check.control),
            None => Task::none(),
        }
    }

    /// Gives the focus to the control, or when that is gone to the first one, unless another
    /// control has it. The question had it, and is gone.
    fn give_back(&self, control: &Control) -> Task<Message> {
        if self.monitor(control).is_some() {
            return restore(control.id());
        }
        match self.monitors.first() {
            Some(monitor) => restore(monitor.control(Key::Off).id()),
            None => Task::none(),
        }
    }

    fn tick(&mut self) -> Task<Message> {
        let now = self.clock.now();
        match self.check.as_ref().map(|check| &check.phase) {
            Some(Phase::Counting { end }) if now >= *end => self.undo(false),
            Some(Phase::Failed { again }) if now >= *again => self.undo(false),
            _ => Task::none(),
        }
    }

    /// What the user's niri config does with a monitor.
    fn block(&self, output: &Output) -> Block {
        let Some(Ok(items)) = self.config.as_deref().map(|config| &config.items) else {
            return Block::None;
        };
        // The first block for a monitor is the one that counts, so the first line does too.
        let line = Item::Include(Midgard::Outputs);
        let Some(line) = items.iter().position(|item| *item == line) else {
            return Block::None;
        };
        let theirs = items.iter().position(|item| match item {
            Item::Node(node) => {
                node.name == "output"
                    && node
                        .arguments
                        .first()
                        .is_some_and(|name| output.is_named(name))
            }
            Item::Include(_) => false,
        });
        match theirs {
            Some(at) if at < line => Block::Wins,
            Some(_) => Block::Loses,
            None => Block::None,
        }
    }
}

/// How changes were undone.
#[derive(Debug, Clone, Copy)]
struct Undone {
    /// The user did not ask for it.
    unasked: bool,
    end: End,
}

/// The user's own block for a monitor, where niri includes the file of the monitors.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Block {
    None,
    /// It is before the line, so nothing of Midgard's applies.
    Wins,
    /// It is after the line, so Midgard's takes its place, once there is one.
    Loses,
}

/// The name of the table for `output`: the one that niri takes the settings from, or one that
/// is there without a usable value, or a new one.
fn name_of(output: &Output, all: &[Output], table: &toml::Table, shared: &Shared) -> String {
    let used = shared.list.iter().map(|display| &display.name);
    let mut names = used.chain(table.keys());
    let known = names.find(|name| output.is_named(name));
    known.cloned().unwrap_or_else(|| output.best_name(all))
}

/// What the file says for `key` of the monitor `name`.
fn read(table: &toml::Table, shared: &Shared, name: &str, key: Key) -> Reading {
    let Some(value) = check::value(table, name, key).cloned() else {
        return Reading::Unset;
    };
    let place = format!("{}.{}.{}", Shared::TABLE, quoted(name), key.name());
    let mut warnings = shared.warnings.iter();
    match warnings.find(|warning| warning.key == place) {
        Some(warning) => Reading::Misfit {
            value,
            reason: warning.message.clone(),
        },
        None => Reading::Fits(value),
    }
}

/// The rules of a number, as a page file has them.
fn number(kind: Kind) -> page::Control {
    page::Control {
        key: String::new(),
        label: String::new(),
        help: None,
        unset_label: None,
        kind,
    }
}

fn mode_label(mode: &Mode) -> String {
    let size = format!("{} \u{d7} {}", mode.width, mode.height);
    match mode.refresh_millihertz {
        Some(refresh) => format!("{size}, {} Hz", f64::from(refresh) / 1000.0),
        None => size,
    }
}

fn transform_label(transform: Transform) -> String {
    let label = match transform {
        Transform::Normal => "Not rotated",
        Transform::Rotate90 => "90\u{b0}",
        Transform::Rotate180 => "180\u{b0}",
        Transform::Rotate270 => "270\u{b0}",
        Transform::Flipped => "Mirrored",
        Transform::Flipped90 => "Mirrored, 90\u{b0}",
        Transform::Flipped180 => "Mirrored, 180\u{b0}",
        Transform::Flipped270 => "Mirrored, 270\u{b0}",
        // One that a later version of the library has.
        other => other.as_str(),
    };
    label.to_owned()
}

impl Page for Displays {
    type Message = Message;

    fn title(&self) -> &str {
        "Displays"
    }

    fn icon(&self) -> Option<Icon> {
        Some(Icon::Monitor)
    }

    fn keywords(&self) -> Vec<&str> {
        vec![
            "monitor",
            "screen",
            "output",
            "resolution",
            "refresh rate",
            "scale",
            "position",
            "rotation",
            "transform",
            "turn off",
        ]
    }

    /// Undoes the changes that nobody confirmed. What the user began and did not save is
    /// dropped, because nobody would be left to confirm it.
    fn left(&mut self) -> Task<Message> {
        self.drafts.clear();
        self.troubles.clear();
        if self.check.is_none() {
            return Task::none();
        }
        let undo = self.undo(false);
        // Until it works, also when the first try fails.
        let (clock, ticks) = ticks();
        self.waiting.push(clock);
        Task::batch([undo, Task::run(ticks, |message| message)])
    }

    fn subscription(&self) -> Subscription<Message> {
        let ticks = match self.check {
            Some(_) => Subscription::run_with("displays-check", |_| ticks().1),
            None => Subscription::none(),
        };
        Subscription::batch([
            self.table.events().map(Message::Settings),
            Subscription::run_with(self.places.clone(), outputs::follow).map(Message::Outputs),
            Subscription::run_with(self.places.clone(), niri::follow).map(Message::Config),
            ticks,
        ])
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Settings(event) => {
                self.table.update(event);
                self.refresh_settings();
            }
            Message::Outputs(answer) => self.take_outputs(&answer),
            Message::Config(found) => self.config = Some(found),
            Message::Tick => return self.tick(),
            Message::Saved(number, control, event) => return self.saved(number, control, event),
            Message::Undone(event) => return self.after_undo(event),
            Message::Pick(control, value) => {
                self.troubles.remove(&control);
                self.drafts.insert(control, Draft::Pick(value));
            }
            Message::Set(control, value) => return self.change(control, value),
            Message::Typed(control, at, text) => {
                self.troubles.remove(&control);
                let draft = self.drafts.entry(control);
                let draft = draft.or_insert_with(|| Draft::Text([None, None]));
                if let Draft::Text(texts) = draft {
                    texts[at] = Some(text);
                }
            }
            Message::Commit(control) => return self.commit(control),
            Message::Forget(control) => drop(self.drafts.remove(&control)),
            Message::Keep(changes) => return self.keep(changes),
            Message::Revert => return self.undo(true),
            Message::Dismiss => {
                self.table.dismiss();
                let failed = std::mem::take(&mut self.troubles).into_keys().next();
                // The button with the focus is gone.
                if let Some(control) = failed {
                    return self.give_back(&control);
                }
            }
            Message::Vanished => {
                if self.check.is_some() {
                    return restore(QUESTION);
                }
                if let Some(monitor) = self.monitors.first() {
                    return restore(monitor.control(Key::Off).id());
                }
            }
        }
        Task::none()
    }

    fn view<'a>(&'a self, theme: &'a Theme) -> Element<'a, Message> {
        view::page(self, theme)
    }
}

impl Drop for Displays {
    /// The page goes away with the program. The store does what it was asked for before the
    /// program ends.
    fn drop(&mut self) {
        let _ = self.undo(false);
    }
}
