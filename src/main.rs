//! Settings for the Midgard desktop environment. A placeholder for now: it
//! only reports its version.

use std::process::ExitCode;

const VERSION: &str = concat!(env!("CARGO_PKG_NAME"), " ", env!("CARGO_PKG_VERSION"));

fn main() -> ExitCode {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.len() == 1 && args[0] == "--version" {
        println!("{VERSION}");
        return ExitCode::SUCCESS;
    }
    eprintln!("ivaldi: no settings are implemented yet; only --version works");
    ExitCode::FAILURE
}
