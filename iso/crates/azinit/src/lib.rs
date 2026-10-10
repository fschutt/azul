//! The storage node. `init` is PID 1 of the node image (Linux only), `s3d` is the S3 server, and
//! `util` holds the helpers both use. The `azinit` binary runs one of them. `azctl` links this crate
//! too and reuses much of its code.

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
