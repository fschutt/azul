//! The keys of a metadata group: who holds them, how they change, how a new one is tried (planning/
//! architecture.md section 2.4 "The voters hold the identity key and the credential key, both sealed to
//! each voter through the Raft log", section 1.4 rule 9 "New credentials are tested before they are used",
//! section 2.19 "Secrets on a storage node"; build unit S9, lane W1-S9f).
//!
//! A group has two kinds of keys. The IDENTITY key is named by the signed cluster map and lives for years;
//! it signs one thing, the certificate of a credential key. The CREDENTIAL key signs every credential and
//! changes every 30 days. Each is a pair of a classical and a post-quantum key, and both signatures count
//! only together.
//!
//! | file | what |
//! |---|---|
//! | [`cmd`] | [`KeyCmd`], the steps in the life of a key, and [`apply_key`], which applies one |
//! | [`custody`] | what a new key has to show before it is taken: copies for exactly the voters, its certificate, its number |
//! | [`life`] | tried, active, the one before, over, revoked; the tick [`sweep_keys`] |
//! | [`rotation`] | [`plan_rotation`]: what the leader has to do now |
//! | [`pins`] | [`KeyPins`]: what a server remembers outside the database, so that an old key does not sign again |
//! | [`holder`] | [`KeyHolder`], the seam of the program with the node's own key; [`open_live`]; the leader's acts |
//! | [`probe`] | the test of a new key |
//! | [`status`] | [`key_status`]: what the status line shows |
//! | [`standing`] | [`credential_key_standing`]: is the key of this credential one the group uses |
//! | [`refusal`] | [`KeyRefusal`], [`KeyOutcome`] |
//!
//! # What the locks are
//!
//! - A key is taken only with one sealed copy for each voter of the registry's own list, no more and no
//!   less.
//! - No key is active before every voter has checked a signature it made.
//! - A key that stops signing loses its sealed copies in the same step, and never comes back.
//! - A key ends on its day. Before that only the signed word of the operator ends it
//!   ([`crate::account::apply_key_revocation`]), and no order of the leader.
//! - Numbers only grow, also after the database was set back: each server keeps [`KeyPins`] elsewhere. Without
//!   them it opens nothing and lets nobody in.
//! - A key is sealed only to a server that the newest signed map names as one that may vote ([`KeyHolder`]).
//! - Everything that decides comes in as a parameter: the time of the entry, the anchors and voters of the
//!   registry, the rules and the pins from the program's start.

pub mod cmd;
pub mod custody;
pub mod holder;
pub mod life;
pub mod pins;
pub mod probe;
pub mod refusal;
pub mod rotation;
pub mod standing;
pub mod status;

#[cfg(test)]
mod tests;

pub use cmd::{apply_key, KeyCmd};
pub use custody::{KeyRows, Seals, EPOCH_STEP_MAX, KEY_BLOB_MAX, KEY_ROWS_KEPT, NO_END};
pub use holder::{
    identity_command, make_credential_key, open_identity, open_live, reseal_command,
    try_waiting_key, HolderError, KeyError, KeyHolder, LiveKey, SealLabel,
};
pub use life::{sweep_keys, KeySweep, CREDENTIAL_TAIL};
pub use pins::{AnchorsFault, EpochPin, KeyPins, PinFault, Pinned};
pub use refusal::{KeyOutcome, KeyRefusal};
pub use rotation::{
    plan_rotation, ForceWhy, OperatorNeed, PlanError, RotationPlan, RotationRules, RulesError,
    StagePlan, ROTATION_PERIOD, STAGE_LEAD, STAGE_RETRY,
};
pub use standing::{credential_key_standing, KeyStanding};
pub use status::{key_status, KeyStatus, KeyTrouble};
