//! Saving the user's own theme files. The library writes them: see [`Config::create_theme`]
//! and [`Config::edit_theme`](midgard_config::Config::edit_theme).

use std::fs;

use iced::Task;
use midgard::theme::{Catalog, ThemeFile, ThemeSource, Warning};
use midgard_config::{Config, ConfigError, ThemeEdit};
use serde::{Serialize, Serializer};
use toml::de::{DeTable, DeValue};

use super::file::{Choice, Files, Installed, Source, Themes, own_folder, source_of};
use super::written::{Key, quoted};
use super::{Cause, Error, Event, Followed, News, Reading, cause, no_thread, save_choice};

/// The longest id that is made from a name. A file name has to hold it.
const LONGEST_ID: usize = 48;
/// The id for a name that has no letter or digit an id can hold.
const PLAIN_ID: &str = "my-theme";
/// How many ids are tried for one name.
const TRIES: u32 = 1000;

/// The id of the new theme, and the news for the themes and for the choice.
type Created = (
    Option<String>,
    Event<Vec<Installed>>,
    Event<midgard::theme::Selection>,
);

impl Followed<Themes> {
    /// Makes a theme of the user's own that looks as the theme `picked` does, under
    /// `name`, and chooses it. The page must return the task from its `update`, and give
    /// the two events to these two. The id is that of the new theme, or `None` when no file
    /// was written.
    ///
    /// A theme cannot extend one that extends another. So for such a `picked` the new
    /// theme extends the same one as `picked` does, and holds what `picked` changes.
    ///
    /// No file is replaced, and none is removed: when the new theme cannot be chosen, its
    /// file stays, and `choice` has [`Error::Unselected`].
    pub fn create(
        &mut self,
        choice: &mut Followed<Choice>,
        picked: String,
        name: String,
    ) -> Task<Created> {
        self.begin();
        choice.begin();
        let color_scheme = choice.store.color_scheme.clone();
        let (themes, chosen) = (self.file.clone(), choice.file.clone());
        let answer = self.store.ask(move |worker| {
            let made = super::guard(Error::Save, || create(&worker.files, &picked, &name));
            let (made, id) = match made {
                Ok(id) => (Ok(()), Some(id)),
                Err(error) => (Err(error), None),
            };
            let themes = worker.save(&themes, |_| made);
            let new = id.clone();
            let chosen = worker.save(&chosen, |files| match new {
                Some(id) => save_choice(files, &color_scheme, |choice| choice.theme = id)
                    .map_err(Error::Unselected),
                None => Ok(()),
            });
            (id, themes, chosen)
        });
        Task::future(async move { answer.await.unwrap_or_else(|_| (None, lost(), lost())) })
    }

    /// Writes values in the user's own theme `id`, and takes out each key that has none, so
    /// that what the theme is built on applies again. All of them or none. The page must
    /// return the task from its `update`.
    pub fn change(
        &mut self,
        id: String,
        changes: Vec<(Key, Option<toml::Value>)>,
    ) -> Task<Event<Vec<Installed>>> {
        let value = self.value.clone();
        self.queue(value, move |files| change(files, &id, &changes))
    }

    /// Gives the user's own theme `id` the name `name`. The page must return the task from
    /// its `update`.
    pub fn rename(&mut self, id: String, name: String) -> Task<Event<Vec<Installed>>> {
        let value = self.value.clone();
        self.queue(value, move |files| rename(files, &id, &name))
    }
}

/// The answer when there is no thread to save with.
fn lost<T>() -> Event<T> {
    let error = Error::Save(no_thread());
    Event(News::Saved(Err(error.clone()), Reading::missing(error)))
}

/// An edit of the theme `id`, if it is the user's own.
fn own_theme<'a>(files: &'a Files, id: &str) -> Result<ThemeEdit<'a>, Error> {
    // The page offers this only for such a file, but it may be another one by now.
    let catalog = Catalog::discover_in(&files.env);
    if source_of(&files.env, &catalog, id) != Source::Own {
        let message = format!("`{id}` is not a file in your themes folder");
        return Err(Error::Save(cause(message)));
    }
    Ok(files.config.edit_theme(id))
}

