//! The rules for the file as a whole, its top level and its sections.

use toml::de::{DeTable, DeValue};

use super::control::{self, Keys};
use super::table::{Report, Table, integer, shown_key};
use super::text::{is_name, is_text};
use super::{Page, Problem, SCHEMA, Section};

const PAGE_KEYS: [&str; 6] = ["schema", "title", "table", "help", "keywords", "section"];
const SECTION_KEYS: [&str; 3] = ["title", "help", "control"];

/// See [`super::parse`].
pub(super) fn read(source: &[u8]) -> Result<Page, Vec<Problem>> {
    let text = std::str::from_utf8(source).map_err(|error| {
        // The whole file, so that a bad byte at the start of a line is on that line.
        let lossy = String::from_utf8_lossy(source);
        let mut report = Report::new(&lossy);
        report.add(Some(error.valid_up_to()), "the file is not UTF-8");
        report.finish()
    })?;
    let mut report = Report::new(text);
    let document = match DeTable::parse(text) {
        Ok(document) => document,
        Err(error) => {
            let mut message = error.message().replace(char::is_control, " ");
            // The parser says where the second key is, but not which key it is.
            if message == "duplicate key"
                && let Some(key) = error.span().and_then(|span| key_name(&text[span]))
            {
                message = format!("{message} `{key}`");
            }
            report.add(
                error.span().map(|span| span.start),
                format!("the file is not valid TOML: {message}"),
            );
            return Err(report.finish());
        }
    };
    let top = Table::new(document.get_ref(), None);
    if !check_schema(&mut report, &top) {
        return Err(report.finish());
    }
    let page = read_page(&mut report, &top);
    let problems = report.finish();
    match page {
        Some(page) if problems.is_empty() => Ok(page),
        _ => Err(problems),
    }
}

/// The name of the key that is written as `written`, which may be quoted, on one line.
fn key_name(written: &str) -> Option<String> {
    let line = format!("{written} = 0");
    let table = DeTable::parse(&line).ok()?;
    let key = table.get_ref().keys().next()?;
    Some(shown_key(key.get_ref()))
}

/// Checks `schema`, and notes it in `report`. Gives `false` for a newer one, when nothing
/// else in the file may be checked. A file without a usable one is read as the newest.
fn check_schema(report: &mut Report, top: &Table) -> bool {
    let Some(value) = top.get("schema") else {
        top.missing(report, "schema");
        return true;
    };
    let offset = Some(value.span().start);
    let newer = match value.get_ref() {
        DeValue::Integer(number) => match integer(number) {
            Some(number) if number > SCHEMA => Some(number.to_string()),
            Some(number) if (1..=SCHEMA).contains(&number) => {
                report.schema = number;
                return true;
            }
            // Too large for 64 bits, and so newer too.
            None if !number.as_str().starts_with('-') => Some(number.as_str().to_owned()),
            _ => None,
        },
        _ => None,
    };
    match newer {
        Some(newer) => {
            report.add(
                offset,
                format!("`schema` is {newer}, and this ivaldi reads up to {SCHEMA}"),
            );
            false
        }
        None => {
            report.add(offset, "`schema` must be an integer of 1 or more");
            true
        }
    }
}

/// Gives `None` if a required part of the page cannot be read.
fn read_page(report: &mut Report, top: &Table) -> Option<Page> {
    top.allow_only(report, &PAGE_KEYS);
    let title = top.required_text(report, "title");
    let table = read_table_name(report, top);
    let help = top.text(report, "help");
    let keywords = read_keywords(report, top);
    // One list for the whole page, because a key may appear only once in the file.
    let mut keys = Keys::default();
    let sections = top
        .tables(report, "section")
        .iter()
        .map(|section| read_section(report, section, &mut keys))
        .collect();
    Some(Page {
        title: title?,
        table: table?,
        help,
        keywords,
        sections,
    })
}

fn read_table_name(report: &mut Report, top: &Table) -> Option<String> {
    if top.get("table").is_none() {
        top.missing(report, "table");
    }
    top.read(
        report,
        "table",
        "one name of ASCII letters, digits, `-` and `_`",
        |value| value.as_str().filter(|name| is_name(name)).map(Into::into),
    )
}

fn read_keywords(report: &mut Report, top: &Table) -> Vec<String> {
    let mut keywords = Vec::new();
    for entry in top.array(report, "keywords").unwrap_or_default() {
        match entry.get_ref().as_str().filter(|word| is_text(word)) {
            Some(word) => keywords.push(word.to_owned()),
            None => report.add(
                Some(entry.span().start),
                "`keywords` must hold only strings that are not blank and are one line",
            ),
        }
    }
    keywords
}

fn read_section(report: &mut Report, section: &Table, keys: &mut Keys) -> Section {
    section.allow_only(report, &SECTION_KEYS);
    let title = section.text(report, "title");
    let help = section.text(report, "help");
    let controls = section
        .tables(report, "control")
        .iter()
        .filter_map(|table| control::read(report, table, keys))
        .collect();
    Section {
        title,
        help,
        controls,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn only_message(source: &str) -> String {
        let problems = read(source.as_bytes()).unwrap_err();
        assert_eq!(problems.len(), 1, "{problems:?}");
        problems[0].message.clone()
    }

    fn page(title: &str, control: &str) -> String {
        format!(
            "schema = 1\ntitle = \"{title}\"\ntable = \"t\"\n[[section]]\n[[section.control]]\n\
             key = \"k\"\nlabel = \"K\"\n{control}\n"
        )
    }

    #[test]
    fn a_schema_too_large_for_64_bits_is_newer() {
        let message = only_message("colour = 1\nschema = 99999999999999999999\n");
        assert!(message.contains("reads up to"), "{message}");
    }

    #[test]
    fn an_integer_too_large_for_64_bits_is_a_problem() {
        let source = page("T", "type = \"integer\"\nmax = 99999999999999999999");
        assert!(only_message(&source).contains("`max`"));
    }

    #[test]
    fn a_unicode_line_separator_is_a_line_break() {
        let source = page("a\\u2028b", "type = \"text\"");
        assert!(only_message(&source).contains("`title`"));
    }
}
