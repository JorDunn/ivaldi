//! The parts of the settings files that a page can follow, and how the library reads them
//! and notices a change.

use std::any::TypeId;
use std::fs;
use std::hash::{Hash, Hasher};
use std::marker::PhantomData;
use std::os::unix::fs::MetadataExt;
use std::path::PathBuf;
use std::thread;
use std::time::Duration;

use iced::futures::StreamExt;
use iced::futures::channel::mpsc;
use midgard::theme::paths::Env;
use midgard::theme::{Selection, ThemeError};
use midgard_config::{Config, ConfigError, Loaded, Watcher};
use serde::Deserialize;
use serde::de::{DeserializeOwned, Deserializer, IgnoredAny};

use super::{Cause, Error, cause};

/// How often [`changes`] looks at a file. An edit shows after one to two of these, and a
/// program that saves in place has one to write the file after emptying it.
const LOOK: Duration = Duration::from_millis(250);

/// Where the library says that the settings are.
pub struct Files {
    pub(super) config: Config,
    pub(super) env: Env,
}

impl Files {
    pub(super) fn new() -> Self {
        Self {
            config: Config::new(),
            env: Env::from_process(),
        }
    }

    pub(super) fn in_dir(dir: PathBuf) -> Self {
        Self {
            config: Config::in_dir(&dir),
            env: Env {
                midgard_config_dir: Some(dir.into_os_string()),
                ..Env::from_process()
            },
        }
    }
}

/// A part of the settings that [`Followed`](super::Followed) can hold: a [`Table`] or the
/// [`Choice`].
pub trait File: Clone + Hash + Send + Sync + 'static {
    /// What the page gets.
    type Value: Default + Clone + Send + Sync + 'static;

    #[doc(hidden)]
    fn read(&self, files: &Files) -> Result<Self::Value, Error>;

    #[doc(hidden)]
    fn watch(&self, files: &Files) -> Signal;
}

/// One table of `config.toml`, as a `T`.
pub struct Table<T> {
    pub(super) name: String,
    kind: PhantomData<fn() -> T>,
}

impl<T> Table<T> {
    pub(super) fn new(name: String) -> Self {
        Self {
            name,
            kind: PhantomData,
        }
    }
}

// Derived, these would ask the same of `T`.
impl<T> Clone for Table<T> {
    fn clone(&self) -> Self {
        Self::new(self.name.clone())
    }
}

impl<T: 'static> Hash for Table<T> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.name.hash(state);
        TypeId::of::<T>().hash(state);
    }
}

impl<T> File for Table<T>
where
    T: DeserializeOwned + Default + Clone + Send + Sync + 'static,
{
    type Value = T;

    fn read(&self, files: &Files) -> Result<T, Error> {
        let loaded = files.config.load(&self.name);
        match loaded.error {
            Some(error) => Err(Error::Load(cause(error))),
            None => Ok(loaded.settings),
        }
    }

    fn watch(&self, files: &Files) -> Signal {
        let loaded: Loaded<Touched> = files.config.load(&self.name);
        Signal::Library(files.config.watch(&self.name, &loaded))
    }
}

/// The user's choice in `theme.toml`.
#[derive(Clone, Hash)]
pub struct Choice;

impl File for Choice {
    type Value = Selection;

    fn read(&self, files: &Files) -> Result<Selection, Error> {
        read_selection(files).map_err(Error::Load)
    }

    fn watch(&self, files: &Files) -> Signal {
        Signal::Look(changes(files.env.selection_files()))
    }
}

pub(super) fn read_selection(files: &Files) -> Result<Selection, Cause> {
    Selection::read(&files.env).map_err(|error| {
        // The text of a parse error is a drawing of several lines. The first says where.
        let text = match &error {
            ThemeError::Parse(parse) => {
                let text = parse.to_string();
                let place = text.lines().next().unwrap_or_default();
                format!("{place}: {}", parse.message())
            }
            _ => error.to_string(),
        };
        cause(format!("theme.toml: {text}"))
    })
}

/// Says when to read the file again. It never carries the settings: only the store's
/// thread reads those, so that each read has its place in the order of the saves.
pub enum Signal {
    Library(Watcher<Touched>),
    Look(mpsc::Receiver<()>),
}

impl Signal {
    /// Waits for a change. `None` when no more will come.
    pub(super) async fn next(&mut self) -> Option<Result<(), Error>> {
        match self {
            Self::Library(watcher) => Some(match watcher.next().await? {
                midgard_config::Event::Error(error @ ConfigError::Watch { .. }) => {
                    Err(Error::Follow(cause(error)))
                }
                _ => Ok(()),
            }),
            Self::Look(changes) => changes.next().await.map(Ok),
        }
    }
}

/// A table whose content does not matter. The library reports a table only when it differs
/// from the last one that parsed. This one always differs, so that a file which is mended
/// back to its old settings, or undone after a save, is reported too.
#[derive(Clone, Default)]
pub struct Touched;

impl PartialEq for Touched {
    fn eq(&self, _: &Self) -> bool {
        false
    }
}

impl<'de> Deserialize<'de> for Touched {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        IgnoredAny::deserialize(deserializer).map(|_| Self)
    }
}

/// Reports changes to the first of `files` that exists, until the receiver is dropped.
///
/// The library follows `config.toml`, but for `theme.toml` it reports only changes to the
/// theme that comes out. It says nothing when the mode goes from `auto` to the mode that
/// the system has. So this looks at the file's time, a few times a second, while a page
/// that shows the choice is open.
fn changes(files: Vec<PathBuf>) -> mpsc::Receiver<()> {
    let (mut out, changes) = mpsc::channel(1);
    let look = move || {
        files.iter().enumerate().find_map(|(index, file)| {
            let file = fs::metadata(file).ok()?;
            let time = (
                file.mtime(),
                file.mtime_nsec(),
                file.ctime(),
                file.ctime_nsec(),
            );
            Some((index, file.dev(), file.ino(), file.len(), time))
        })
    };
    let run = move || {
        let mut reported = None;
        let mut last = None;
        while !out.is_closed() {
            let now = Some(look());
            // Seen twice, so no program is in the middle of a save. The first look counts
            // as a change, because the file was read before it.
            if now == last && now != reported {
                reported = now;
                // When there is no room, a report that nobody has read yet is waiting.
                let _ = out.try_send(());
            }
            last = now;
            thread::sleep(LOOK);
        }
    };
    let started = thread::Builder::new()
        .name("theme-choice".to_owned())
        .spawn(run);
    if let Err(error) = started {
        super::report(&error);
    }
    changes
}
