//! The changes that wait for the user's answer, and how they are undone. This is the part
//! that runs on the store's thread, against the file as it is at that moment. The
//! [page](super) says when.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Instant;

use iced::futures::channel::mpsc;
use midgard_config::niri::quoted;
use midgard_config::{ConfigError, Edit};
use toml::{Table, Value};

use super::{Control, Key, Message, TICK};

/// The time, which a test can set.
///
/// It is that of [`Instant`], which only goes forward, whatever is done to the time of day.
/// On Linux it stands still while the computer is suspended. So a countdown goes on after
/// that where it was, and the user who comes back sees the question and can still answer it.
#[derive(Clone)]
pub struct Clock(Arc<dyn Fn() -> Instant + Send + Sync>);

impl Clock {
    pub fn real() -> Self {
        Self::new(Instant::now)
    }

    pub fn new(now: impl Fn() -> Instant + Send + Sync + 'static) -> Self {
        Self(Arc::new(now))
    }

    pub fn now(&self) -> Instant {
        (self.0)()
    }
}

/// The question to the user, from the first change until all is kept or undone.
pub struct Check {
    /// Tells the answers to the saves of this check from those of an earlier one.
    pub number: u64,
    pub phase: Phase,
    /// The changes that are in the file.
    pub ledger: Ledger,
    /// How many saves of changes have not answered yet.
    pub saving: usize,
    /// The control of the last change, which gets the focus back.
    pub control: Control,
    /// The user did not ask for the undoing: nobody answered, or the page was left.
    pub unasked: bool,
    /// The user chose Keep, but not for the last change.
    pub more: bool,
}

pub enum Phase {
    /// All is undone at `end`.
    Counting { end: Instant },
    /// The save that undoes all is on its way.
    Undoing,
    /// That save failed. The next one is at `again`.
    Failed { again: Instant },
}

/// One key of one monitor that a save has changed.
#[derive(Debug, Clone, PartialEq)]
pub struct Landed {
    /// The name of the monitor's table.
    monitor: String,
    key: Key,
    /// What the file said before the first change. `None` is an unset key.
    before: Option<Value>,
    /// What the last change wrote.
    written: Option<Value>,
    /// The monitor's table was there after that. Without its last key it goes away with the
    /// save where it has no header, as in `displays.DP-1.scale = 2`.
    has_table: bool,
}

/// What the saves of one check did, in the order in which they did it. The store's thread
/// writes it, so it is right whatever the page knows by then.
#[derive(Clone, Default)]
pub struct Ledger(Arc<Mutex<Vec<Landed>>>);

impl Ledger {
    /// Never held while a file is read or saved, so the UI thread can take it.
    fn lock(&self) -> MutexGuard<'_, Vec<Landed>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn is_empty(&self) -> bool {
        self.lock().is_empty()
    }

    /// Saves `to` for `key` of `monitor`, and notes how to undo it.
    pub fn change(
        &self,
        now: &Table,
        edit: &Edit,
        again: &dyn Fn() -> Option<Table>,
        monitor: &str,
        key: Key,
        to: Option<Value>,
    ) -> Result<(), ConfigError> {
        save(now, edit, &[(monitor, key, to.as_ref())])?;
        let has_table =
            to.is_some() || again().is_none_or(|displays| displays.contains_key(monitor));
        let before = value(now, monitor, key).cloned();
        let mut landed = self.lock();
        let known = landed
            .iter()
            .position(|other| other.monitor == monitor && other.key == key);
        match known {
            Some(at) => {
                let known = &mut landed[at];
                // Somebody else changed it since, and that is what must come back.
                if !known.is_in(now) {
                    known.before = before;
                }
                known.written = to;
                known.has_table = has_table;
                if known.before == known.written {
                    landed.remove(at);
                }
            }
            None if before == to => {}
            None => landed.push(Landed {
                monitor: monitor.to_owned(),
                key,
                before,
                written: to,
                has_table,
            }),
        }
        Ok(())
    }

    /// Puts back what was there before the changes, where the file still says what they
    /// wrote. What somebody else changed since then stays.
    /// Without a file there is nothing to put back.
    pub fn undo(&self, now: Option<&Table>, edit: &Edit) -> Result<(), ConfigError> {
        let Some(now) = now else {
            self.lock().clear();
            return Ok(());
        };
        let landed = self.lock().clone();
        let ours = landed.iter().filter(|each| each.is_in(now));
        let back: Vec<_> = ours
            .map(|each| (&*each.monitor, each.key, each.before.as_ref()))
            .collect();
        save(now, edit, &back)?;
        self.lock().clear();
        Ok(())
    }

    /// `table` as [`undo`](Self::undo) leaves it, for the controls to show until then.
    pub fn undone(&self, mut table: Table) -> Table {
        for each in &*self.lock() {
            if each.is_in(&table) {
                put(&mut table, &each.monitor, each.key, each.before.clone());
            }
        }
        table
    }
}

