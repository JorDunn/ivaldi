//! Values of the user's theme file that the editor changes: what a control shows while a
//! change waits or is saved, when it is saved, how it is taken back, and which control a
//! failed save belongs to.
//!
//! Nothing here knows what a value means. A color, a number or a list of them is a
//! [`toml::Value`] under a [`Key`], so that every editor of the theme file uses this.
//!
//! # When a change is saved
//!
//! A color picker and a slider report every step of a drag, and each save restyles every
//! app. So a change is saved when no other has followed it for [`SETTLE`], with all that
//! waits in one save. A reset, leaving the page, and a change of another theme save at
//! once. The saves run in the order of the calls, so the last value wins.

use std::collections::BTreeMap;
use std::thread;
use std::time::{Duration, Instant};

use iced::Task;
use iced::futures::channel::oneshot;
use ivaldi::store::{Error, Event, Followed, Installed, Key, Themes};
use toml::Value;

/// How long a change waits for another one before it is saved.
pub const SETTLE: Duration = Duration::from_millis(250);

#[derive(Clone, Debug)]
pub enum Message {
    /// Some time has passed since a change.
    Settle,
    /// The save of these keys of the theme with this id has ended.
    Saved(String, Vec<Key>, Event<Vec<Installed>>),
}

#[derive(Clone, PartialEq)]
struct Change {
    /// What the file gets. `None` takes the key out.
    write: Option<Value>,
    /// What the control shows, if that is known before the file is read again.
    shows: Option<Value>,
}

#[derive(Default)]
pub struct Values {
    /// The id of the theme that the changes are of.
    theme: String,
    /// Changes that wait to be saved.
    pending: BTreeMap<Key, Change>,
    /// Changes that a save is running for.
    sent: BTreeMap<Key, Change>,
    /// How many saves have not answered.
    running: usize,
    /// When the last change was made.
    changed: Option<Instant>,
    /// Whether a [`Message::Settle`] is on its way.
    timed: bool,
    /// The key that was changed last.
    last: Option<Key>,
    /// The theme and the key to show a failed save at.
    failed: Option<(String, Key)>,
}

impl Values {
    fn change(&self, theme: &str, key: &Key) -> Option<&Change> {
        let change = || self.pending.get(key).or_else(|| self.sent.get(key));
        (self.theme == theme).then(change).flatten()
    }

    /// What a control shows in place of what the file says.
    pub fn shown(&self, theme: &str, key: &Key) -> Option<&Value> {
        self.change(theme, key)?.shows.as_ref()
    }

    /// Whether the user's file writes `key`, or is about to. `in_file` is whether it does
    /// now.
    pub fn is_written(&self, theme: &str, key: &Key, in_file: bool) -> bool {
        self.change(theme, key)
            .map_or(in_file, |change| change.write.is_some())
    }

    /// Whether a change waits or is being saved.
    #[cfg(test)]
    pub fn busy(&self) -> bool {
        !self.pending.is_empty() || self.running > 0
    }

    /// The key of `theme` whose save failed, if the failure is still the one to show.
    pub fn failed(&self, theme: &str, themes: &Followed<Themes>) -> Option<&Key> {
        let failed = matches!(themes.error(), Some(Error::Save(_)));
        let (of, key) = self.failed.as_ref().filter(|_| failed)?;
        (of == theme).then_some(key)
    }

    /// Another save was asked for, so a failure from now on is not of these values.
    pub fn forget_failure(&mut self) {
        self.failed = None;
    }

    /// Gives `key` the value `value`. `drawn` is what the apps draw for it now.
    ///
    /// A change that is taken back before it is saved, as Escape in a color picker does,
    /// writes nothing, so that a reference to the palette stays and a key that was not
    /// written stays out. Only while it is the one change that waits: another one can alter
    /// what the key falls back to, and then the value has to be written. A saved change
    /// has no way back but Reset.
    pub fn set(
        &mut self,
        theme: &str,
        key: Key,
        value: Value,
        drawn: Value,
        themes: &mut Followed<Themes>,
    ) -> Task<Message> {
        let first = self.turn_to(theme, themes);
        // What a reset that still runs will give is not known.
        let known = self
            .change(theme, &key)
            .is_none_or(|change| change.shows.is_some());
        if known && *self.shown(theme, &key).unwrap_or(&drawn) == value {
            return first;
        }
        let alone = self.sent.is_empty() && self.pending.keys().all(|other| *other == key);
        self.last = Some(key.clone());
        if alone && value == drawn {
            self.pending.remove(&key);
        } else {
            let change = Change {
                write: Some(value.clone()),
                shows: Some(value),
            };
            self.pending.insert(key, change);
        }
        self.changed = Some(Instant::now());
        Task::batch([first, self.time(SETTLE)])
    }

