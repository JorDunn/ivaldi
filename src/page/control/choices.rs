//! The rules of `choice` and `list`, which offer a set of values.

use super::super::table::{Report, Table};
use super::super::text::is_saveable;
use super::super::{Choice, Kind};

const CHOICE_KEYS: [&str; 2] = ["value", "label"];

/// The entries of `choices`.
struct Choices {
    list: Vec<Choice>,
    /// Whether every value could be read. Only then can a `default` be compared with
    /// them, without reporting one fault twice.
    complete: bool,
}

impl Choices {
    fn has(&self, value: &str) -> bool {
        self.list.iter().any(|choice| choice.value == value)
    }
}

fn read_choices(report: &mut Report, table: &Table) -> Choices {
    let entries = table.tables(report, "choices");
    // `tables` leaves out what is not a table.
    let written = table
        .get("choices")
        .and_then(|value| value.get_ref().as_array())
        .map_or(0, |array| array.len());
    let mut choices = Choices {
        list: Vec::new(),
        complete: written > 0 && written == entries.len(),
    };
    for entry in &entries {
        entry.allow_only(report, &CHOICE_KEYS);
        let label = entry.required_text(report, "label");
        if entry.get("value").is_none() {
            entry.missing(report, "value");
        }
        let value = entry.read(
            report,
            "value",
            "a string that is not empty and is one line",
            |value| value.as_str().filter(|value| is_saveable(value)),
        );
        match value {
            Some(value) if choices.has(value) => report.add(
                entry.offset_of("value"),
                format!("`value` \"{value}\" is already in `choices`"),
            ),
            // A missing label is reported, so the page is not used.
            Some(value) => choices.list.push(Choice {
                value: value.to_owned(),
                label: label.unwrap_or_default(),
            }),
            None => choices.complete = false,
        }
    }
    choices
}

pub(super) fn read_choice(report: &mut Report, table: &Table) -> Option<Kind> {
    let choices = read_choices(report, table);
    let custom = match table.get("custom") {
        Some(_) => table.boolean(report, "custom"),
        None => Some(false),
    };
    let default = table.string(report, "default");
    if let Some(default) = default {
        match custom {
            Some(true) if !is_saveable(default) => report.add(
                table.offset_of("default"),
                "`default` must not be empty and must be one line",
            ),
            Some(false) if choices.complete && !choices.has(default) => report.add(
                table.offset_of("default"),
                "`default` must be one of the values of `choices`",
            ),
            _ => {}
        }
    }
    Some(Kind::Choice {
        default: default.map(Into::into),
        choices: choices.list,
        custom: custom?,
    })
}

pub(super) fn read_list(report: &mut Report, table: &Table) -> Option<Kind> {
    let choices = read_choices(report, table);
    if table.get("default").is_none() {
        table.missing(report, "default");
    }
    let mut default: Vec<String> = Vec::new();
    for entry in table.array(report, "default").unwrap_or_default() {
        let offset = Some(entry.span().start);
        match entry.get_ref().as_str() {
            None => report.add(offset, "`default` must hold only strings"),
            Some(value) if default.iter().any(|earlier| earlier == value) => {
                report.add(offset, "`default` must hold each value only once");
            }
            Some(value) => {
                if choices.complete && !choices.has(value) {
                    report.add(offset, "`default` must hold only values of `choices`");
                }
                default.push(value.to_owned());
            }
        }
    }
    Some(Kind::List {
        default,
        choices: choices.list,
    })
}
