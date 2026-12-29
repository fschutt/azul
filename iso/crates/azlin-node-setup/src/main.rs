//! `azlin-node-setup`: started by the owner's app over SSH, in the rescue system of a new server. See the crate `azlin-orders`, module `server`.

use std::process::ExitCode;

#[cfg(unix)]
fn main() -> ExitCode {
    azlin_orders::server::main(azlin_node_setup::server::Setup::here())
}

#[cfg(not(unix))]
fn main() -> ExitCode {
    eprintln!("azlin-node-setup runs in the rescue system of a server.");
    ExitCode::from(2)
}