    /// Takes `key` out of the user's file, so that the value of the base applies again. In a
    /// save of its own: a removal that the library refuses takes no other change with it.
    pub fn reset(
        &mut self,
        theme: &str,
        key: Key,
        in_file: bool,
        themes: &mut Followed<Themes>,
    ) -> Task<Message> {
        let first = self.turn_to(theme, themes);
        // What waited to be written for it is not wanted any more.
        self.pending.remove(&key);
        let others = self.flush(themes);
        self.last = Some(key.clone());
        if in_file || self.sent.contains_key(&key) {
            let change = Change {
                write: None,
                shows: None,
            };
            self.pending.insert(key, change);
        }
        Task::batch([first, others, self.flush(themes)])
    }

    /// Changes from here on are of `theme`. Those of another one are saved first.
    fn turn_to(&mut self, theme: &str, themes: &mut Followed<Themes>) -> Task<Message> {
        if self.theme == theme {
            return Task::none();
        }
        let first = self.flush(themes);
        theme.clone_into(&mut self.theme);
        self.sent.clear();
        self.failed = None;
        first
    }

    /// Saves all that waits.
    pub fn flush(&mut self, themes: &mut Followed<Themes>) -> Task<Message> {
        if self.pending.is_empty() {
            return Task::none();
        }
        let changes = std::mem::take(&mut self.pending);
        let keys: Vec<Key> = changes.keys().cloned().collect();
        let writes = changes
            .iter()
            .map(|(key, change)| (key.clone(), change.write.clone()))
            .collect();
        self.sent.extend(changes);
        self.running += 1;
        self.failed = None;
        let theme = self.theme.clone();
        themes
            .change(theme.clone(), writes)
            .map(move |event| Message::Saved(theme.clone(), keys.clone(), event))
    }

    pub fn update(&mut self, message: Message, themes: &mut Followed<Themes>) -> Task<Message> {
        match message {
            Message::Settle => {
                self.timed = false;
                if self.pending.is_empty() {
                    return Task::none();
                }
                let since = self.changed.map_or(SETTLE, |changed| changed.elapsed());
                match SETTLE.checked_sub(since) {
                    Some(left) if !left.is_zero() => self.time(left),
                    _ => self.flush(themes),
                }
            }
            Message::Saved(theme, keys, event) => {
                self.running -= 1;
                if event.is_failed_save() {
                    // The same keys may wait for another theme by now.
                    if theme == self.theme {
                        for key in &keys {
                            self.sent.remove(key);
                        }
                    }
                    let last = self.last.clone().filter(|last| keys.contains(last));
                    let at = last.or_else(|| keys.last().cloned());
                    self.failed = at.map(|key| (theme, key));
                }
                themes.update(event);
                self.settled(themes);
                Task::none()
            }
        }
    }

    /// The controls follow the file again once no save runs.
    pub fn settled(&mut self, themes: &Followed<Themes>) {
        if self.running == 0 && !themes.is_saving() {
            self.sent.clear();
        }
    }

    /// Asks for a [`Message::Settle`] after `wait`, unless one is on its way.
    fn time(&mut self, wait: Duration) -> Task<Message> {
        if self.timed {
            return Task::none();
        }
        let (done, passed) = oneshot::channel();
        let started = thread::Builder::new()
            .name("theme-settle".to_owned())
            .spawn(move || {
                thread::sleep(wait);
                let _ = done.send(());
            });
        self.timed = true;
        // Without a thread the answer comes at once, and then the change is saved early.
        if started.is_err() {
            self.changed = None;
        }
        Task::future(async move {
            let _ = passed.await;
            Message::Settle
        })
    }
}
