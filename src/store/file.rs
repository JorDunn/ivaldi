//! The parts of the settings files that a page can follow, and how the library reads them
//! and notices a change.

use std::any::TypeId;
use std::fs;
use std::hash::{Hash, Hasher};
use std::marker::PhantomData;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use iced::futures::StreamExt;
use iced::futures::channel::mpsc;
use midgard::theme::paths::Env;
use midgard::theme::{Catalog, Mode, ResolveOptions, Selection, Theme, ThemeError};
use midgard_config::{Config, ConfigError, Loaded, Watcher};
use serde::Deserialize;
use serde::de::{DeserializeOwned, Deserializer, IgnoredAny};

use super::written::Written;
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

    /// Whether there is a `config.toml`. It is in the folders of `theme.toml`, as
    /// `midgard-config` has it, and that does not say whether it found one.
    pub(super) fn has_settings(&self) -> bool {
        let files = self.env.selection_files().into_iter();
        files
            .map(|file| file.with_file_name("config.toml"))
            .any(|file| file.exists())
    }

    /// Everything is under `dir`, the places for installed and system-wide files too, so
    /// that a test sees nothing of the machine that it runs on.
    pub(super) fn in_dir(dir: PathBuf) -> Self {
        let under = |name: &str| Some(dir.join(name).into_os_string());
        Self {
            config: Config::in_dir(&dir),
            env: Env {
                xdg_config_home: None,
                xdg_config_dirs: under("xdg-config"),
                xdg_data_home: under("xdg-data-home"),
                xdg_data_dirs: under("xdg-data"),
                home: None,
                midgard_config_dir: Some(dir.into_os_string()),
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
        let chosen = files.env.selection_files();
        // The first one that exists, as `Selection::read` takes it.
        Signal::Look(changes(move || {
            let found = chosen.iter().enumerate();
            found
                .filter_map(|(index, file)| Some((index, stamp(file)?)))
                .next()
        }))
    }
}

/// The installed themes, the user's own and the built-in ones included.
#[derive(Clone, Hash)]
pub struct Themes;

/// One installed theme.
#[derive(Debug, Clone)]
pub struct Installed {
    pub id: String,
    /// The theme as it looks, or why it does not load.
    pub looks: Result<Arc<Looks>, Arc<str>>,
    pub source: Source,
    /// The id that the theme's file names in `extends`.
    pub base: Option<String>,
    /// What the files of a theme of the user's own say, if it loads.
    pub written: Option<Arc<Written>>,
}

/// Where a theme comes from, which says whether it may be changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// A file in the user's own themes folder.
    Own,
    /// A link in that folder to a file outside it, which nothing here changes.
    Linked,
    /// Built in, or a file of a data folder.
    Other,
}

/// The user's own themes folder.
pub(super) fn own_folder(env: &Env) -> Option<PathBuf> {
    // Without a config folder the first theme folder is a data folder.
    env.config_dir()?;
    env.theme_dirs().into_iter().next()
}

pub(super) fn source_of(env: &Env, catalog: &Catalog, id: &str) -> Source {
    let Some((folder, file)) = own_folder(env).zip(catalog.path(id)) else {
        return Source::Other;
    };
    if file.parent() != Some(&folder) {
        return Source::Other;
    }
    // The folder itself may be a link, such as into a folder of dotfiles.
    match (fs::canonicalize(file), fs::canonicalize(&folder)) {
        (Ok(file), Ok(folder)) if file.starts_with(&folder) => Source::Own,
        _ => Source::Linked,
    }
}

/// A theme that loads, in both modes.
#[derive(Debug)]
pub struct Looks {
    light: Theme,
    dark: Theme,
}

impl Looks {
    pub fn in_mode(&self, mode: Mode) -> &Theme {
        match mode {
            Mode::Light => &self.light,
            Mode::Dark => &self.dark,
        }
    }
}

impl File for Themes {
    type Value = Vec<Installed>;

