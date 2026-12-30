//! The contracts between init and the programs it starts and serves (ARCH28 RF28, REVIEW28
//! X-AR4-1 to X-AR4-5): init, s3d, logship, azctl, the rescue script and the kernel configuration
//! agreed on ports, schemes, file names, labels, request words and exit codes by spelling. The
//! server half of one of them became TLS-only and the hand-written client half in init did not
//! (REVIEW28 B7-1), and no test started the real server and ran the real client.
//!
//! One module per interface, compiled on every platform (`init/` is Linux-only: a pair test in
//! `tests.rs` that calls only what is compiled everywhere runs in the unit round of a Mac too, and
//! the ones that call init - all of `pairs.rs` and four of `tests.rs`'s, `cfg(target_os = "linux")` -
//! run where Linux does, the VM round):
//!
//! - [`exit`]: how an s3d run ended, as init reads it (and the classes that decide whether a
//!   release is rolled back);
//! - [`files`]: the names under `/run/azlin` that s3d and init share;
//! - [`orders`]: what the operator can order from a server, and what it answers;
//! - [`requests`]: the commands s3d leaves for init, typed on both sides;
//! - [`roles`]: the words the one binary is started with (`s3d`, `logship`, `poweroff`);
//! - [`started`]: the settings each program gets, and what init hands it after its locks are closed.
//!
//! The registry of the interfaces, with the pair test that drives the real server and the real
//! client of each, is `azlin_proto::interfaces::INTERFACES`: a new interface is a row there in
//! the commit that adds it.

pub mod exit;
pub mod files;
pub mod orders;
pub mod requests;
pub mod roles;
pub mod started;

pub use azlin_proto::interfaces::{Interface, INTERFACES};

#[cfg(test)]
mod tests;

/// The pair tests of the interfaces that call into `init/` (Linux-only, like `init/`).
#[cfg(all(test, target_os = "linux"))]
mod pairs;
