//! The storage node: `init` (PID 1 of the image, §4.8) and `s3d` (the S3 server, §4). `azctl` links this
//! crate for its tests, the simulation and the shared utilities; the `azinit` binary is what the image
//! runs.

#![deny(unsafe_code)]
#![allow(
    clippy::type_complexity,
    clippy::too_many_arguments,
    clippy::large_enum_variant
)]

#[cfg(target_os = "linux")]
pub mod init;
pub mod s3d;
pub mod util;
