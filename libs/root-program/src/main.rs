//! `azlin-root`: started by the owner's app over SSH, by a timer of systemd, by itself for its part without the rights of root
//! ([`azlin_root::server::outside`]), and by the service of an upgrade ([`azlin_root::server::mail::program::upgrade`]). See the crate `azlin-orders`, module `server`.

use std::process::ExitCode;

#[cfg(unix)]
fn main() -> ExitCode {
    use azlin_root::server::{mail::program::upgrade, outside, Root};
    let mut words = std::env::args_os().skip(1);
    match (words.next(), words.next()) {
        (Some(word), None) if word == outside::WORD => outside::main(),
        (Some(word), None) if word == upgrade::WORD => upgrade::main(),
        (Some(_) | None, _) => azlin_orders::server::main(Root::here()),
    }
}

#[cfg(not(unix))]
fn main() -> ExitCode {
    eprintln!("azlin-root runs on a Linux server.");
    ExitCode::from(2)
}
