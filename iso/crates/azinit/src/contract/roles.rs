//! The roles of the one binary: `azinit <role> ...` (ARCH28 RF28; the `children` and `exit`
//! interfaces). The supervisor starts s3d and the programs beside it by these words, the kernel's `poweroff_cmd`
//! is `<exe> poweroff`, and the binary's `main` dispatches on them: three places that spelled each
//! word by hand.

/// PID 1, or `azinit init` by hand.
pub const INIT: &str = "init";
/// The S3 server init supervises.
pub const S3D: &str = "s3d";
/// The log shipper init supervises.
pub const LOGSHIP: &str = "logship";
/// The door for `azlin/1` init supervises: it reads what strangers send, and has no key and no disk.
pub const DOOR: &str = "door";
/// Asks the control database for the store: the only program of the node that has the token.
pub const ROWS: &str = "rows";
/// Copies to another provider for the store: the only program that has the password for it.
pub const COPY: &str = "copy";
/// Has the secret keys of the server, and signs with them for the store and the door. It reaches no network.
pub const KEYS: &str = "keys";
/// Asks one disk one question for init, for example for its label. It has this disk, open to read, and nothing else.
pub const DISK: &str = "disk";
/// Becomes the image's `mkfs.xfs` for one blank disk, behind locks.
pub const FORMAT: &str = "format";
/// Checks one order of the operator to the machine for init, for example another private network. It opens the folder of its own numbers and no other file.
pub const ORDER: &str = "order";
/// Reads one packet from the network for init, for example the answer of a time server. It has this packet and nothing else.
pub const PACKET: &str = "packet";
/// What the kernel's `poweroff_cmd` runs: it asks PID 1 for an orderly power-off.
pub const POWEROFF: &str = "poweroff";
/// On a server that was started from the ISO: carries out one order of its owner.
pub const SETUP: &str = "setup";
/// On the same server: takes one connection of the owner, and hands the order in it to init. It has no rights.
pub const SETUP_DOOR: &str = "setup-door";
