//! How a device of a person gets her key: it is sealed to the device, and the log says which key it has to be.
//!
//! Nobody asks who sealed it. The log names the key by its public half, so the key inside is the right one or it is
//! not. Example: Anna's laptop sealed her key to her phone and was taken out a year later. The phone still opens it.

use azlin_keys::strong::{
    person::{open_person_key, KeyWrap, PersonKey, WrapName},
    KeyBundle, StrongEnvelope, StrongError,
};
use azlin_seams::{KeyId, MemberId, Stamp};
use azlin_teamlog::TeamState;
use azlin_wire::verbs::{KeyOf, WrapKind, WrappedKey};
use azul_crypto::{
    kem::{KemPublic, KemSecret},
    policy::Policy,
};

use super::{
    entry::NoEntry,
    own_keys::{NoKeys, OwnDevice},
    person::key_in,
};

/// Why this device does not have the key of its person.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NoPersonKey {
    /// The log does not name this device, or no key for the person.
    #[error(transparent)]
    Log(#[from] NoEntry),
    /// The servers have no envelope for this device with the key that counts now. Another device of the person makes
    /// it: this one was not there yet when the key was made, or a server keeps the envelope back.
    #[error(
        "another device of yours has to be opened once, so that it can give this one your key"
    )]
    NotGiven,
    /// There is one, and it is not what the log says.
    #[error("the key that the server gave is not yours: {0}")]
    NotYours(StrongError),
}

/// Takes the key of the person out of what `space_key_get` gave for `KeysOf::Owner`. The key inside has to be the one
/// that the signed log names.
///
/// # Errors
///
/// See [`NoPersonKey`].
pub fn person_key(
    log: &TeamState,
    me: &OwnDevice,
    keys: &[WrappedKey],
    now: Stamp,
) -> Result<KeyBundle, NoPersonKey> {
    let device = log
        .device(&me.id())
        .filter(|device| device.state.is_active_at(now))
        .ok_or(NoEntry::NotIn)?;
    let member = device.member;
    let named = key_in(log, &member)?;
    let strong = me.strong().map_err(NoEntry::from)?;
    let public = strong
        .public()
        .map_err(|why| NoEntry::from(NoKeys::from(why)))?;
    let of_devices = keys.iter().filter(|key| key.kind == WrapKind::MemberKey);
    let me = (&public.kem, strong.kem_secret());
    open_newest(of_devices, &member, &named, me, now)
}

/// Opens the newest key of a person with the pair of keys `me`, which is the one of a device or of a way back.
pub(super) fn open_newest<'a>(
    mut keys: impl Iterator<Item = &'a WrappedKey>,
    member: &MemberId,
    named: &PersonKey,
    me: (&KemPublic, &KemSecret),
    now: Stamp,
) -> Result<KeyBundle, NoPersonKey> {
    let (of, epoch) = (KeyOf::Member { member: *member }, named.epoch);
    let to = KeyId::of_kem(me.0);
    let mine = keys
        .find(|key| key.of == of && key.recipient == to && key.epoch == epoch)
        .ok_or(NoPersonKey::NotGiven)?;
    let policy = Policy::strongest().at(now.as_secs());
    let envelope = StrongEnvelope::from_bytes(&policy, mine.envelope.as_bytes())
        .map_err(NoPersonKey::NotYours)?;
    let name = WrapName::Key { epoch, to };
    let wrap = KeyWrap { name, envelope };
    open_person_key(&policy, &wrap, member, named, me.1).map_err(NoPersonKey::NotYours)
}

/// The wrapped keys of one person or of one space out of an answer, as `azlin_keys` opens them. What is no envelope is
/// left out, and then its key counts as not given.
pub(crate) fn wraps_of(policy: &Policy, keys: &[WrappedKey], of: &KeyOf) -> Vec<KeyWrap> {
    let read = |key: &WrappedKey| {
        let (epoch, to) = (key.epoch, key.recipient);
        let name = match key.kind {
            WrapKind::MemberKey | WrapKind::Recovery | WrapKind::SpaceKey => {
                WrapName::Key { epoch, to }
            }
            WrapKind::Older => WrapName::Older { epoch, to },
            WrapKind::GroupKey | WrapKind::Escrow | WrapKind::Names | WrapKind::RequestAddress => {
                return None
            }
        };
        let envelope = StrongEnvelope::from_bytes(policy, key.envelope.as_bytes()).ok()?;
        Some(KeyWrap { name, envelope })
    };
    keys.iter()
        .filter(|key| key.of == *of)
        .filter_map(read)
        .collect()
}
