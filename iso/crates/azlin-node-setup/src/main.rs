//! `azlin-node-setup`: started by the owner's app over SSH, in the rescue system of a new server. See the crate `azlin-orders`, module `server`.

use std::process::ExitCode;

#[cfg(all(unix, not(feature = "trial")))]
fn main() -> ExitCode {
    azlin_orders::server::main(azlin_node_setup::server::Setup::here())
}

#[cfg(all(unix, feature = "trial"))]
fn main() -> ExitCode {
    match azlin_node_setup::server::trial::setup() {
        Ok(setup) => azlin_orders::server::main(setup),
        Err(why) => {
            eprintln!("azlin-node-setup: {why}");
            ExitCode::from(2)
        }
    }
}

#[cfg(not(unix))]
fn main() -> ExitCode {
    eprintln!("azlin-node-setup runs in the rescue system of a server.");
    ExitCode::from(2)
}
