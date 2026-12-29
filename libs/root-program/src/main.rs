//! `azlin-root`: started by the owner's app over SSH, and by a timer of systemd. See the crate `azlin-orders`, module `server`.

use std::process::ExitCode;

#[cfg(unix)]
fn main() -> ExitCode {
    azlin_orders::server::main(azlin_root::server::Root::here())
}

#[cfg(not(unix))]
fn main() -> ExitCode {
    eprintln!("azlin-root runs on a Linux server.");
    ExitCode::from(2)
}