/// A table that the file has is written key by key, so that what a change leaves alone stays
/// as the user wrote it. It is removed as one value. The library refuses that for a table
/// under a header of its own, as in `[grounds.light.elevation.overlay.shadow]`, so then it
/// is removed key by key too.
fn change(files: &Files, id: &str, changes: &[(Key, Option<toml::Value>)]) -> Result<(), Error> {
    let written = by_key(files, id, changes, false);
    let mut saved = edit_of(files, id, &written)?.save();
    if matches!(saved, Err(ConfigError::Change { .. })) {
        let removed = by_key(files, id, changes, true);
        if removed != written {
            saved = edit_of(files, id, &removed)?.save();
        }
    }
    saved.map(drop).map_err(|error| Error::Save(cause(error)))
}

fn edit_of<'a>(
    files: &'a Files,
    id: &str,
    changes: &[(Key, Option<toml::Value>)],
) -> Result<ThemeEdit<'a>, Error> {
    let edit = own_theme(files, id)?;
    Ok(changes.iter().fold(edit, |edit, (key, value)| match value {
        Some(value) => edit.set(&key.to_string(), value),
        None => edit.remove(&key.to_string()),
    }))
}

/// `changes`, with each new value for a key that the user's file has a table for split into
/// one for each of its keys, and with `removals` each removal of one too.
fn by_key(
    files: &Files,
    id: &str,
    changes: &[(Key, Option<toml::Value>)],
    removals: bool,
) -> Vec<(Key, Option<toml::Value>)> {
    let path = Catalog::discover_in(&files.env)
        .path(id)
        .map(ToOwned::to_owned);
    let text = path.and_then(|path| fs::read_to_string(path).ok());
    let own: toml::Table = text.and_then(|text| text.parse().ok()).unwrap_or_default();
    let table = |key: &Key| {
        let mut names = key.names();
        let first = own.get(names.next()?)?;
        names
            .try_fold(first, |value, name| value.as_table()?.get(name))?
            .as_table()
    };
    let under = |key: &Key, name: &str| Key::new(key.names().chain([name]));
    changes
        .iter()
        .flat_map(|(key, value)| match (table(key), value) {
            (Some(_), Some(toml::Value::Table(new))) => new
                .iter()
                .map(|(name, value)| (under(key, name), Some(value.clone())))
                .collect(),
            (Some(old), None) if removals => {
                old.keys().map(|name| (under(key, name), None)).collect()
            }
            _ => vec![(key.clone(), value.clone())],
        })
        .collect()
}

fn rename(files: &Files, id: &str, name: &str) -> Result<(), Error> {
    let saved = own_theme(files, id)?.set("name", name).save();
    saved.map(drop).map_err(|error| Error::Save(cause(error)))
}

/// Writes the file of the new theme and returns its id.
fn create(files: &Files, picked: &str, name: &str) -> Result<String, Error> {
    let catalog = Catalog::discover_in(&files.env);
    let theme = catalog
        .load(picked)
        .map_err(|error| Error::Save(cause(error)))?;
    let (base, changes) = match catalog.extends(picked) {
        Some(base) => {
            let changes = changes_of(&catalog, picked, &theme, &base);
            (base, changes.map_err(Error::Save)?)
        }
        None => (picked.to_owned(), Vec::new()),
    };
    let taken = |id: &str| {
        let file = own_folder(&files.env).map(|folder| folder.join(format!("{id}.toml")));
        Catalog::discover_in(&files.env).contains(id)
            || file.is_some_and(|file| fs::symlink_metadata(file).is_ok())
    };
    save_as_new(&id_of(name), taken, |id| {
        save_new(&files.config, id, name, &base, &changes)
    })
    .map_err(Error::Save)
}

