//! The installed program. It has no options: the folder, the bus and the owner of the files
//! are fixed, so that nobody can point a program that runs as root somewhere else.

#![forbid(unsafe_code)]

use std::process::ExitCode;

use network_helper::netlink::Kernel;
use network_helper::service::{Setup, run};

fn main() -> ExitCode {
    if std::env::args_os().len() > 1 {
        eprintln!("ivaldi-network-helper takes no arguments");
        return ExitCode::from(2);
    }
    // It could change nothing, and has no business on the system bus.
    if !rustix::process::geteuid().is_root() {
        eprintln!("ivaldi-network-helper is a system service, which the bus starts as root");
        return ExitCode::from(2);
    }
    let result = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| error.to_string())
        .and_then(|runtime| {
            runtime
                .block_on(run(Setup::installed(), Kernel))
                .map_err(|error| error.to_string())
        });
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("Cannot run: {error}");
            ExitCode::FAILURE
        }
    }
}
