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
struct Landed {
    /// The name of the monitor's table.
    monitor: String,
    key: Key,
    /// What the file said before the first change. `None` is an unset key.
    before: Option<Value>,
    /// What the last change wrote.
    written: Option<Value>,
}

/// What the saves of one check did. The store's thread writes it, so it is right whatever the
/// page knows by then.
///
/// Before each save it is compared with the file. A key that no longer has what was written
/// was changed by somebody else, and from then on it is none of ours.
#[derive(Clone, Default)]
pub struct Ledger(Arc<Mutex<Record>>);

#[derive(Default)]
struct Record {
    /// The keys to put back.
    landed: Vec<Landed>,
    /// The monitors whose table went away with a save of ours, because that unset its last key.
    /// It does so for a table without a header, as in `displays.DP-1.scale = 2`.
    emptied: Vec<String>,
    /// The keys that somebody else changed, so that the previous value does not come back.
    lost: Vec<(String, Key)>,
    /// How the undoing ended.
    end: End,
}

/// What an undoing put back.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum End {
    /// Every previous value is in the file.
    #[default]
    All,
    /// All but what somebody else changed.
    Some,
    /// Nothing, because somebody else changed all of it.
    None,
}

impl Ledger {
    /// Never held while a file is read or saved, so the UI thread can take it.
    fn lock(&self) -> MutexGuard<'_, Record> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn is_empty(&self) -> bool {
        self.lock().landed.is_empty()
    }

    /// How the undoing that worked ended.
    pub fn end(&self) -> End {
        self.lock().end
    }

    /// Saves `to` for `key` of `monitor`, and notes how to undo it. `now` is the table before
    /// that, and `again` reads it after that. Without a file there is none.
    pub fn change(
        &self,
        now: Option<&Table>,
        edit: &Edit,
        again: &dyn Fn() -> Option<Table>,
        monitor: &str,
        key: Key,
        to: Option<Value>,
    ) -> Result<(), ConfigError> {
        self.lock().compare(now);
        let empty = Table::new();
        let now = now.unwrap_or(&empty);
        save(now, edit, &[(monitor, key, to.as_ref())])?;
        // When that cannot be read, a value that comes back is better than one that is lost.
        let has_table = again().is_some_and(|displays| displays.contains_key(monitor));
        let mut record = self.lock();
        // For all keys of the monitor, also those that were unset before.
        record.emptied.retain(|other| other != monitor);
        if !has_table {
            record.emptied.push(monitor.to_owned());
        }
        let mut landed = record.landed.iter();
        match landed.position(|other| other.monitor == monitor && other.key == key) {
            Some(at) if record.landed[at].before == to => drop(record.landed.remove(at)),
            Some(at) => record.landed[at].written = to,
            None => {
                let before = value(now, monitor, key).cloned();
                if before != to {
                    // What somebody else wrote is what comes back now.
                    record
                        .lost
                        .retain(|(other, lost)| other != monitor || *lost != key);
                    record.landed.push(Landed {
                        monitor: monitor.to_owned(),
                        key,
                        before,
                        written: to,
                    });
                }
            }
        }
        Ok(())
    }

    /// Puts back what was there before the changes, where the file still says what they
    /// wrote. What somebody else changed since then stays.
    pub fn undo(&self, now: Option<&Table>, edit: &Edit) -> Result<(), ConfigError> {
        let landed = {
            let mut record = self.lock();
            record.compare(now);
            record.landed.clone()
        };
        let mut back: Vec<_> = landed
            .iter()
            .map(|each| (&*each.monitor, each.key, each.before.as_ref()))
            .collect();
        // Values first, so that no table goes away on the way and comes back elsewhere.
        back.sort_by_key(|(_, _, before)| before.is_none());
        if let Some(now) = now {
            save(now, edit, &back)?;
        }
        let mut record = self.lock();
        record.end = match (record.lost.is_empty(), back.is_empty()) {
            (true, _) => End::All,
            (false, false) => End::Some,
            (false, true) => End::None,
        };
        record.landed.clear();
        Ok(())
    }

    /// `table` as [`undo`](Self::undo) leaves it, for the controls to show until then.
    pub fn undone(&self, table: &Table) -> Table {
        let mut undone = table.clone();
        let record = self.lock();
        for each in &record.landed {
            if each.is_in(table, &record.emptied) {
                put(&mut undone, &each.monitor, each.key, each.before.clone());
            }
        }
        undone
    }
}

impl Record {
    /// Drops the keys that somebody else changed since the last save of ours.
    fn compare(&mut self, now: Option<&Table>) {
        let Self {
            landed,
            emptied,
            lost,
            ..
        } = self;
        landed.retain(|each| {
            if now.is_some_and(|now| each.is_in(now, emptied)) {
                return true;
            }
            let is = now.and_then(|now| value(now, &each.monitor, each.key));
            if is != each.before.as_ref() {
                lost.push((each.monitor.clone(), each.key));
            }
            false
        });
        // A table that is there again is somebody else's. If it goes away, so did they.
        emptied.retain(|monitor| now.is_some_and(|now| !now.contains_key(monitor)));
    }
}

impl Landed {
    /// Whether the file still has what was written. An unset key also needs the table that it
    /// is missing from, unless a save of ours took that away: else somebody else did.
    fn is_in(&self, now: &Table, emptied: &[String]) -> bool {
        value(now, &self.monitor, self.key) == self.written.as_ref()
            && (self.written.is_some()
                || now.contains_key(&self.monitor)
                || emptied.contains(&self.monitor))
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
