//! azlin-room-core: the sealed rooms AzMeet and AzChat share, without azul types.
//!
//! AzMeet's chat rooms are end-to-end encrypted (`apps/meet/CRYPTO.md`): every device has
//! its own identity, every room a link with an invite secret in its fragment, every message is
//! sealed with a room key that is sealed in turn to each member. AzChat is the same rooms with a
//! chat app on top, so the rules live here once and both apps use them:
//!
//! - [`crypto`]: the device identity, safety codes, the invite, room keys, seal and sign.
//! - [`strong`]: the keys and records of version 2 (suite 3 of `azlin-crypto`) and the 256-bit
//!   safety code. `crypto` keeps version 1 for reading.
//! - [`limits`]: the sizes the client and the meeting service agree on.
//! - [`invite`]: the invite key from the invite secret (AzCalendar includes this file by path).
//! - [`chatroom`]: the room as one device sees it, and what it sends: its record, a new room key
//!   when the members changed, messages, an admission, its leave; the records and history lists
//!   the peers exchange; an in-memory copy of the meeting service for the tests.
//! - [`delivery`]: which members have a record, and when the service gets it.
//! - [`chat`]: what a message text may hold.
//! - [`identity`]: where a device's seed lives (a file for tests; the keyring is each app's).
//! - [`roomlist`]: the rooms a device is in.
//! - [`find`]: finding the others and who dials whom, for a room, a conversation and a document.
//! - [`routing`]: which connections a record goes to.
//! - [`watch`]: the one request for all rooms, held by the service until something changes.
//! - [`rooms`]: AzMeet's room links, peers and relays (`azul-meet/src/rooms.rs`, compiled in by
//!   path as azlin-calendar-core does).
//!
//! The words a notice says are keys (`azul_appkit::phrase`); the resources that define them are
//! this crate's `resources/en.ftl` and `de.ftl` ([`WORDS_EN`], [`WORDS_DE`]), which each app adds
//! to its own.
//!
//! No file here names a primitive crate: the roles of `azlin-crypto` do the work (CRYPTO-43 and
//! CRYPTO-45 of the crypto audit).

pub mod chat;
pub mod chatroom;
pub mod crypto;
pub mod delivery;
pub mod duty;
pub mod entry;
pub mod find;
pub mod identity;
pub mod invite;
pub mod limits;
pub(crate) mod new_key;
pub mod posting;
pub mod roomlist;
pub mod routing;
pub mod strong;
pub mod watch;

/// AzMeet's room links, peers, relays and server choice: AzMeet's own `rooms.rs`, compiled in
/// here too, so both apps read links the same way.
#[path = "../../../apps/meet/src/rooms.rs"]
pub mod rooms;

/// The words this crate's notices use, in English (a Fluent resource; an app joins it to its own).
pub const WORDS_EN: &str = include_str!("../resources/en.ftl");
/// The words this crate's notices use, in German.
pub const WORDS_DE: &str = include_str!("../resources/de.ftl");

#[cfg(test)]
#[path = "secret_length_test.rs"]
mod secret_length_test;
