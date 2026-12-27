//! `ivaldi check-page <file>`. `docs/PAGE-FORMAT.md`, "Checking a file", gives its exit
//! codes and the form of its messages, which other repos' tests rely on.

use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::os::unix::fs::FileTypeExt;
use std::path::Path;
use std::process::ExitCode;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::Duration;

use ivaldi::page::{self, Problem};

const INVALID: u8 = 1;
const NOT_CHECKED: u8 = 2;

/// How long a named pipe may take to be opened for writing.
const WRITER_WAIT: Duration = Duration::from_secs(1);

/// Checks the file that `args`, the arguments after `check-page`, names.
pub fn run(args: &[OsString]) -> ExitCode {
    let [file] = args else {
        report(format_args!("ivaldi: usage: ivaldi check-page <file>"));
        return ExitCode::from(NOT_CHECKED);
    };
    let file = Path::new(file);
    let source = match read(file) {
        Ok(source) => source,
        Err(error) => {
            report(format_args!(
                "ivaldi: cannot read {}: {error}",
                one_line(file)
            ));
            return ExitCode::from(NOT_CHECKED);
        }
    };
    let Err(problems) = page::parse(&source) else {
        return ExitCode::SUCCESS;
    };
    let file = one_line(file);
    for Problem { line, message } in problems {
        match line {
            Some(line) => report(format_args!("{file}:{line}: {message}")),
            None => report(format_args!("{file}: {message}")),
        }
    }
    ExitCode::from(INVALID)
}

/// Reads all of `file`. A named pipe that nothing opens for writing is an error and not
/// a wait without end.
fn read(file: &Path) -> io::Result<Vec<u8>> {
    // The open of such a pipe waits for a writer, so another thread does it. One that
    // still waits ends with the program.
    let (opened, is_open) = mpsc::channel();
    let path = file.to_owned();
    let reader = thread::spawn(move || {
        let file = File::open(path);
        let _ = opened.send(());
        let mut contents = Vec::new();
        file?.read_to_end(&mut contents)?;
        Ok(contents)
    });
    // Only the open of a pipe has a time limit. Any other slow file is waited for, and
    // so is a writer that has opened the pipe.
    if is_open.recv_timeout(WRITER_WAIT) == Err(RecvTimeoutError::Timeout)
        && fs::metadata(file).is_ok_and(|found| found.file_type().is_fifo())
    {
        return Err(io::Error::other("nothing opened the pipe for writing"));
    }
    reader
        .join()
        .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
}

/// The name of `file` as it was given, but with its line breaks and other control
/// characters escaped, so that a message stays on one line.
pub fn one_line(file: &Path) -> String {
    let mut name = String::new();
    for c in file.to_string_lossy().chars() {
        if c.is_control() || matches!(c, '\u{2028}' | '\u{2029}') {
            name.extend(c.escape_default());
        } else {
            name.push(c);
        }
    }
    name
}

/// Writes one line to stderr. The exit code still tells the result when stderr is closed.
fn report(line: std::fmt::Arguments) {
    let _ = writeln!(io::stderr(), "{line}");
}
