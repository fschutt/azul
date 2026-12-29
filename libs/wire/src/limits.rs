//! The one table of the limits of single fields and of bodies. The limits of a whole connection, such as the streams at one time, stand in
//! `azlin_contract::native`; the node says them in its answer to `hello`.
//!
//! They are constants. A node that wants less refuses with a status, it does not change what a header may look like.

use azlin_content::pack::HARD_MAX;
use azlin_sync_node::HEAD_MAX;

const KIB: u32 = 1024;
const MIB: u64 = 1024 * 1024;

/// The most bytes of one object. Every object is a pack, so it is the longest pack that `azlin_content` makes or reads.
pub const OBJECT_MOST: u32 = HARD_MAX.get();

/// The most bytes of the signed record of a restore, which `object_get` reads too: 100,000 chains (`azlin_chain::MAX_PINNED_CHAINS`), each with its
/// kind, its id, a number and a hash, in at most 90 bytes, and the signatures.
pub const RESTORE_MOST: u64 = 9 * MIB;

/// The most names in one `delete`, and the most entries in one answer to `object_list`.
pub const NAMES_MOST: u32 = 1000;

/// The most bytes of the name of an object of the repository, `log/00000000000000a7-3f9c`.
pub const REPOSITORY_NAME_MOST: u32 = 160;
/// The most parts between the slashes of such a name.
pub const REPOSITORY_NAME_PARTS: usize = 4;

/// The most bytes of the body of `hello`: the three below and what CBOR adds.
pub const HELLO_BODY_MOST: u64 = 36 * KIB as u64;
/// A credential with its certificate. In suite 3 the two have about 12.6 KB; `azlin_creds::DOCUMENT_MAX` is the same number.
pub const CREDENTIAL_MOST: u32 = 24 * KIB;
/// The public key of a device or an app. In suite 3 it has 2,626 bytes.
pub const PUBLIC_KEY_MOST: u32 = 4 * KIB;
/// A set of signatures. In suite 3 it has 4,765 bytes.
pub const SIGNATURES_MOST: u32 = 7 * KIB;

/// The most bytes of the question of `refresh`: who asks, and a token or a set of signatures.
pub const REFRESH_BODY_MOST: u64 = 8 * KIB as u64;
/// The most bytes of the answer to `refresh`: a credential with its certificate, the next token, a few words.
pub const REFRESH_ANSWER_MOST: u64 = 32 * KIB as u64;

/// The most bytes of a signed map, and of the signed list of the seeds.
pub const MAP_MOST: u64 = 8 * MIB;

/// The most bytes of a head, as the metadata group keeps it.
pub const HEAD_MOST: u64 = HEAD_MAX.get();

/// The longest wait that a node may ask for, in milliseconds: one hour.
pub const WAIT_MOST_MS: u64 = 3_600_000;

/// The last second of the year 9999. A later time is a fault of whoever wrote it, and every calendar can still show this one.
pub const TIME_MOST: u64 = 253_402_300_799;

/// The other servers that `overloaded` names.
pub const OTHERS_MOST: u32 = 8;
