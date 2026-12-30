//! One wrap: the key of a group, sealed to one receiver: a direct member of the group, or a group in it.
//!
//! A wrap is public data. It says which key is inside (the group, the number and the id of the key) and for which
//! public key it is. Whose key that is stands in the team log, so a member with a new key needs a new wrap, and the old
//! one is no wrap of his any more.
//!
//! The device that makes a wrap signs it, and the server checks that (`StrongEnvelope::check`). Whoever opens
//! one compares the key inside with the one that the team log names. *Example.* Ben's stolen laptop wraps
//! some other key to Anna as "the key of sales". It does not open as the key of "sales", and the signature
//! says whose device made it.

use azlin_keys::strong::hierarchy::{group_ctx, open_group_key, wrap_group_key};
use azlin_keys::strong::{Signer, StrongEnvelope, StrongError};
use azlin_keys::{Entropy, Epoch, GroupId, KeyId};
use azul_crypto::kem::{KemPublic, KemSecret};
use azul_crypto::Policy;

use crate::tree::KeyRecord;

/// The place of a wrap: the group, the number of the key inside, and the key that it is sealed to. The
/// server's list of wrapped keys goes by the same three.
pub type Slot = (GroupId, Epoch, KeyId);

/// The key of `group` with the number `epoch`, sealed to the key `to`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wrap {
    /// The group whose key is inside.
    pub group: GroupId,
    /// The number of that key.
    pub epoch: Epoch,
    /// The public key that it is sealed to (`KeyId::of_kem`).
    pub to: KeyId,
    /// The sealed key, signed by the device that made it.
    pub envelope: StrongEnvelope,
}

impl Wrap {
    /// The place of this wrap.
    #[must_use]
    pub fn slot(&self) -> Slot {
        (self.group, self.epoch, self.to)
    }

    /// Whether the envelope is for the place where it lies. `named` is the key that the team log names there.
    /// (Who signed the envelope, and whether a byte was changed, the server has checked.)
    ///
    /// *Example.* Two laptops made a key 4 of "sales" at the same time, and the log has the one of Anna's. The
    /// envelopes from the other laptop say "key 4" too, but with another id, so they do not count.
    #[must_use]
    pub fn fits_its_place(&self, named: &KeyRecord) -> bool {
        let same_key = (self.group, self.epoch) == (named.group, named.epoch)
            && *self.envelope.ctx() == group_ctx(&named.group, named.epoch, &named.public);
        match self.envelope.rcpt() {
            Ok(head) => same_key && self.to.begins_with(&head),
            Err(_) => false,
        }
    }
}

/// A key to wrap: the group and the number it belongs to, and its secret.
pub(crate) struct KeyRef<'a> {
    pub group: GroupId,
    pub epoch: Epoch,
    pub secret: &'a KemSecret,
}

/// Seals the key of a group to a receiver.
pub(crate) fn seal_key(
    policy: &Policy,
    key: &KeyRef<'_>,
    to: &KemPublic,
    signer: &Signer<'_>,
    ent: &mut dyn Entropy,
) -> Result<Wrap, StrongError> {
    let (group, epoch) = (key.group, key.epoch);
    let envelope = wrap_group_key(policy, key.secret, &group, epoch, to, signer, ent)?;
    Ok(Wrap {
        group,
        epoch,
        to: KeyId::of_kem(to),
        envelope,
    })
}

/// Opens a wrap with the secret of the receiver. `named` is the public half that the team log names for this
/// group and this number, never one that came with the wrap.
///
/// # Errors
///
/// As `azlin_keys::strong::hierarchy::open_group_key`. `Key(BundleMismatch)` is the one that names somebody:
/// the device that made the envelope sealed another key than the one that the envelope says.
pub fn open_wrap(
    policy: &Policy,
    wrap: &Wrap,
    named: &KemPublic,
    receiver: &KemSecret,
) -> Result<KemSecret, StrongError> {
    let envelope = &wrap.envelope;
    open_group_key(policy, envelope, &wrap.group, wrap.epoch, named, receiver)
}
