//! What the files of one of the user's own themes say, for the editor: the values that
//! apps draw, what the user's file and the theme that it is built on wrote, and the
//! contrast warnings.

use std::collections::BTreeMap;
use std::fmt;
use std::fs;

use midgard::theme::{
    CLASSIC_TOML, Catalog, Geometry, Ground, INDEX_TOML, Mode, Motion, ResolveOptions, Terminal,
    Theme, ThemeFile, Typography, Unit, Warning, rules, schema::Case,
};

/// The whole key of a value in a theme file, one name after the other. Shown, and given to
/// the library's writer, as a TOML key.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Key(Vec<String>);

impl Key {
    pub fn new<'a>(names: impl IntoIterator<Item = &'a str>) -> Self {
        Self(names.into_iter().map(str::to_owned).collect())
    }

    pub fn names(&self) -> impl Iterator<Item = &str> + Clone {
        self.0.iter().map(String::as_str)
    }
}

impl fmt::Display for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (at, name) in self.0.iter().enumerate() {
            if at > 0 {
                f.write_str(".")?;
            }
            f.write_str(&quoted(name))?;
        }
        Ok(())
    }
}

/// A name as one part of a TOML key.
pub(super) fn quoted(name: &str) -> String {
    let bare = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
    if !name.is_empty() && name.chars().all(bare) {
        return name.to_owned();
    }
    // A basic string: quotes, backslashes and control characters are escaped.
    let mut quoted = String::from('"');
    for c in name.chars() {
        match c {
            '"' | '\\' => quoted.extend(['\\', c]),
            c if c.is_control() => quoted.push_str(&format!("\\u{:04X}", u32::from(c))),
            c => quoted.push(c),
        }
    }
    quoted.push('"');
    quoted
}

/// Where the value in force for a key comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum From<'a> {
    /// The user's own file.
    Own,
    /// The file of the theme that the user's is built on, with that theme's name.
    Base(&'a str),
    /// Another ground, which the key's ground builds on: as the user's file writes it, or
    /// else as the base theme of this name does.
    Ground {
        ground: &'a str,
        base: Option<&'a str>,
    },
    /// No file writes it, so the library works it out from other values.
    Derived,
}

/// The theme that the user's is built on.
#[derive(Debug)]
struct Base {
    name: String,
    table: toml::Table,
}

/// One of the user's own themes that loads, as its files say it.
#[derive(Debug)]
pub struct Written {
    own: toml::Table,
    base: Option<Base>,
    file: ThemeFile,
    /// The resolved colors of each ground and terminal palette. `None` for one that no
    /// mode uses and that lacks values.
    grounds: BTreeMap<String, Option<Ground>>,
    terminals: BTreeMap<String, Option<Terminal>>,
    warnings: Vec<Warning>,
    /// The fonts, type roles and label case that the apps draw, the same in both modes.
    typography: Typography,
    label_case: Case,
    geometry: Geometry,
    motion: Motion,
}

impl Written {
    /// `themes` is the theme as apps see it in light and in dark mode.
    pub(super) fn read(catalog: &Catalog, id: &str, themes: [&Theme; 2]) -> Option<Self> {
        let table = |text: String| text.parse::<toml::Table>().ok();
        let own = table(fs::read_to_string(catalog.path(id)?).ok()?)?;
        let base = catalog.extends(id).and_then(|base| {
            let text = match catalog.path(&base) {
                Some(path) => fs::read_to_string(path).ok()?,
                None if base == "index" => INDEX_TOML.to_owned(),
                None if base == "classic" => CLASSIC_TOML.to_owned(),
                None => return None,
            };
            let table = table(text)?;
            let name = table.get("name").and_then(toml::Value::as_str);
            let name = name.unwrap_or(&base).to_owned();
            Some(Base { name, table })
        });
        let file = catalog.load(id).ok()?;
        let resolve = |ground: Option<&String>, terminal: Option<&String>| {
            // The library resolves only what a mode uses, so a mode is told to use it.
            let mut file = file.clone();
            if let Some(ground) = ground {
                file.modes.light.shell.clone_from(ground);
            }
            if let Some(terminal) = terminal {
                file.modes.light.terminal.clone_from(terminal);
            }
            let options = ResolveOptions {
                mode: Mode::Light,
                reduce_motion: false,
            };
            Theme::resolve(&file, options).ok()
        };
        let grounds = file.grounds.keys().map(|name| {
            let theme = resolve(Some(name), None);
            (name.clone(), theme.map(|theme| theme.shell))
        });
        let terminals = file.terminals.keys().map(|name| {
            let theme = resolve(None, Some(name));
            (name.clone(), theme.map(|theme| theme.terminal))
        });
        let (grounds, terminals) = (grounds.collect(), terminals.collect());
        // Those about colors. The others are about sizes.
        let about_color = |warning: &Warning| {
            matches!(
                warning,
                Warning::Rule {
                    unit: Unit::Contrast | Unit::DeltaE,
                    ..
                }
            )
        };
        let (typography, label_case) = (themes[0].typography.clone(), themes[0].motifs.label_case);
        let geometry = themes[0].geometry;
        let motion = themes[0].motion;
        let warnings = themes.into_iter().flat_map(rules::check);
        Some(Self {
            own,
            base,
            grounds,
            terminals,
            warnings: warnings.filter(about_color).collect(),
            typography,
            label_case,
            geometry,
            motion,
            file,
        })
    }

