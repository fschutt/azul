//! The wrapped keys that come with a change of a member list.
//!
//! The group keeps every key sealed and can open none. It sees to whom a key is wrapped, for which space and with which number. That is enough
//! to refuse a change that would shut somebody out without a word. Example: a manager makes a new key and forgets Bob. Bob could not read
//! anything new, and nobody would know why. So the change needs a key for everybody who stays, and says for whom one is missing.
//!
//! Two checks, at two places:
//!
//! - [`check`] runs on every server of the group, in the step that takes the change: exactly the needed keys, each to the newest public key of
//!   whoever should get it.
//! - [`sound`] looks at the signature of every sealed key. The server that somebody talks to asks it before the group hears of the change. A
//!   change has up to 1,000 keys, and 1,000 signatures take about half a second. Done in the step itself, every server of the group would do
//!   them, and nobody else could write meanwhile.

use std::collections::{BTreeMap, BTreeSet};

use azlin_keys::envelope::Ctx;
use azlin_keys::strong::check::Expected;
use azlin_keys::strong::{StrongEnvelope, StrongError, StrongPublic};
use azlin_regbase::SpaceId;
use azlin_seams::{DeviceId, Epoch, KeyId};
use azlin_spaces::{ChainWrapNeed, Grantee, WrapNeed};
use azlin_teamlog::{KeysNow, NewestKey, SealsTo, TeamState};
use azlin_wire::limits::ENVELOPES_MOST;
use azlin_wire::verbs::{KeyOf, WhyUnsound, WrapKind, WrappedKey};
use azul_crypto::policy::Policy;

use crate::space_rows::{KeyFor, KeyRow};

/// Whose public key a key for this one is sealed to.
///
/// `None`: somebody of another account has his key in the log of that account, and whoever has a link has it in the link.
#[must_use]
pub const fn seals_to(to: &Grantee) -> Option<SealsTo> {
    match to {
        Grantee::Member(member) => Some(SealsTo::Member(*member)),
        Grantee::Group(group) => Some(SealsTo::Group(*group)),
        Grantee::External { .. } | Grantee::Capability(_) => None,
    }
}

/// What is wrong with the keys of a change.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum KeyRefused {
    #[error("no key {epoch} came for {to:?}")]
    NoneFor { to: Grantee, epoch: Epoch },
    #[error("key {of} did not come, wrapped to the next one")]
    NoLink { of: Epoch },
    /// It came twice, this change has no place for it, or it is wrapped to a public key that does not count any more.
    #[error("a key {epoch} came that this change does not need")]
    NotNeeded { epoch: Epoch },
    #[error("a key {epoch} is named as the one of another space, a group or a person")]
    OfSomethingElse { epoch: Epoch },
    /// His key lies in the log of another account, or nowhere.
    #[error("this account has no public key of {0:?}")]
    NoPublicKey(Grantee),
}

/// The keys that a change needs by the rules of the member list.
pub(super) struct Needs<'a> {
    pub wraps: &'a [WrapNeed],
    pub links: &'a [ChainWrapNeed],
}

/// Checks that exactly the needed keys came, and says which rows they are.
///
/// Whoever has no good public key at the moment is left out. Example: somebody was taken out of the group "sales" this morning, and nobody has
/// made its new key yet. A new key of the space that is sealed to the old key of "sales" could be opened by the one who left. So the space gets
/// its key without "sales", and the wrap for "sales" comes later with `keys_add`. A removal never waits for the key of a group.
///
/// A change has room for 1,000 keys. A space with more people gets the first 1,000 with the change and the others with `keys_add` as well.
///
/// # Errors
///
/// One is missing, one is too many, or one is for something else.
pub(super) fn check(
    space: SpaceId,
    keys: &[WrappedKey],
    needs: &Needs<'_>,
    gets_keys: impl Fn(&Grantee) -> bool,
    now: &KeysNow<'_>,
) -> Result<Vec<KeyRow>, KeyRefused> {
    let mut wanted: BTreeMap<(Epoch, KeyId), Vec<Grantee>> = BTreeMap::new();
    for need in needs.wraps.iter().filter(|need| gets_keys(&need.to)) {
        let whom = seals_to(&need.to).ok_or(KeyRefused::NoPublicKey(need.to))?;
        match now.of(whom) {
            NewestKey::Good { id } => {
                wanted.entry((need.epoch, id)).or_default().push(need.to);
            }
            NewestKey::Due | NewestKey::NoneYet | NewestKey::Nobody => {}
        }
    }
    let mut links: BTreeSet<Epoch> = needs.links.iter().map(|link| link.of).collect();
    let mut rows = Vec::new();
    for key in keys {
        let epoch = key.epoch;
        if key.of != (KeyOf::Space { space }) {
            return Err(KeyRefused::OfSomethingElse { epoch });
        }
        let whose: Vec<KeyFor> = match key.kind {
            WrapKind::SpaceKey => {
                let whose = wanted.remove(&(epoch, key.recipient));
                let whose = whose.ok_or(KeyRefused::NotNeeded { epoch })?;
                whose.into_iter().map(KeyFor::Somebody).collect()
            }
            WrapKind::Older => {
                if !links.remove(&epoch) {
                    return Err(KeyRefused::NotNeeded { epoch });
                }
                vec![KeyFor::NextKey]
            }
            // They belong to a person, a group or the log of the team, or to a grant that only sends files.
            WrapKind::MemberKey
            | WrapKind::GroupKey
            | WrapKind::Escrow
            | WrapKind::Names
            | WrapKind::Recovery
            | WrapKind::RequestAddress => return Err(KeyRefused::NotNeeded { epoch }),
        };
        rows.extend(whose.into_iter().map(|to| KeyRow {
            to,
            key: key.clone(),
        }));
    }
    if let Some(of) = links.first() {
        return Err(KeyRefused::NoLink { of: *of });
    }
    let is_full = u32::try_from(keys.len()).is_ok_and(|came| came >= ENVELOPES_MOST);
    let left = wanted.iter().find_map(|((epoch, _), whose)| {
        let to = whose.first()?;
        Some(KeyRefused::NoneFor {
            to: *to,
            epoch: *epoch,
        })
    });
    match left {
        Some(why) if !is_full => Err(why),
        Some(_) | None => Ok(rows),
    }
}

