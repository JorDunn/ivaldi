//! What a control shows for a key of `config.toml`, and which values it may save.
//!
//! `docs/PAGE-FORMAT.md`, "How values are read and saved", has the rules.

use toml::{Table, Value};

use super::text::{is_one_line, is_path, is_saveable};
use super::{Choice, Control, Kind};

/// What the user's settings say for a control.
#[derive(Debug, Clone, PartialEq)]
pub enum Reading {
    /// The key is missing, so the app uses its default.
    Unset,
    /// A value that the control can save. A `list` may also hold entries that it does not
    /// offer.
    Fits(Value),
    /// A value that the control does not take, and why.
    Misfit { value: Value, reason: String },
}

impl Control {
    /// Looks the control's key up in `table`, the page's table.
    pub fn read(&self, table: &Table) -> Reading {
        let mut names = self.key.split('.');
        let mut found = names.next().and_then(|name| table.get(name));
        for name in names {
            match found {
                Some(Value::Table(inner)) => found = inner.get(name),
                Some(other) => {
                    return Reading::Misfit {
                        value: other.clone(),
                        reason: format!("a table for `{}` belongs in its place", self.key),
                    };
                }
                None => break,
            }
        }
        let Some(value) = found.cloned() else {
            return Reading::Unset;
        };
        match self.kind.fit(&value) {
            Ok(()) => Reading::Fits(value),
            Err(reason) => Reading::Misfit { value, reason },
        }
    }

    /// The value for what the user typed. Nothing typed gives `None`, which means unset.
    ///
    /// # Errors
    ///
    /// Says what the control takes, when that is something else.
    pub fn typed(&self, text: &str) -> Result<Option<Value>, String> {
        if text.is_empty() {
            return Ok(None);
        }
        let number = text.trim();
        let value = match self.kind {
            Kind::Integer { .. } => Value::Integer(number.parse().map_err(|_| WHOLE)?),
            Kind::Decimal { .. } => Value::Float(number.parse().map_err(|_| NUMBER)?),
            _ => Value::String(text.to_owned()),
        };
        self.kind.fit(&value)?;
        Ok(Some(value))
    }

    /// The number one step above or below what `reading` shows. `None` when there is no
    /// such number, or the control has none.
    ///
    /// Without a number to start from, it starts at `step_start`, or else at 0. The result
    /// is always in the range.
    pub fn stepped(&self, reading: &Reading, up: bool) -> Option<Value> {
        let now = match reading {
            Reading::Unset => None,
            Reading::Fits(value) | Reading::Misfit { value, .. } => Some(value),
        };
        match self.kind {
            Kind::Integer {
                default,
                min,
                max,
                step,
                step_start,
                ..
            } => {
                let now = now.and_then(Value::as_integer).or(default);
                let from = now.or(step_start).unwrap_or_default();
                let next = if up {
                    from.saturating_add(step)
                } else {
                    from.saturating_sub(step)
                };
                let next = next.min(max.unwrap_or(next));
                let next = next.max(min.unwrap_or(next));
                (now != Some(next)).then_some(Value::Integer(next))
            }
            Kind::Decimal {
                default,
                min,
                max,
                step,
                step_start,
                ..
            } => {
                let now = now.and_then(number).or(default);
                let from = now.or(step_start).unwrap_or_default();
                let next = if up { from + step } else { from - step };
                // 0.1 and 0.2 make 0.30000000000000004, which no user wants in the file.
                let digits = digits(from).max(digits(step));
                let next: f64 = format!("{next:.digits$}").parse().ok()?;
                let next = next
                    .min(max.unwrap_or(f64::MAX))
                    .max(min.unwrap_or(f64::MIN));
                (now != Some(next)).then_some(Value::Float(next))
            }
            _ => None,
        }
    }
}

const WHOLE: &str = "a whole number belongs here";
const NUMBER: &str = "a number belongs here, such as 1.5";
const PATH: &str = "a path starts with / or ~/";
const TEXT: &str = "one line of text belongs here";

impl Kind {
    /// Whether the control may have `value`, or else what it takes.
    fn fit(&self, value: &Value) -> Result<(), String> {
        let string = |rule: fn(&str) -> bool, reason: &str| match value.as_str() {
            Some(text) if rule(text) => Ok(()),
            _ => Err(reason.to_owned()),
        };
        match self {
            Self::Toggle { .. } => match value {
                Value::Boolean(_) => Ok(()),
                _ => Err("true or false belongs here".to_owned()),
            },
            Self::Choice { custom: true, .. } => string(is_saveable, TEXT),
            Self::Choice { choices, .. } => {
                let offered = value.as_str().is_some_and(|value| offers(choices, value));
                offered
                    .then_some(())
                    .ok_or_else(|| "it is not one of the choices".to_owned())
            }
            Self::Integer { min, max, .. } => {
                let number = value.as_integer().ok_or(WHOLE)?;
                in_range(number, *min, *max)
            }
            Self::Decimal { min, max, .. } => {
                let number = number(value).ok_or(NUMBER)?;
                in_range(number, *min, *max)
            }
            Self::Text { .. } => string(is_saveable, TEXT),
            Self::File { .. } | Self::Folder { .. } => string(is_path, PATH),
            Self::List { .. } => match value {
                Value::Array(_) => Ok(()),
                _ => Err("a list belongs here".to_owned()),
            },
        }
    }
}

