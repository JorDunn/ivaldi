//! The rules for a control: the keys that every one has, and those of its `type`.

mod choices;
mod number;
mod string;

use std::collections::BTreeSet;

use super::table::{Report, Table, unknown_key};
use super::text::is_key;
use super::{Control, Kind};

const COMMON_KEYS: [&str; 6] = ["type", "key", "label", "help", "default", "unset-label"];

/// A control type: its name, the keys it has beside the common ones, and their rules.
struct Type {
    name: &'static str,
    keys: &'static [&'static str],
    read: fn(&mut Report, &Table) -> Option<Kind>,
}

const TYPES: [Type; 8] = [
    Type {
        name: "toggle",
        keys: &[],
        read: read_toggle,
    },
    Type {
        name: "choice",
        keys: &["choices", "custom"],
        read: choices::read_choice,
    },
    Type {
        name: "integer",
        keys: &["min", "max", "step", "step-start", "unit"],
        read: number::read_integer,
    },
    Type {
        name: "decimal",
        keys: &["min", "max", "step", "step-start", "unit"],
        read: number::read_decimal,
    },
    Type {
        name: "text",
        keys: &[],
        read: string::read_text,
    },
    Type {
        name: "file",
        keys: &["extensions"],
        read: string::read_file,
    },
    Type {
        name: "folder",
        keys: &[],
        read: string::read_folder,
    },
    Type {
        name: "list",
        keys: &["choices"],
        read: choices::read_list,
    },
];

/// The keys that the controls read so far set.
#[derive(Default)]
pub(super) struct Keys(BTreeSet<String>);

impl Keys {
    /// Adds `key`, or says why it cannot be beside the others.
    fn add(&mut self, key: &str) -> Result<(), String> {
        if self.0.contains(key) {
            return Err(format!("`key` \"{key}\" is already used"));
        }
        // Look-ups, not a comparison with every key, which takes long in a large file.
        let below = format!("{key}.");
        let other = key
            .match_indices('.')
            .find_map(|(dot, _)| self.0.get(&key[..dot]))
            .or_else(|| {
                let next = self.0.range(below.clone()..).next();
                next.filter(|other| other.starts_with(&below))
            });
        if let Some(other) = other {
            return Err(format!(
                "`key` \"{key}\" and \"{other}\" cannot both be set: one is the table of \
                 the other"
            ));
        }
        self.0.insert(key.to_owned());
        Ok(())
    }
}

/// Reads one control. Gives `None` if it cannot be built.
pub(super) fn read(report: &mut Report, table: &Table, keys: &mut Keys) -> Option<Control> {
    let control_type = read_type(report, table);
    check_keys(report, table, control_type);
    let key = read_key(report, table, keys);
    let label = table.required_text(report, "label");
    let help = table.text(report, "help");
    let unset_label = table.text(report, "unset-label");
    if table.get("unset-label").is_some() && table.get("default").is_some() {
        report.add(
            table.offset_of("unset-label"),
            "`unset-label` cannot be used together with `default`",
        );
    }
    // The other keys cannot be judged without a type.
    let kind = (control_type?.read)(report, table);
    Some(Control {
        key: key?,
        label: label?,
        help,
        unset_label,
        kind: kind?,
    })
}

fn read_type(report: &mut Report, table: &Table) -> Option<&'static Type> {
    if table.get("type").is_none() {
        table.missing(report, "type");
    }
    let name = table.string(report, "type")?;
    let found = TYPES.iter().find(|known| known.name == name);
    if found.is_none() {
        report.add(
            table.offset_of("type"),
            format!("`type` \"{}\" is not a control type", name.escape_debug()),
        );
    }
    found
}

/// Reports the keys that no control has, and those that belong to another type.
fn check_keys(report: &mut Report, table: &Table, control_type: Option<&Type>) {
    let schema = report.schema;
    table.refuse_keys(report, |key| {
        if key == number::STEP_START && schema < number::STEP_START_SCHEMA {
            // The advice would not help a control that no schema gives the key.
            let takes = control_type.is_some_and(|known| known.keys.contains(&key));
            return Some(if takes {
                format!(
                    "{} in `schema` {schema}: it needs `schema = {}`",
                    unknown_key(key),
                    number::STEP_START_SCHEMA
                )
            } else {
                unknown_key(key)
            });
        }
        if COMMON_KEYS.contains(&key) {
            return None;
        }
        if !TYPES.iter().any(|known| known.keys.contains(&key)) {
            return Some(unknown_key(key));
        }
        let control_type = control_type?;
        (!control_type.keys.contains(&key)).then(|| {
            format!(
                "`{key}` does not belong to a `{}` control",
                control_type.name
            )
        })
    });
}

fn read_key(report: &mut Report, table: &Table, keys: &mut Keys) -> Option<String> {
    if table.get("key").is_none() {
        table.missing(report, "key");
    }
    let key = table.read(
        report,
        "key",
        "names of ASCII letters, digits, `-` and `_`, joined by dots",
        |value| value.as_str().filter(|key| is_key(key)),
    )?;
    if let Err(message) = keys.add(key) {
        report.add(table.offset_of("key"), message);
    }
    Some(key.to_owned())
}

fn read_toggle(report: &mut Report, table: &Table) -> Option<Kind> {
    if table.get("default").is_none() {
        table.missing(report, "default");
    }
    let default = table.boolean(report, "default")?;
    Some(Kind::Toggle { default })
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;

    #[test]
    fn many_keys_are_compared_without_reading_every_earlier_one() {
        let mut keys = Keys::default();
        let start = Instant::now();
        for number in 0..150_000 {
            assert_eq!(keys.add(&format!("group.k{number}")), Ok(()));
            assert!(start.elapsed() < Duration::from_secs(60), "at key {number}");
        }
        assert!(keys.add("group.k7").unwrap_err().contains("already used"));
        assert!(keys.add("group").unwrap_err().contains("table of"));
        assert!(
            keys.add("group.k7.deeper")
                .unwrap_err()
                .contains("table of")
        );
    }
}
