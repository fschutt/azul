//! What a sealed key says on its outside.
//!
//! The group can open no key. But every envelope says in clear text which key is inside, to whose public key it is sealed and which device made it,
//! and that device signed the text. So two things can be looked at without a secret:
//!
//! - [`Inside::fits`]: is it the key that the list names, for this receiver, made by the device that sends it? Every server of the group asks this
//!   in the step that takes the key.
//! - [`Sealer::signed`]: does the signature hold? The server that somebody talks to asks this before the group hears of the key. A change has up to
//!   1,000 keys, and 1,000 signatures take about half a second. Done in the step, every server would do them, and nobody else could write meanwhile.
//!
//! Example: Mallory's laptop seals a key of its own to Bob and calls it "key 8 of photos". The list names another id for key 8, so it is refused.
//! If it writes the right id on the outside and its own key inside, only Bob's phone sees that, and the signature tells it whose laptop it was.

use azlin_keys::strong::check::Expected;
use azlin_keys::strong::space::{NamedSpaceKey, WrapName};
use azlin_keys::strong::{Ctx, StrongEnvelope, StrongError, StrongPublic};
use azlin_regbase::{AccountId, LeaderTime};
use azlin_seams::{DeviceId, Epoch, KeyId, MemberId};
use azlin_spaces::SpaceState;
use azlin_teamlog::{PublicKeys, TeamState};
use azlin_wire::values::Envelope;
use azlin_wire::verbs::{WhyUnsound, WrapKind, WrapPlace, WrappedKey};
use azul_crypto::policy::Policy;

use crate::damaged::Before;
use crate::dispatch::team_log::{team_now, NoTeam};
use crate::dispatch::Checks;
use crate::error::StoreError;
use crate::store::RegistryRead;

/// Which key has to be in an envelope.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Inside {
    /// The key of the space with this number.
    Key(Epoch),
    /// The same, sealed to a later key of the space.
    Older(Epoch),
}

impl Inside {
    /// Where the envelope lies.
    pub(super) const fn place(self, recipient: KeyId) -> WrapPlace {
        let (epoch, kind) = match self {
            Inside::Key(epoch) => (epoch, WrapKind::SpaceKey),
            Inside::Older(epoch) => (epoch, WrapKind::Older),
        };
        WrapPlace {
            epoch,
            kind,
            recipient,
        }
    }

    /// The text that belongs on the outside. `None`: the list names no such key.
    fn text(self, list: &SpaceState, recipient: KeyId) -> Option<Ctx> {
        let to = recipient;
        let (epoch, name) = match self {
            Inside::Key(epoch) => (epoch, WrapName::Key { epoch, to }),
            Inside::Older(epoch) => (epoch, WrapName::Older { epoch, to }),
        };
        let key = NamedSpaceKey {
            space: list.id(),
            epoch,
            id: list.commitment(epoch)?.key_id,
        };
        Some(key.ctx(&name))
    }

    /// Whether it says that this key is inside, for its receiver, and that `signer` made it.
    ///
    /// # Errors
    ///
    /// What it says about something else. Whether the signature holds is not looked at.
    pub(super) fn fits(
        self,
        key: &WrappedKey,
        list: &SpaceState,
        signer: &DeviceId,
    ) -> Result<(), WhyUnsound> {
        let text = self.text(list, key.recipient);
        outside(signer, key, &text.ok_or(WhyUnsound::Context)?)
    }
}

/// Compares what an envelope says with what it should say: `context` is the key that has to be inside, and `sealed_by` the device that brings it.
/// Whether the signature holds is not looked at.
///
/// # Errors
///
/// What it says about something else.
///
/// Caller: the steps that take a key, for spaces and in the log of the team.
pub(crate) fn outside(
    sealed_by: &DeviceId,
    key: &WrappedKey,
    context: &Ctx,
) -> Result<(), WhyUnsound> {
    let envelope = read(key)?;
    if envelope.ctx() != context {
        return Err(WhyUnsound::Context);
    }
    if envelope.signer() != sealed_by {
        return Err(WhyUnsound::Signer);
    }
    let to = envelope.rcpt().map_err(|why| why_unsound(&why))?;
    if key.recipient.begins_with(&to) {
        Ok(())
    } else {
        Err(WhyUnsound::Recipient)
    }
}

/// Who opens a wrap that lies in a place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Opens {
    /// This person of the account, and nobody else.
    ThisPerson(MemberId),
    /// Everybody in a group, everybody with a link, or somebody of another account.
    Others,
}

