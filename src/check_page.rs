//! `ivaldi check-page <file>`. `docs/PAGE-FORMAT.md`, "Checking a file", gives its exit
//! codes and the form of its messages, which other repos' tests rely on.

use std::ffi::OsString;
use std::fs::{File, OpenOptions};
use std::io::{self, ErrorKind, Read, Write};
use std::os::unix::fs::{FileTypeExt, OpenOptionsExt};
use std::path::Path;
use std::process::ExitCode;
use std::thread;
use std::time::{Duration, Instant};

use ivaldi::page::{self, Problem};

const INVALID: u8 = 1;
const NOT_CHECKED: u8 = 2;

/// Linux's `O_NONBLOCK`, which the standard library does not name. The value is that of
/// x86-64 and AArch64.
const O_NONBLOCK: i32 = 0o4000;
/// How long a pipe that has given nothing may take to get a writer.
const WRITER_WAIT: Duration = Duration::from_secs(1);
/// The pause before another try to read a file that has nothing yet.
const RETRY: Duration = Duration::from_millis(10);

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

/// Reads all of `file`. A pipe is read until its writer closes it, but one that nothing
/// writes to is an error and not a wait without end.
fn read(file: &Path) -> io::Result<Vec<u8>> {
    // A plain open of a named pipe waits for a writer, so the file is opened without
    // waiting, and its type is then asked of what was opened.
    let mut opened: File = OpenOptions::new()
        .read(true)
        .custom_flags(O_NONBLOCK)
        .open(file)?;
    let is_pipe = opened.metadata()?.file_type().is_fifo();
    let start = Instant::now();
    let mut contents = Vec::new();
    let mut part = [0; 8192];
    loop {
        match opened.read(&mut part) {
            // A pipe also reads as ended while it has no writer yet.
            Ok(0) if is_pipe && contents.is_empty() => {
                if start.elapsed() >= WRITER_WAIT {
                    return Err(io::Error::other("nothing writes to the pipe"));
                }
                thread::sleep(RETRY);
            }
            Ok(0) => return Ok(contents),
            Ok(length) => contents.extend_from_slice(&part[..length]),
            // The writer has not written the next part yet.
            Err(error) if error.kind() == ErrorKind::WouldBlock => thread::sleep(RETRY),
            Err(error) if error.kind() == ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
}

/// The name of `file` as it was given, but with its line breaks and other control
/// characters escaped, so that a message stays on one line.
fn one_line(file: &Path) -> String {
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
