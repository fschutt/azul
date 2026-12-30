//! The secret keys of one server and of the metadata group: who holds them, what they sign, and what the server remembers about them.
//!
//! ```text
//!  the store                                        the keeper: a program of its own on a server, without a network
//!  keys::Keys, papers ──► way::Way ══ words ═══════► keeper::Keeper ──► the seed, the open key of the group
//!  Control, Net, sm   ──►                                          ──► its files: pins, others, identity
//! ```
//!
//! On the side of the store:
//! - [`keys::Keys`]: what the rest of the node asks about the keys of the group: a credential with these facts, the next step of the keys.
//! - [`papers`]: the four documents that the group signs for everybody: the heads of a team log and of a space, the time, the ends of logs.
//! - [`standing`]: what a server asks when somebody shows it a credential.
//! - [`ask`]: how the leader gets the box keys of the other voters.
//! - [`way`]: how a question reaches the keeper, in the same process or in another one ([`far`]).
//!
//! On the way:
//! - [`words`]: each question with its answer. One that gives a key of the group out, or has any bytes signed, does not exist.
//! - [`form`]: how the values of a question are written.
//!
//! On the side of the keeper:
//! - [`program`]: `azinit keys`.
//! - [`keeper`]: what it checks before it answers.
//! - [`clock`]: which times are signed: those near the clock of this server.
//! - [`counts`]: how much one account gets in an hour.
//! - [`holder`]: opens and seals with the key of this server, for the servers that the newest signed map names as voters.
//! - [`boxes`]: opens what is sealed to this server for the store.
//! - [`others`]: the box keys of the other voters. The map names the hash of each.
//! - [`pins`]: the numbers of the keys in a file beside the database, so that a database of last week brings no old key back.
//! - [`identity`]: a new identity key until the signed map names it.
//!
//! What the leader does with them, and when, stands in `meta::registry::upkeep`.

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

use azlin_regbase::MetaGroupId;
use azlin_registry::keys::RotationRules;

#[cfg(test)]
pub(crate) mod apart;
pub mod ask;
#[cfg(test)]
pub(crate) mod bed;
pub mod boxes;
pub mod clock;
mod counts;
pub mod far;
mod form;
#[cfg(test)]
mod gate_test;
pub mod holder;
pub mod identity;
pub mod keeper;
pub mod keys;
pub mod others;
pub mod papers;
pub mod pins;
pub mod program;
pub mod standing;
pub mod way;
pub mod words;

pub use keys::Keys;
pub use pins::{Before, NotKept, Pins};
pub use way::Way;
pub use words::{NoStep, Step};

/// The group whose keys this server holds.
const GROUP: MetaGroupId = MetaGroupId::FIRST;

/// When a credential key gives way to the next one. It is no question of the leader's: the window of a certificate comes from it.
const RULES: RotationRules = RotationRules::DEFAULT;