/// Whether whoever brings a new wrap has sealed the old one in the place ([`crate::damaged`]).
///
/// Example: Mallory's laptop sealed rubbish to Anna. Then his phone counts as the one that did it too. Anna's laptop sealed rubbish to Anna's own key:
/// only the laptop counts, because her phone is perhaps the only other device that has the key.
///
/// Caller: the steps that put a wrap into the place of a damaged one, for spaces and in the log of the team.
pub(crate) fn before(team: &TeamState, old: &Envelope, by: &DeviceId, opens: Opens) -> Before {
    let Ok(old) = StrongEnvelope::from_bytes(&Policy::strongest(), old.as_bytes()) else {
        // Every wrap was read when it came. This one has a suite that does not count any more, so whoever brings a good one is welcome.
        return Before::SomebodyElse;
    };
    let sealer = old.signer();
    if sealer == by {
        return Before::TheySealedIt;
    }
    let person = |device: &DeviceId| team.device(device).map(|device| device.member);
    match (person(sealer), person(by)) {
        (Some(sealer), Some(by)) if sealer == by && opens != Opens::ThisPerson(by) => {
            Before::TheySealedIt
        }
        (Some(_), Some(_)) | (None, _) | (_, None) => Before::SomebodyElse,
    }
}

/// A sealed key that is not what the message says.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("the sealed key {epoch} is wrong: {why:?}")]
pub struct Unsound {
    pub epoch: Epoch,
    pub why: WhyUnsound,
}

/// The device that brings sealed keys, and its public keys.
#[derive(Clone, Debug)]
pub struct Sealer {
    device: DeviceId,
    keys: Option<StrongPublic>,
}

impl Sealer {
    /// A device that the log does not know, or whose keys cannot be read, has signed nothing.
    #[must_use]
    pub fn of(team: &TeamState, device: DeviceId) -> Sealer {
        let keys = team.device(&device).and_then(|row| public(&row.keys));
        Sealer { device, keys }
    }

    /// The same, from the log of an account as this server has it. `None`: the log does not name this device here. Another server may have read on, so
    /// whoever asks reads on once before he says so to somebody.
    ///
    /// # Errors
    ///
    /// The log cannot be read.
    ///
    /// Caller: every message with sealed keys, before it goes to the group.
    pub fn in_the_log(
        rows: &(impl RegistryRead + ?Sized),
        checks: &Checks<'_>,
        account: &AccountId,
        device: DeviceId,
        now: LeaderTime,
    ) -> Result<Option<Sealer>, StoreError> {
        match team_now(rows, checks.teams, account, now) {
            Ok(team) if team.device(&device).is_some() => Ok(Some(Sealer::of(&team, device))),
            Ok(_) | Err(NoTeam::NotBegun) => Ok(None),
            Err(NoTeam::Unreadable(why)) => Err(why),
        }
    }

    /// A device whose keys come with the change. Example: the first device of an account stands in no log before its own entry.
    #[must_use]
    pub fn with(device: DeviceId, keys: &PublicKeys) -> Sealer {
        let keys = public(keys);
        Sealer { device, keys }
    }

    /// Whether this device signed the envelope as it is. What the envelope says is compared in the step that takes the key.
    ///
    /// # Errors
    ///
    /// It is no envelope, another device made it, it is sealed to another receiver, or the signature does not hold.
    ///
    /// Caller: the server that somebody sends a key to, before it hands it to the group.
    pub fn signed(&self, key: &WrappedKey) -> Result<(), WhyUnsound> {
        let public = self.keys.as_ref().ok_or(WhyUnsound::Signer)?;
        let envelope = read(key)?;
        let expected = Expected {
            ctx: envelope.ctx(),
            to: &key.recipient,
            signer: &self.device,
            keys: &public.verify,
        };
        let checked = envelope.check(&Policy::strongest(), &expected);
        checked.map_err(|why| why_unsound(&why))
    }

    /// Looks at every key that comes with a change ([`Sealer::signed`]).
    ///
    /// # Errors
    ///
    /// The first one that is wrong.
    pub fn signed_all(&self, keys: &[WrappedKey]) -> Result<(), Unsound> {
        keys.iter().try_for_each(|key| {
            let epoch = key.epoch;
            self.signed(key).map_err(|why| Unsound { epoch, why })
        })
    }
}

fn public(keys: &PublicKeys) -> Option<StrongPublic> {
    StrongPublic::from_bytes(&keys.columns().to_bytes()).ok()
}

fn read(key: &WrappedKey) -> Result<StrongEnvelope, WhyUnsound> {
    let envelope = StrongEnvelope::from_bytes(&Policy::strongest(), key.envelope.as_bytes());
    envelope.map_err(|why| why_unsound(&why))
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
        | StrongError::BadReceiver { .. }
        | StrongError::Key(_)
        | StrongError::Code(_)
        | StrongError::Ways(_) => WhyUnsound::Suite,
    }
}

#[cfg(test)]
#[path = "sealed_test.rs"]
mod tests;
