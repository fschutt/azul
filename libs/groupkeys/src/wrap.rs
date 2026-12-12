//! One wrap: the key of a group epoch, sealed to a member or to a child group.
//!
//! A wrap is public data. It is the envelope plus the names of what it holds and who can open it.
//! The envelope is made by `azul_crypto::seal::seal_to` under the suite of the recipient's key.
//! Its associated data is the context below, so a wrap cannot be moved to another slot: the group,
//! the epoch, the suite and the id of the wrapped key, and the recipient are all bound.

use azul_crypto::kem::{KemPublic, KemSecret};
use azul_crypto::seal;
use azul_crypto::{CryptoError, KeyId, Policy, Rng, SuiteId};

use crate::error::TreeError;
use crate::ids::{Epoch, GroupId, MemberId};

/// Who a wrap is for.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub enum WrapTo {
    /// A direct member of the group. The wrap is sealed to the member's key.
    Member(MemberId),
    /// A child group, at the epoch of its key the wrap is sealed to. A member of the child opens
    /// the child's key first and the parent's with it.
    Group(GroupId, Epoch),
}

/// The place of a wrap in the tree: the group, the epoch of the key it holds, and who it is for.
pub type Slot = (GroupId, Epoch, WrapTo);

/// The key of `group` at `epoch`, sealed to `to`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wrap {
    /// The group whose key this wrap holds.
    pub group: GroupId,
    /// The epoch of that key.
    pub epoch: Epoch,
    /// The suite of that key (its key pair), not the suite of the envelope.
    pub key_suite: SuiteId,
    /// The id of the public half of that key.
    pub key_id: KeyId,
    /// Who can open the wrap.
    pub to: WrapTo,
    /// The `AZX` envelope: the header names the recipient's suite and key id.
    pub envelope: Vec<u8>,
}

impl Wrap {
    /// The slot of this wrap.
    #[must_use]
    pub fn slot(&self) -> Slot {
        (self.group, self.epoch, self.to)
    }
}

const CONTEXT_LABEL: &[u8] = b"azlin group key wrap v1\0";

/// The associated data of a wrap.
pub(crate) fn context(
    group: &GroupId,
    epoch: Epoch,
    key_suite: SuiteId,
    key_id: &KeyId,
    to: &WrapTo,
) -> Vec<u8> {
    let mut ctx = Vec::with_capacity(CONTEXT_LABEL.len() + 16 + 4 + 2 + 16 + 1 + 16 + 4);
    ctx.extend_from_slice(CONTEXT_LABEL);
    ctx.extend_from_slice(&group.0);
    ctx.extend_from_slice(&epoch.get().to_be_bytes());
    ctx.extend_from_slice(&key_suite.0.to_be_bytes());
    ctx.extend_from_slice(&key_id.0);
    match to {
        WrapTo::Member(m) => {
            ctx.push(1);
            ctx.extend_from_slice(&m.0);
        }
        WrapTo::Group(g, e) => {
            ctx.push(2);
            ctx.extend_from_slice(&g.0);
            ctx.extend_from_slice(&e.get().to_be_bytes());
        }
    }
    ctx
}

/// What sealing one wrap gave: the wrap, and the record of a weaker suite when a peer rule
/// allowed one.
pub(crate) struct Made {
    pub wrap: Wrap,
    pub weaker: Option<azul_crypto::policy::RuleUse>,
}

/// A key to wrap: the group and the epoch it belongs to, its secret and its public half.
pub(crate) struct KeyRef<'a> {
    pub group: GroupId,
    pub epoch: Epoch,
    pub secret: &'a KemSecret,
    pub public: &'a KemPublic,
}

/// Seals the key of a group to a recipient. A member is a peer of the policy (named by its
/// hex id), so a peer rule can allow a weaker suite for that one member. A child group is not.
pub(crate) fn seal_key(
    policy: &Policy,
    key: &KeyRef<'_>,
    to: WrapTo,
    to_public: &KemPublic,
    rng: &mut dyn Rng,
) -> Result<Made, CryptoError> {
    let key_suite = key.secret.suite();
    let key_id = key.public.key_id();
    let ctx = context(&key.group, key.epoch, key_suite, &key_id, &to);
    let plain = key.secret.to_bytes();
    let (envelope, weaker) = match to {
        WrapTo::Member(m) => {
            let sealed = seal::seal_to_peer(policy, &m.to_hex(), to_public, &ctx, &plain, rng)?;
            (sealed.bytes, sealed.weaker_by)
        }
        WrapTo::Group(..) => (seal::seal_to(policy, to_public, &ctx, &plain, rng)?, None),
    };
    Ok(Made {
        wrap: Wrap {
            group: key.group,
            epoch: key.epoch,
            key_suite,
            key_id,
            to,
            envelope,
        },
        weaker,
    })
}

/// Opens a wrap with the secret of the recipient. The key that comes out must be the one the
/// wrap names.
///
/// # Errors
///
/// `Crypto` with `WrongKey` (not the recipient's secret), `AuthFailed` (another slot, another
/// key id, changed bytes), `Refused` (the policy does not read the suite) or `Malformed`, and
/// `BadRecord` when the opened key is not the one the wrap names.
pub fn open_wrap(
    policy: &Policy,
    wrap: &Wrap,
    recipient: &KemSecret,
) -> Result<KemSecret, TreeError> {
    let ctx = context(
        &wrap.group,
        wrap.epoch,
        wrap.key_suite,
        &wrap.key_id,
        &wrap.to,
    );
    let plain = seal::open(policy, recipient, &ctx, &wrap.envelope)?;
    let key = KemSecret::from_bytes(wrap.key_suite, &plain)?;
    if key.public()?.key_id() != wrap.key_id {
        return Err(TreeError::BadRecord("wrap-key-id"));
    }
    Ok(key)
}
