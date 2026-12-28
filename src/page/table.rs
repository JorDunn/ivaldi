//! Typed access to the keys of a TOML table, which records each problem with its line.

use toml::Spanned;
use toml::de::{DeInteger, DeTable, DeValue};

use super::text::is_text;
use super::{Problem, SCHEMA};

/// A value of the file, with where it is.
pub(super) type Value<'a> = Spanned<DeValue<'a>>;

/// The problems found so far, and the source that gives them their lines.
pub(super) struct Report<'a> {
    source: &'a str,
    /// Where each line break is, in order. A look-up here does not read the file again.
    newlines: Vec<usize>,
    problems: Vec<Problem>,
    /// The schema whose rules the file is read by.
    pub(super) schema: i64,
}

impl<'a> Report<'a> {
    pub(super) fn new(source: &'a str) -> Self {
        Self {
            source,
            newlines: source.match_indices('\n').map(|(at, _)| at).collect(),
            problems: Vec::new(),
            schema: SCHEMA,
        }
    }

    /// The line that holds the byte at `offset`, counted from 1.
    pub(super) fn line(&self, offset: usize) -> usize {
        let line = self.newlines.partition_point(|&at| at < offset) + 1;
        // The end of the file is on its last line, not on one after the last line break.
        let lines = self.newlines.len() + usize::from(!self.source.ends_with('\n'));
        line.min(lines.max(1))
    }

    /// Records a problem at the byte `offset`, or without a line.
    pub(super) fn add(&mut self, offset: Option<usize>, message: impl Into<String>) {
        let line = offset.map(|offset| self.line(offset));
        self.problems.push(Problem {
            line,
            message: message.into(),
        });
    }

    /// The problems, in the order of their lines.
    pub(super) fn finish(mut self) -> Vec<Problem> {
        self.problems.sort_by_key(|problem| problem.line);
        self.problems
    }
}

/// A table of the file.
pub(super) struct Table<'t, 'a> {
    entries: &'t DeTable<'a>,
    /// Where the table's header is. The top level has none.
    header: Option<usize>,
}

impl<'t, 'a> Table<'t, 'a> {
    pub(super) fn new(entries: &'t DeTable<'a>, header: Option<usize>) -> Self {
        Self { entries, header }
    }

    pub(super) fn get(&self, key: &str) -> Option<&'t Value<'a>> {
        self.entries.get(key)
    }

    /// Where `key` is, or else the table's header.
    pub(super) fn offset_of(&self, key: &str) -> Option<usize> {
        self.get(key)
            .map(|value| value.span().start)
            .or(self.header)
    }

    /// Records that `key`, which the table needs, is not there.
    pub(super) fn missing(&self, report: &mut Report, key: &str) {
        report.add(self.header, format!("`{key}` is missing"));
    }

    /// Reports each key for which `refuse` gives a message.
    pub(super) fn refuse_keys(&self, report: &mut Report, refuse: impl Fn(&str) -> Option<String>) {
        for key in self.entries.keys() {
            if let Some(message) = refuse(key.get_ref()) {
                report.add(Some(key.span().start), message);
            }
        }
    }

    /// Reports each key that is not in `known`.
    pub(super) fn allow_only(&self, report: &mut Report, known: &[&str]) {
        self.refuse_keys(report, |key| {
            (!known.contains(&key)).then(|| unknown_key(key))
        });
    }

    /// Reads `key` with `convert`, which gives `None` for a value that does not fit
    /// `expected`.
    pub(super) fn read<T>(
        &self,
        report: &mut Report,
        key: &str,
        expected: &str,
        convert: impl FnOnce(&'t DeValue<'a>) -> Option<T>,
    ) -> Option<T> {
        let value = self.get(key)?;
        let converted = convert(value.get_ref());
        if converted.is_none() {
            report.add(
                Some(value.span().start),
                format!("`{key}` must be {expected}"),
            );
        }
        converted
    }

    pub(super) fn string(&self, report: &mut Report, key: &str) -> Option<&'t str> {
        self.read(report, key, "a string", DeValue::as_str)
    }

    pub(super) fn boolean(&self, report: &mut Report, key: &str) -> Option<bool> {
        self.read(report, key, "`true` or `false`", DeValue::as_bool)
    }

    /// A string to show to the user.
    pub(super) fn text(&self, report: &mut Report, key: &str) -> Option<String> {
        self.read(
            report,
            key,
            "a string that is not blank and is one line",
            |value| value.as_str().filter(|text| is_text(text)).map(Into::into),
        )
    }

    /// As [`Table::text`], for a key that the table needs.
    pub(super) fn required_text(&self, report: &mut Report, key: &str) -> Option<String> {
        if self.get(key).is_none() {
            self.missing(report, key);
        }
        self.text(report, key)
    }

    /// The entries of the array `key`, if it is there and is an array.
    pub(super) fn array(&self, report: &mut Report, key: &str) -> Option<&'t [Value<'a>]> {
        self.read(report, key, "an array", |value| {
            value.as_array().map(|array| &array[..])
        })
    }

    /// The tables of the array `key`, which needs at least one. An entry that is not a
    /// table is reported and left out, and so makes the result incomplete.
    pub(super) fn tables(&self, report: &mut Report, key: &str) -> Vec<Table<'t, 'a>> {
        if self.get(key).is_none() {
            self.missing(report, key);
        }
        let Some(entries) = self.array(report, key) else {
            return Vec::new();
        };
        if entries.is_empty() {
            report.add(self.offset_of(key), format!("`{key}` needs an entry"));
        }
        entries
            .iter()
            .filter_map(|entry| {
                let offset = entry.span().start;
                let table = entry.get_ref().as_table();
                if table.is_none() {
                    report.add(Some(offset), format!("`{key}` must hold only tables"));
                }
                table.map(|table| Table::new(table, Some(offset)))
            })
            .collect()
    }
}

pub(super) fn unknown_key(key: &str) -> String {
    // A quoted TOML key may hold a line break, and a problem is one line.
    format!("`{}` is not a known key", shown_key(key))
}

/// `key` on one line, with its quotes as they are.
pub(super) fn shown_key(key: &str) -> String {
    let escaped = key.escape_debug().to_string();
    escaped.replace("\\'", "'").replace("\\\"", "\"")
}

/// The value of a TOML integer, if it fits 64 bits.
pub(super) fn integer(value: &DeInteger) -> Option<i64> {
    i64::from_str_radix(value.as_str(), value.radix()).ok()
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;

    #[test]
    fn many_problems_find_their_lines_without_reading_the_file_each_time() {
        const LINES: usize = 100_000;
        let source = "k = 1\n".repeat(LINES);
        let report = Report::new(&source);
        // The limit is far above what an index needs, also on a loaded computer, and far
        // below what counting from the start of the file each time needs.
        let start = Instant::now();
        for line in 0..LINES {
            assert_eq!(report.line(line * 6), line + 1);
            assert!(start.elapsed() < Duration::from_secs(60), "at line {line}");
        }
    }
}