fn offers(choices: &[Choice], value: &str) -> bool {
    choices.iter().any(|choice| choice.value == value)
}

/// A finite number. An integer fits a `decimal`.
fn number(value: &Value) -> Option<f64> {
    match value {
        // An integer beyond 2^53 is rounded, which no setting comes near.
        Value::Integer(number) => Some(*number as f64),
        Value::Float(number) => Some(*number).filter(|number| number.is_finite()),
        _ => None,
    }
}

fn in_range<T: PartialOrd + std::fmt::Display>(
    number: T,
    min: Option<T>,
    max: Option<T>,
) -> Result<(), String> {
    match (min, max) {
        (Some(min), _) if number < min => Err(format!("the lowest value is {min}")),
        (_, Some(max)) if number > max => Err(format!("the highest value is {max}")),
        _ => Ok(()),
    }
}

/// How many digits `number` has after the point.
fn digits(number: f64) -> usize {
    let text = number.to_string();
    text.split_once('.').map_or(0, |(_, digits)| digits.len())
}

/// Sets `key`, which may have dots, in `table` as a save does in the file. `None` removes it.
/// Nothing changes where a value is in the place of a table, because the save fails there.
pub fn set(table: &mut Table, key: &str, value: Option<Value>) {
    let Some((first, rest)) = key.split_once('.') else {
        match value {
            Some(value) => table.insert(key.to_owned(), value),
            None => table.remove(key),
        };
        return;
    };
    if value.is_some() && !table.contains_key(first) {
        table.insert(first.to_owned(), Value::Table(Table::new()));
    }
    if let Some(Value::Table(inner)) = table.get_mut(first) {
        set(inner, rest, value);
    }
}

