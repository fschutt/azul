//! The storage node: `init` (PID 1 of the image) and `s3d` (the S3 server).
//! `azctl` links this crate for its tests, the simulation and the shared utilities,
//! the `azinit` binary is what the image runs.

#![deny(unsafe_code)]
// init (PID 1) and s3d live here, not in main.rs: no panic paths in the node's library either
// (ENTERPRISE27 n12); a test may unwrap
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing,
        clippy::unreachable,
        clippy::todo,
        clippy::unimplemented
    )
)]
#![allow(
    clippy::type_complexity,
    clippy::too_many_arguments,
    clippy::large_enum_variant
)]
// ARCH30-3: the one place the test targets are excused (scripts/lints.py counts every other call): a test asks the file system it just
// built, and a failed stat fails its assertion. Production code is not under it: the lib built without `cfg(test)` still reports.
#![cfg_attr(
    test,
    allow(
        clippy::disallowed_methods,
        reason = "a test asserts on the files it made: a failed stat fails the assertion"
    )
)]

pub mod contract;
#[cfg(target_os = "linux")]
pub mod init;
pub mod s3d;
pub mod util;