/// What stands on the outside of a key of a space. `None`: a key of this kind is none of a space.
fn context(space: &SpaceId, kind: WrapKind, epoch: Epoch) -> Option<Ctx> {
    match kind {
        WrapKind::SpaceKey => Some(Ctx::space_epoch(space, epoch)),
        WrapKind::Older => Some(Ctx::chain(space, epoch)),
        WrapKind::MemberKey
        | WrapKind::GroupKey
        | WrapKind::Escrow
        | WrapKind::Names
        | WrapKind::Recovery
        | WrapKind::RequestAddress => None,
    }
}

/// A sealed key that is not what the message says.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("the sealed key {epoch} is wrong: {why:?}")]
pub struct Unsound {
    pub epoch: Epoch,
    pub why: WhyUnsound,
}

/// Looks at the outside of every sealed key of a space and at its signature. It needs no secret.
///
/// `signer` is the device that signed the change, and it signed the keys too. Its public keys come from the log of the team and never from the
/// change.
///
/// # Errors
///
/// The first one that is wrong.
///
/// Caller: the server that somebody sends a change to, before it hands it to the group.
pub fn sound(
    space: &SpaceId,
    signer: &DeviceId,
    keys: &[WrappedKey],
    team: &TeamState,
) -> Result<(), Unsound> {
    let device = team.device(signer);
    let public = device.map(|device| StrongPublic::from_bytes(&device.keys.columns().to_bytes()));
    let policy = Policy::strongest();
    for key in keys {
        let epoch = key.epoch;
        let wrong = |why| Unsound { epoch, why };
        let Some(Ok(public)) = &public else {
            return Err(wrong(WhyUnsound::Signer));
        };
        let context = context(space, key.kind, epoch).ok_or(wrong(WhyUnsound::Context))?;
        let expected = Expected {
            ctx: &context,
            to: &key.recipient,
            signer,
            keys: &public.verify,
        };
        StrongEnvelope::from_bytes(&policy, key.envelope.as_bytes())
            .and_then(|envelope| envelope.check(&policy, &expected))
            .map_err(|why| wrong(why_unsound(&why)))?;
    }
    Ok(())
}

const fn why_unsound(why: &StrongError) -> WhyUnsound {
    match why {
        StrongError::CtxMismatch => WhyUnsound::Context,
        StrongError::OtherSigner => WhyUnsound::Signer,
        StrongError::OtherRecipient => WhyUnsound::Recipient,
        StrongError::Unverified(_) => WhyUnsound::Signature,
        // The bytes are no envelope of a suite that counts. The others belong to opening and making one.
        StrongError::Malformed(_)
        | StrongError::Crypto(_)
        | StrongError::Entropy(_)
        | StrongError::Directory(_)
        | StrongError::Classic(_)
        | StrongError::Key(_)
        | StrongError::ChainLink { .. }
        | StrongError::Code(_)
        | StrongError::Ways(_)
        | StrongError::ChainOpen { .. } => WhyUnsound::Suite,
    }
}

#[cfg(test)]
#[path = "keys_test.rs"]
mod tests;
