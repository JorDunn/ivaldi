//! Page files: the parser, and the form model that the window draws.
//!
//! `docs/PAGE-FORMAT.md` is the contract. This module has no UI code and does not
//! read files or arguments.

mod control;
mod file;
mod table;
mod text;
mod value;

pub use value::{Reading, set, shown};

/// The newest version of the page format that this program reads.
pub const SCHEMA: i64 = 2;

/// The largest page file, in bytes. It keeps a file from freezing the window that draws it,
/// and is far above what a page with a hundred settings needs.
pub const MAX_SIZE: usize = 128 * 1024;

/// One reason why a page file is invalid.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    /// The line in the file, counted from 1, where it is known.
    pub line: Option<usize>,
    /// One line of text that names the key at fault in backticks.
    pub message: String,
}

/// A valid page file.
#[derive(Debug, Clone, PartialEq)]
pub struct Page {
    pub title: String,
    /// The app's table in `config.toml`.
    pub table: String,
    pub help: Option<String>,
    pub keywords: Vec<String>,
    pub sections: Vec<Section>,
}

/// A group of controls.
#[derive(Debug, Clone, PartialEq)]
pub struct Section {
    pub title: Option<String>,
    pub help: Option<String>,
    pub controls: Vec<Control>,
}

/// A control, which sets one key.
#[derive(Debug, Clone, PartialEq)]
pub struct Control {
    /// The key inside the page's table, with dots, as the file has it.
    pub key: String,
    pub label: String,
    pub help: Option<String>,
    pub unset_label: Option<String>,
    pub kind: Kind,
}

/// What a control's `type` is, with the keys that belong to that type.
#[derive(Debug, Clone, PartialEq)]
pub enum Kind {
    Toggle {
        default: bool,
    },
    Choice {
        default: Option<String>,
        choices: Vec<Choice>,
        custom: bool,
    },
    Integer {
        default: Option<i64>,
        min: Option<i64>,
        max: Option<i64>,
        step: i64,
        /// Where a step starts while there is no number. Never beside `default`.
        step_start: Option<i64>,
        unit: Option<String>,
    },
    Decimal {
        default: Option<f64>,
        min: Option<f64>,
        max: Option<f64>,
        step: f64,
        /// Where a step starts while there is no number. Never beside `default`.
        step_start: Option<f64>,
        unit: Option<String>,
    },
    Text {
        default: Option<String>,
    },
    File {
        default: Option<String>,
        extensions: Vec<String>,
    },
    Folder {
        default: Option<String>,
    },
    List {
        default: Vec<String>,
        choices: Vec<Choice>,
    },
}

/// One value of a `choice` or `list` control.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    pub value: String,
    pub label: String,
}

/// Reads the contents of a page file.
///
/// # Errors
///
/// Returns every problem in the file, in the order of their lines. A file that is not
/// UTF-8 or not TOML, that has a newer `schema` or that is larger than [`MAX_SIZE`], gives a
/// single problem.
pub fn parse(source: &[u8]) -> Result<Page, Vec<Problem>> {
    if source.len() > MAX_SIZE {
        return Err(vec![Problem {
            line: None,
            message: format!("the file is larger than {} KiB", MAX_SIZE / 1024),
        }]);
    }
    file::read(source)
}