fn save_new(
    config: &Config,
    id: &str,
    name: &str,
    base: &str,
    changes: &[(String, Value)],
) -> Result<(), ConfigError> {
    let new = config.create_theme(id, name, base);
    let new = changes
        .iter()
        .fold(new, |new, (key, value)| new.set(key, value));
    new.save().map(drop)
}

/// Saves a theme under `id`, or else the first of `id-2`, `id-3` and so on that no theme
/// or file has. Another program can take one between the look and the save, so the look
/// comes again after a save that fails.
fn save_as_new(
    id: &str,
    taken: impl Fn(&str) -> bool,
    mut save: impl FnMut(&str) -> Result<(), ConfigError>,
) -> Result<String, Cause> {
    for number in 1..=TRIES {
        let id = match number {
            1 => id.to_owned(),
            _ => format!("{id}-{number}"),
        };
        if taken(&id) {
            continue;
        }
        match save(&id) {
            Ok(()) => return Ok(id),
            Err(ConfigError::ThemeExists { .. }) => {}
            Err(_) if taken(&id) => {}
            Err(error) => return Err(cause(error)),
        }
    }
    Err(cause(format!("every id from `{id}` on is taken")))
}

/// The id for a theme of this name: its ASCII letters and digits, with `-` between.
fn id_of(name: &str) -> String {
    let words: Vec<_> = name
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect();
    let mut id = words.join("-").to_ascii_lowercase();
    id.truncate(LONGEST_ID);
    let id = id.trim_end_matches('-');
    if id.is_empty() { PLAIN_ID } else { id }.to_owned()
}

/// What the file of `picked` changes in `base`, as keys for the library's writer. Left
/// out is what no app sees: keys that this version does not know, and grounds and terminal
/// palettes that nothing uses, which the writer refuses.
fn changes_of(
    catalog: &Catalog,
    picked: &str,
    theme: &ThemeFile,
    base: &str,
) -> Result<Vec<(String, Value)>, Cause> {
    let path = catalog
        .path(picked)
        .ok_or_else(|| cause("it has no file"))?;
    let text = fs::read_to_string(path).map_err(cause)?;
    let source = ThemeSource::from_toml_str(&text).map_err(cause)?;
    let mut left_out: Vec<_> = source
        .warnings()
        .iter()
        .filter_map(|warning| match warning {
            Warning::UnknownKey { path, .. } => Some(path.clone()),
            _ => None,
        })
        .collect();
    // They are the new file's own.
    left_out.extend(["schema", "id", "name", "extends"].map(String::from));
    let file = DeTable::parse(&text).map_err(cause)?.into_inner();
    left_out.extend(unused(&file, theme, &catalog.load(base).map_err(cause)?));
    let mut changes = Vec::new();
    flatten(&file, &mut Vec::new(), &left_out, &mut changes)?;
    Ok(changes)
}

/// The grounds and terminal palettes of `file` that no mode uses and `base` does not have.
fn unused(file: &DeTable, theme: &ThemeFile, base: &ThemeFile) -> Vec<String> {
    let names = |section: &str| {
        let table = file
            .get(section)
            .and_then(|value| value.get_ref().as_table());
        table
            .into_iter()
            .flat_map(|table| table.iter())
            .map(|(name, value)| (name.get_ref().to_string(), value.get_ref()))
    };
    let modes = [&theme.modes.light, &theme.modes.dark];
    let used = |name: &str| {
        base.grounds.contains_key(name) || modes.iter().any(|m| m.shell == name || m.window == name)
    };
    // A ground extends at most one, which extends no other.
    let extended: Vec<_> = names("grounds")
        .filter(|(name, _)| used(name))
        .filter_map(|(_, ground)| ground.get("extends")?.get_ref().as_str())
        .collect();
    let grounds = names("grounds")
        .filter(|(name, _)| !used(name) && !extended.contains(&name.as_str()))
        .map(|(name, _)| format!("grounds.{name}"));
    let terminals = names("terminals")
        .filter(|(name, _)| {
            !base.terminals.contains_key(name) && modes.iter().all(|m| m.terminal != *name)
        })
        .map(|(name, _)| format!("terminals.{name}"));
    grounds.chain(terminals).collect()
}