/// `value` as one line of text for the user. A string is without quotes.
pub fn shown(value: &Value) -> String {
    match value {
        Value::String(text) if is_one_line(text) => text.clone(),
        Value::String(text) => text
            .split(|c: char| !is_one_line(c.encode_utf8(&mut [0; 4])))
            .collect::<Vec<_>>()
            .join(" "),
        Value::Integer(number) => number.to_string(),
        Value::Float(number) => number.to_string(),
        Value::Boolean(on) => on.to_string(),
        Value::Datetime(time) => time.to_string(),
        Value::Array(_) => "a list".to_owned(),
        Value::Table(_) => "a table".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn control(rest: &str) -> Control {
        let source = format!(
            "schema = 1\ntitle = \"T\"\ntable = \"t\"\n[[section]]\n[[section.control]]\n\
             key = \"a.b\"\nlabel = \"L\"\n{rest}\n"
        );
        let page = super::super::parse(source.as_bytes()).expect("the control is valid");
        page.sections[0].controls[0].clone()
    }

    fn read(rest: &str, value: &str) -> Reading {
        let table = toml::from_str(&format!("[a]\nb = {value}\n")).unwrap();
        control(rest).read(&table)
    }

    const CHOICES: &str = "choices = [{ value = \"x\", label = \"X\" }]";

    #[test]
    fn a_value_fits_only_the_control_that_can_save_it() {
        let choice = format!("type = \"choice\"\n{CHOICES}");
        let custom = format!("{choice}\ncustom = true");
        let list = format!("type = \"list\"\ndefault = []\n{CHOICES}");
        let integer = "type = \"integer\"\nmin = 1\nmax = 9";
        let decimal = "type = \"decimal\"\nmin = 1\nmax = 9";
        for (control, fits, not) in [
            (
                "type = \"toggle\"\ndefault = true",
                &["true"][..],
                &["1", "'true'"][..],
            ),
            (&choice, &["'x'"], &["'y'", "''", "1"]),
            (&custom, &["'x'", "'y'"], &["''", "\"a\\nb\"", "1"]),
            (integer, &["1", "9"], &["0", "10", "1.0", "'1'"]),
            (
                decimal,
                &["1", "9.0", "1.5"],
                &["0.9", "9.1", "nan", "inf", "'1'"],
            ),
            ("type = \"text\"", &["'a b'"], &["''", "\"a\\tb\"", "[]"]),
            (
                "type = \"file\"",
                &["'/a'", "'~/a'"],
                &["'a'", "'~a'", "''", "1"],
            ),
            ("type = \"folder\"", &["'/a'"], &["'./a'", "true"]),
            (
                &list,
                &["[]", "['x']", "['y', 1, 'x', 'x']"],
                &["'x'", "{}"],
            ),
        ] {
            for value in fits {
                let reading = read(control, value);
                assert!(
                    matches!(reading, Reading::Fits(_)),
                    "{control}: {value}: {reading:?}"
                );
            }
            for value in not {
                let reading = read(control, value);
                assert!(
                    matches!(&reading, Reading::Misfit { reason, .. } if !reason.is_empty()),
                    "{control}: {value}: {reading:?}"
                );
            }
        }
    }

    #[test]
    fn a_missing_key_or_table_is_unset_and_a_value_in_place_of_the_table_is_not() {
        let control = control("type = \"text\"");
        for unset in ["", "[a]\nc = 1\n", "b = 'x'\n"] {
            assert_eq!(
                control.read(&toml::from_str(unset).unwrap()),
                Reading::Unset
            );
        }
        let reading = control.read(&toml::from_str("a = 3\n").unwrap());
        assert!(matches!(
            reading,
            Reading::Misfit {
                value: Value::Integer(3),
                ..
            }
        ));
    }

    #[test]
    fn typed_text_becomes_the_type_that_the_control_saves() {
        let typed = |rest: &str, text: &str| control(rest).typed(text);
        assert_eq!(
            typed("type = \"integer\"", " 18 "),
            Ok(Some(Value::Integer(18)))
        );
        assert_eq!(
            typed("type = \"decimal\"", "18"),
            Ok(Some(Value::Float(18.0)))
        );
        assert_eq!(
            typed("type = \"text\"", "18"),
            Ok(Some(Value::String("18".into())))
        );
        assert_eq!(typed("type = \"text\"", ""), Ok(None));
        for (rest, text) in [
            ("type = \"integer\"", "18.5"),
            ("type = \"integer\"\nmax = 9", "10"),
            ("type = \"decimal\"", "inf"),
            ("type = \"decimal\"", "nan"),
            ("type = \"decimal\"", "wide"),
            ("type = \"folder\"", "pictures"),
        ] {
            assert!(typed(rest, text).is_err(), "{rest}: {text}");
        }
    }

    #[test]
    fn a_step_stays_in_the_range_and_has_no_rounding_error() {
        let decimal = control("type = \"decimal\"\nmax = 0.35\nunset-label = \"Off\"");
        let step = |from: f64, up| decimal.stepped(&Reading::Fits(Value::Float(from)), up);
        assert_eq!(step(0.2, true), Some(Value::Float(0.3)));
        assert_eq!(step(0.3, true), Some(Value::Float(0.35)));
        assert_eq!(step(0.35, true), None);
        assert_eq!(step(0.25, false), Some(Value::Float(0.15)));

        let secs = control("type = \"integer\"\nmin = 1\nstep = 60");
        assert_eq!(
            secs.stepped(&Reading::Unset, true),
            Some(Value::Integer(60))
        );
        assert_eq!(
            secs.stepped(&Reading::Unset, false),
            Some(Value::Integer(1))
        );
        let last = Reading::Fits(Value::Integer(i64::MAX));
        assert_eq!(secs.stepped(&last, true), None);

        // From the default, and from a value outside the range back into it.
        let columns = control("type = \"integer\"\ndefault = 5\nmax = 9");
        assert_eq!(
            columns.stepped(&Reading::Unset, true),
            Some(Value::Integer(6))
        );
        let far = columns.read(&toml::from_str("a.b = 50").unwrap());
        assert_eq!(columns.stepped(&far, true), Some(Value::Integer(9)));
        assert_eq!(
            control("type = \"text\"").stepped(&Reading::Unset, true),
            None
        );
    }

    #[test]
    fn a_value_is_set_and_removed_in_a_nested_table_and_the_rest_stays() {
        let mut table: Table = toml::from_str("a.c = 1\nd = 2\n").unwrap();
        set(&mut table, "a.b", Some(Value::Integer(3)));
        set(&mut table, "e.f", Some(Value::Integer(4)));
        // `d` is no table, so a save fails too.
        set(&mut table, "d.x", Some(Value::Integer(5)));
        set(&mut table, "g.h", None);
        assert_eq!(
            table,
            toml::from_str("a = { b = 3, c = 1 }\nd = 2\ne.f = 4\n").unwrap()
        );
        set(&mut table, "a.b", None);
        assert_eq!(table["a"], toml::from_str::<Table>("c = 1").unwrap().into());
    }

    #[test]
    fn a_value_is_shown_on_one_line() {
        assert_eq!(shown(&Value::String("a\nb\u{2028}c".into())), "a b c");
        assert_eq!(shown(&Value::Float(18.0)), "18");
    }
}