impl Landed {
    /// Whether the file still has what was written. An unset key also needs the table that it
    /// is missing from, unless the save took that away: else somebody else did.
    fn is_in(&self, now: &Table) -> bool {
        value(now, &self.monitor, self.key) == self.written.as_ref()
            && (self.written.is_some() || !self.has_table || now.contains_key(&self.monitor))
    }
}

/// The value of `key` for the monitor with this name. An empty table is none: it is what is
/// left when the keys of a table with a header are removed.
pub fn value<'a>(displays: &'a Table, monitor: &str, key: Key) -> Option<&'a Value> {
    let value = written(displays, monitor, key)?;
    let is_empty = value.as_table().is_some_and(Table::is_empty);
    (!is_empty).then_some(value)
}

/// As [`value`], with an empty table as it is.
fn written<'a>(displays: &'a Table, monitor: &str, key: Key) -> Option<&'a Value> {
    displays.get(monitor)?.as_table()?.get(key.name())
}

/// Sets or removes `key` for the monitor with this name, as a save does in the file.
pub fn put(displays: &mut Table, monitor: &str, key: Key, to: Option<Value>) {
    if to.is_some() && !displays.contains_key(monitor) {
        displays.insert(monitor.to_owned(), Value::Table(Table::new()));
    }
    // Where something else is in the place of the table, the save fails.
    if let Some(Value::Table(monitor)) = displays.get_mut(monitor) {
        match to {
            Some(to) => monitor.insert(key.name().to_owned(), to),
            None => monitor.remove(key.name()),
        };
    }
}

/// The changes to make: the monitor, the key and its new value.
type Changes<'a> = [(&'a str, Key, Option<&'a Value>)];

/// Saves all the changes or none.
fn save(now: &Table, edit: &Edit, changes: &Changes) -> Result<(), ConfigError> {
    let saved = fill(now, edit, changes, false).save();
    let saved = match saved {
        // A table with a header or with dotted keys cannot be removed, only its keys. What
        // was read does not say how it is written, so the file has the last word.
        Err(ConfigError::Change { .. }) => fill(now, edit, changes, true).save(),
        saved => saved,
    };
    saved.map(drop)
}

/// The edit that makes the changes. `inside` empties a table and leaves it there.
fn fill<'a>(now: &Table, edit: &Edit<'a>, changes: &Changes, inside: bool) -> Edit<'a> {
    let mut edit = edit.clone();
    for &(monitor, key, to) in changes {
        let name = format!("{}.{}", quoted(monitor), key.name());
        match (written(now, monitor, key), to) {
            // Key by key, which keeps the comments in it.
            (Some(Value::Table(old)), Some(Value::Table(new))) => {
                for (key, value) in new {
                    edit = edit.set(&format!("{name}.{}", quoted(key)), value);
                }
                for key in old.keys().filter(|key| !new.contains_key(*key)) {
                    edit = edit.remove(&format!("{name}.{}", quoted(key)));
                }
            }
            (Some(Value::Table(old)), None) if inside => {
                for key in old.keys() {
                    edit = edit.remove(&format!("{name}.{}", quoted(key)));
                }
            }
            (_, Some(value)) => edit = edit.set(&name, value),
            (_, None) => edit = edit.remove(&name),
        }
    }
    edit
}

/// Sends [`Message::Tick`] again and again until either end is closed. A thread of its own
/// sends them, so they come also while no frame is drawn, such as when the only display that
/// shows the window is off.
pub fn ticks() -> (
    mpsc::UnboundedSender<Message>,
    mpsc::UnboundedReceiver<Message>,
) {
    ticks_with(std::thread::Builder::new())
}

pub fn ticks_with(
    thread: std::thread::Builder,
) -> (
    mpsc::UnboundedSender<Message>,
    mpsc::UnboundedReceiver<Message>,
) {
    let (out, ticks) = mpsc::unbounded();
    let sender = out.clone();
    let started = thread.name("displays-check".to_owned()).spawn(move || {
        while sender.unbounded_send(Message::Tick).is_ok() {
            std::thread::sleep(TICK);
        }
    });
    if started.is_err() {
        // Nothing would ever end the countdown.
        let _ = out.unbounded_send(Message::Revert);
    }
    (out, ticks)
}