    /// The theme with everything that it is built on put together.
    pub fn file(&self) -> &ThemeFile {
        &self.file
    }

    /// The fonts and type roles that the apps draw.
    pub fn typography(&self) -> &Typography {
        &self.typography
    }

    /// The case that the apps draw section labels in.
    pub fn label_case(&self) -> Case {
        self.label_case
    }

    /// The radii and strokes that the apps draw.
    pub fn geometry(&self) -> &Geometry {
        &self.geometry
    }

    /// The transitions that the apps play while reduced motion is off.
    pub fn motion(&self) -> &Motion {
        &self.motion
    }

    pub fn ground(&self, name: &str) -> Option<&Ground> {
        self.grounds.get(name)?.as_ref()
    }

    pub fn terminal(&self, name: &str) -> Option<&Terminal> {
        self.terminals.get(name)?.as_ref()
    }

    pub fn warnings(&self) -> &[Warning] {
        &self.warnings
    }

    /// The name of the theme that the user's is built on, if it is built on one.
    pub fn base(&self) -> Option<&str> {
        self.base.as_ref().map(|base| base.name.as_str())
    }

    /// Whether the theme that the user's is built on has this table.
    pub fn base_has(&self, table: [&str; 2]) -> bool {
        let base = self.base.as_ref();
        base.is_some_and(|base| lookup(&base.table, table.into_iter()).is_some())
    }

    /// What the user's own file writes for `key`. A table that is empty, as a Reset
    /// leaves one that the file has a header for, writes nothing.
    pub fn own(&self, key: &Key) -> Option<&toml::Value> {
        let written = lookup(&self.own, key.names());
        written.filter(|value| value.as_table().is_none_or(|table| !table.is_empty()))
    }

    /// The ground that the ground `name` builds on.
    pub fn extended(&self, name: &str) -> Option<&str> {
        let in_table = |table| lookup(table, ["grounds", name, "extends"].into_iter())?.as_str();
        in_table(&self.own).or_else(|| in_table(&self.base.as_ref()?.table))
    }

    /// Where the value of `key` comes from, and what is written there.
    pub fn source<'a>(&'a self, key: &'a Key) -> (From<'a>, Option<&'a toml::Value>) {
        let base = || self.base.as_ref();
        if let Some(value) = self.own(key) {
            return (From::Own, Some(value));
        }
        if let Some(base) = base()
            && let Some(value) = lookup(&base.table, key.names())
        {
            return (From::Base(&base.name), Some(value));
        }
        let mut names = key.names();
        if names.next() == Some("grounds")
            && let Some(name) = names.next()
            && let Some(ground) = self.extended(name)
        {
            let other = ["grounds", ground].into_iter().chain(names);
            if let Some(value) = lookup(&self.own, other.clone()) {
                return (From::Ground { ground, base: None }, Some(value));
            }
            if let Some(base) = base()
                && let Some(value) = lookup(&base.table, other)
            {
                let base = Some(base.name.as_str());
                return (From::Ground { ground, base }, Some(value));
            }
        }
        (From::Derived, None)
    }
}

fn lookup<'a, 'b>(
    table: &'a toml::Table,
    mut names: impl Iterator<Item = &'b str>,
) -> Option<&'a toml::Value> {
    let first = table.get(names.next()?)?;
    names.try_fold(first, |value, name| value.as_table()?.get(name))
}