    fn read(&self, files: &Files) -> Result<Vec<Installed>, Error> {
        let catalog = Catalog::discover_in(&files.env);
        let load = |id: &str| {
            let file = catalog.load(id)?;
            // Both modes, as the apps do: a theme that is broken in one is refused.
            let resolve = |mode| {
                let options = ResolveOptions {
                    mode,
                    reduce_motion: false,
                };
                Theme::resolve(&file, options)
            };
            Ok(Arc::new(Looks {
                light: resolve(Mode::Light)?,
                dark: resolve(Mode::Dark)?,
            }))
        };
        let installed = |id: &str| {
            let looks: Result<Arc<Looks>, Arc<str>> =
                load(id).map_err(|error: ThemeError| reason(&error).into());
            let source = source_of(&files.env, &catalog, id);
            let written = looks
                .as_ref()
                .ok()
                .filter(|_| source == Source::Own)
                .and_then(|looks| Written::read(&catalog, id, [&looks.light, &looks.dark]))
                .map(Arc::new);
            Installed {
                id: id.to_owned(),
                looks,
                source,
                base: catalog.extends(id),
                written,
            }
        };
        Ok(catalog.ids().map(installed).collect())
    }

    fn watch(&self, files: &Files) -> Signal {
        let dirs = files.env.theme_dirs();
        Signal::Look(changes(move || {
            let mut found: Vec<_> = dirs
                .iter()
                .filter_map(|dir| fs::read_dir(dir).ok())
                .flatten()
                .filter_map(Result::ok)
                .map(|entry| entry.path())
                .filter(|path| path.extension().is_some_and(|end| end == "toml"))
                .filter_map(|path| stamp(&path).map(|stamp| (path, stamp)))
                .collect();
            found.sort();
            found
        }))
    }
}

pub(super) fn read_selection(files: &Files) -> Result<Selection, Cause> {
    Selection::read(&files.env).map_err(|error| cause(format!("theme.toml: {}", reason(&error))))
}

/// What is wrong with a theme file, on one line.
fn reason(error: &ThemeError) -> String {
    match error {
        // The text of a parse error is a drawing of several lines. The first says where.
        ThemeError::Parse(parse) => {
            let text = parse.to_string();
            let place = text.lines().next().unwrap_or_default();
            format!("{place}: {}", parse.message())
        }
        _ => error.to_string(),
    }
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

/// The device, inode, length and times of a file.
type Stamp = (u64, u64, u64, (i64, i64, i64, i64));

fn stamp(file: &Path) -> Option<Stamp> {
    let file = fs::metadata(file).ok()?;
    let time = (
        file.mtime(),
        file.mtime_nsec(),
        file.ctime(),
        file.ctime_nsec(),
    );
    Some((file.dev(), file.ino(), file.len(), time))
}

/// Reports each time that `look` gives something new, until the receiver is dropped.
///
/// The library follows `config.toml`, but for `theme.toml` and the theme files it reports
/// only changes to the theme that comes out. It says nothing when the mode goes from
/// `auto` to the mode that the system has, or when a theme that is not in use appears. So
/// this looks at the files' times, a few times a second, while a page that shows them is
/// open.
fn changes<S>(look: impl Fn() -> S + Send + 'static) -> mpsc::Receiver<()>
where
    S: Clone + PartialEq + Send + 'static,
{
    let (mut out, changes) = mpsc::channel(1);
    let run = move || {
        let mut reported = None;
        let mut last = None;
        while !out.is_closed() {
            let now = Some(look());
            // Seen twice, so no program is in the middle of a save. The first look counts
            // as a change, because the file was read before it.
            if now == last && now != reported {
                reported.clone_from(&now);
                // When there is no room, a report that nobody has read yet is waiting.
                let _ = out.try_send(());
            }
            last = now;
            thread::sleep(LOOK);
        }
    };
    let started = thread::Builder::new()
        .name("theme-files".to_owned())
        .spawn(run);
    if let Err(error) = started {
        super::report(&error);
    }
    changes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn without_a_config_folder_no_theme_folder_is_the_users_own() {
        assert_eq!(own_folder(&Env::default()), None);
    }
}
