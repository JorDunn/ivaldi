//! Customize the Midgard desktop: the settings window, and the `check-page` command, which
//! needs no display.

mod check_page;
mod file_picker;
mod focus;
mod notice;
mod pages;
#[cfg(test)]
mod testing;
mod window;

use std::process::ExitCode;

const VERSION: &str = concat!(env!("CARGO_PKG_NAME"), " ", env!("CARGO_PKG_VERSION"));

fn main() -> ExitCode {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    match args.first() {
        None => open_window(),
        Some(arg) if arg == "--version" && args.len() == 1 => {
            println!("{VERSION}");
            ExitCode::SUCCESS
        }
        Some(arg) if arg == "check-page" => check_page::run(&args[1..]),
        Some(_) => {
            eprintln!("ivaldi: usage: ivaldi [--version | check-page <file>]");
            ExitCode::FAILURE
        }
    }
}

fn open_window() -> ExitCode {
    // iced panics when there is no display.
    let has_display = ["WAYLAND_DISPLAY", "WAYLAND_SOCKET"]
        .iter()
        .any(|name| std::env::var_os(name).is_some_and(|value| !value.is_empty()));
    if !has_display {
        eprintln!("ivaldi: the settings window needs a Wayland display");
        return ExitCode::FAILURE;
    }
    match window::run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("ivaldi: the settings window cannot open: {error}");
            ExitCode::FAILURE
        }
    }
}
