//! Customize the Midgard desktop. There is no window yet: the program reports its version
//! and checks page files.

mod check_page;

use std::process::ExitCode;

const VERSION: &str = concat!(env!("CARGO_PKG_NAME"), " ", env!("CARGO_PKG_VERSION"));

fn main() -> ExitCode {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.len() == 1 && args[0] == "--version" {
        println!("{VERSION}");
        return ExitCode::SUCCESS;
    }
    if args.first().is_some_and(|arg| arg == "check-page") {
        return check_page::run(&args[1..]);
    }
    eprintln!("ivaldi: no settings are implemented yet; only --version and check-page work");
    ExitCode::FAILURE
}