/// Each value in `table` with its whole key, so that the new file is written in tables, as
/// a user would write it.
fn flatten<'a>(
    table: &'a DeTable,
    path: &mut Vec<&'a str>,
    left_out: &[String],
    changes: &mut Vec<(String, Value)>,
) -> Result<(), Cause> {
    for (name, value) in table.iter() {
        path.push(name.get_ref());
        if !left_out.contains(&path.join(".")) {
            match value.get_ref() {
                DeValue::Table(inner) if !inner.is_empty() => {
                    flatten(inner, path, left_out, changes)?;
                }
                value => {
                    let key: Vec<_> = path.iter().map(|name| quoted(name)).collect();
                    changes.push((key.join("."), Value::of(value)?));
                }
            }
        }
        path.pop();
    }
    Ok(())
}

/// A value of the picked theme's file, for the library to write.
enum Value {
    String(String),
    Integer(i64),
    Float(f64),
    Boolean(bool),
    Array(Vec<Value>),
    Table(Vec<(String, Value)>),
}

impl Value {
    fn of(value: &DeValue) -> Result<Self, Cause> {
        Ok(match value {
            DeValue::String(text) => Self::String(text.to_string()),
            DeValue::Integer(number) => {
                let number = i64::from_str_radix(number.as_str(), number.radix());
                Self::Integer(number.map_err(cause)?)
            }
            DeValue::Float(number) => Self::Float(number.as_str().parse().map_err(cause)?),
            DeValue::Boolean(value) => Self::Boolean(*value),
            DeValue::Array(values) => {
                let values = values.iter().map(|value| Self::of(value.get_ref()));
                Self::Array(values.collect::<Result<_, _>>()?)
            }
            DeValue::Table(table) => {
                let entries = table.iter().map(|(name, value)| {
                    Ok((name.get_ref().to_string(), Self::of(value.get_ref())?))
                });
                Self::Table(entries.collect::<Result<_, Cause>>()?)
            }
            // No theme file has one that the apps read.
            DeValue::Datetime(_) => return Err(cause("the theme has a date in it")),
        })
    }
}

impl Serialize for Value {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::String(value) => serializer.serialize_str(value),
            Self::Integer(value) => serializer.serialize_i64(*value),
            Self::Float(value) => serializer.serialize_f64(*value),
            Self::Boolean(value) => serializer.serialize_bool(*value),
            Self::Array(values) => serializer.collect_seq(values),
            Self::Table(entries) => {
                serializer.collect_map(entries.iter().map(|(name, value)| (name, value)))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_id_is_tried_again_when_another_program_takes_it_in_between() {
        let dir = tempfile::tempdir().unwrap();
        let file = |id: &str| dir.path().join(format!("{id}.toml"));
        let mut tried = Vec::new();
        let made = save_as_new(
            "mine",
            |id| file(id).exists(),
            |id| {
                tried.push(id.to_owned());
                // The other program saves first, twice.
                if tried.len() < 3 {
                    fs::write(file(id), "theirs").unwrap();
                    let error = ConfigError::NoUserFile;
                    return Err(error);
                }
                Ok(())
            },
        );
        assert_eq!(made.unwrap(), "mine-3");
        assert_eq!(tried, ["mine", "mine-2", "mine-3"]);
    }

    #[test]
    fn a_save_that_fails_with_the_id_still_free_is_not_tried_again() {
        let mut tries = 0;
        let made = save_as_new(
            "mine",
            |_| false,
            |_| {
                tries += 1;
                Err(ConfigError::NoUserFile)
            },
        );
        assert!(made.is_err());
        assert_eq!(tries, 1);
    }
}
