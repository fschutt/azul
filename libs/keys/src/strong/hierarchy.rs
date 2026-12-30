//! The key of a group on the strong lane (planning/architecture.md section 5.5 "Key hierarchy"). The keys of
//! a person are in [`person`](super::person), those of a space in [`space`](super::space).
//!
//! The key of a group is a KEM key pair of its own ([`new_group_key`]). The team log names the
//! public half and its number (`group_rekey`). Who gets it, and when a group needs another one,
//! says the crate `azlin-groupkeys`.

use azul_crypto::kem::{kem_keygen, KemPublic, KemSecret};
use azul_crypto::policy::Policy;
use azul_crypto::SuiteId;

use super::{unseal, wrap, Ctx, EntropyRng, Holds, Signer, StrongEnvelope, StrongError, Target};
use crate::ids::{Epoch, GroupId, KeyId};
use crate::member::KeyError;
use crate::seam::Entropy;

/// What an envelope with key `epoch` of `group` says about itself. `named` is the public half that the team log
/// names for it.
///
/// Caller: this module; a server, for [`StrongEnvelope::check`].
pub fn group_ctx(group: &GroupId, epoch: Epoch, named: &KemPublic) -> Ctx {
    Ctx { of: Holds::Group(*group), epoch, key: KeyId::of_kem(named) }
}

/// A new key of a group, from fresh randomness. It is made from no older key: whoever has the one
/// before learns nothing about this one.
///
/// # Errors
///
/// `Entropy`; `Crypto` for a suite that this build cannot seal with.
///
/// Caller: `azlin_groupkeys::reconcile`.
pub fn new_group_key(suite: SuiteId, ent: &mut dyn Entropy) -> Result<(KemPublic, KemSecret), StrongError> {
    let mut rng = EntropyRng::new(ent);
    let made = kem_keygen(suite, &mut rng);
    made.map_err(|error| rng.explain(error))
}

/// Wraps key `epoch` of a group to a member of it, or to the key of a group in it.
///
/// # Errors
///
/// As [`wrap`].
///
/// Caller: `azlin_groupkeys::reconcile`.
pub fn wrap_group_key(
    policy: &Policy,
    key: &KemSecret,
    group: &GroupId,
    epoch: Epoch,
    to: &KemPublic,
    signer: &Signer<'_>,
    ent: &mut dyn Entropy,
) -> Result<StrongEnvelope, StrongError> {
    let ctx = group_ctx(group, epoch, &key.public()?);
    wrap(policy, &Target { to, ctx: &ctx }, &key.to_bytes(), signer, ent)
}

/// Opens the wrap of key `epoch` of a group. `named` is the public half that the team log names for
/// this group and this number, never one that came with the envelope.
///
/// **The signature is not asked here.** The log says which key is the right one, so a right key is
/// right whoever has wrapped it. *Example.* Ben's laptop wrapped the key of "sales" to Anna and is
/// taken out a year later. Anna still opens the envelope. With a wrong key inside, the signature says
/// whose device made it ([`StrongEnvelope::signer`], [`StrongEnvelope::check`]).
///
/// # Errors
///
/// `CtxMismatch`: it says that it holds another key. `Crypto`: `me` does not open it, or a byte
/// was changed. `Key(BundleMismatch)`: another key is inside than the one that the log names.
///
/// Caller: `azlin_groupkeys::unlock`.
pub fn open_group_key(
    policy: &Policy,
    envelope: &StrongEnvelope,
    group: &GroupId,
    epoch: Epoch,
    named: &KemPublic,
    me: &KemSecret,
) -> Result<KemSecret, StrongError> {
    let plaintext = unseal(policy, envelope, &group_ctx(group, epoch, named), me)?;
    let key = KemSecret::from_bytes(named.suite, &plaintext)?;
    if key.public()? == *named {
        Ok(key)
    } else {
        Err(StrongError::Key(KeyError::BundleMismatch))
    }
}
