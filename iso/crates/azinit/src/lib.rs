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

pub mod contract;
#[cfg(target_os = "linux")]
pub mod init;
pub mod s3d;
pub mod util;
