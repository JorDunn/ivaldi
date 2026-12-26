//! The rules of `text`, `file` and `folder`, which save a string that the user types.

use super::super::Kind;
use super::super::table::{Report, Table};
use super::super::text::{is_extension, is_path, is_saveable};

/// The `default`, if `fits` accepts it.
fn read_default(
    report: &mut Report,
    table: &Table,
    expected: &str,
    fits: fn(&str) -> bool,
) -> Option<String> {
    table.read(report, "default", expected, |value| {
        value.as_str().filter(|value| fits(value)).map(Into::into)
    })
}

fn read_path(report: &mut Report, table: &Table) -> Option<String> {
    read_default(
        report,
        table,
        "a path of one line that starts with `/` or `~/`",
        is_path,
    )
}

fn read_extensions(report: &mut Report, table: &Table) -> Vec<String> {
    const RULE: &str = "`extensions` must hold only lowercase ASCII letters and digits";
    let Some(entries) = table.array(report, "extensions") else {
        return Vec::new();
    };
    if entries.is_empty() {
        report.add(
            table.offset_of("extensions"),
            "`extensions` needs an entry; leave it out to offer every file",
        );
    }
    let mut extensions = Vec::new();
    for entry in entries {
        match entry.get_ref().as_str().filter(|name| is_extension(name)) {
            Some(name) => extensions.push(name.to_owned()),
            None => report.add(Some(entry.span().start), RULE),
        }
    }
    extensions
}

pub(super) fn read_text(report: &mut Report, table: &Table) -> Option<Kind> {
    let default = read_default(
        report,
        table,
        "a string that is not empty and is one line",
        is_saveable,
    );
    Some(Kind::Text { default })
}

pub(super) fn read_file(report: &mut Report, table: &Table) -> Option<Kind> {
    Some(Kind::File {
        default: read_path(report, table),
        extensions: read_extensions(report, table),
    })
}

pub(super) fn read_folder(report: &mut Report, table: &Table) -> Option<Kind> {
    Some(Kind::Folder {
        default: read_path(report, table),
    })
}
