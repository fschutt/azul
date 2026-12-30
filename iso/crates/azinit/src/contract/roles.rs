//! The roles of the one binary: `azinit <role> ...` (ARCH28 RF28; the `children` and `exit`
//! interfaces). The supervisor starts s3d and logship by these words, the kernel's `poweroff_cmd`
//! is `<exe> poweroff`, and the binary's `main` dispatches on them: three places that spelled each
//! word by hand.

/// PID 1, or `azinit init` by hand.
pub const INIT: &str = "init";
/// The S3 server init supervises.
pub const S3D: &str = "s3d";
/// The log shipper init supervises.
pub const LOGSHIP: &str = "logship";
/// What the kernel's `poweroff_cmd` runs: it asks PID 1 for an orderly power-off.
pub const POWEROFF: &str = "poweroff";
/// On a server that was started from the ISO: carries out one order of its owner.
pub const SETUP: &str = "setup";
/// On the same server: takes one connection of the owner, and hands the order in it to init. It has no rights.
pub const SETUP_DOOR: &str = "setup-door";
