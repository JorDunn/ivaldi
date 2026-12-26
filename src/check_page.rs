//! `ivaldi check-page <file>`. `docs/PAGE-FORMAT.md`, "Checking a file", gives its exit
//! codes and the form of its messages, which other repos' tests rely on.

use std::ffi::OsString;
use std::io::{self, Write};
use std::path::Path;
use std::process::ExitCode;

use ivaldi::page::{self, Problem};

const INVALID: u8 = 1;
const NOT_CHECKED: u8 = 2;

/// Checks the file that `args`, the arguments after `check-page`, names.
pub fn run(args: &[OsString]) -> ExitCode {
    let [file] = args else {
        report(format_args!("ivaldi: usage: ivaldi check-page <file>"));
        return ExitCode::from(NOT_CHECKED);
    };
    let file = Path::new(file);
    let source = match std::fs::read(file) {
        Ok(source) => source,
        Err(error) => {
            report(format_args!(
                "ivaldi: cannot read {}: {error}",
                file.display()
            ));
            return ExitCode::from(NOT_CHECKED);
        }
    };
    let Err(problems) = page::parse(&source) else {
        return ExitCode::SUCCESS;
    };
    for Problem { line, message } in problems {
        let file = file.display();
        match line {
            Some(line) => report(format_args!("{file}:{line}: {message}")),
            None => report(format_args!("{file}: {message}")),
        }
    }
    ExitCode::from(INVALID)
}

/// Writes one line to stderr. The exit code still tells the result when stderr is closed.
fn report(line: std::fmt::Arguments) {
    let _ = writeln!(io::stderr(), "{line}");
}
