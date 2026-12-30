//! How a device of a person gets her key: it is sealed to the device, and the log says which key it has to be.

use azlin_keys::{
    member::KeyBundle,
    strong::{person::open_on_device, StrongDirectory, StrongEnvelope, StrongError},
    DirectoryError, VerifyAt,
};
use azlin_seams::{DeviceId, KeyId, MemberId, Stamp};
use azlin_teamlog::{Counts, TeamState};
use azlin_wire::verbs::{KeyOf, WrapKind, WrappedKey};
use azul_crypto::{policy::Policy, sig::VerifyKeys};

use super::{
    entry::NoEntry,
    own_keys::{NoKeys, OwnDevice},
    person::{key_in, strong_of},
};

/// The devices of the log, for the question who signed an envelope.
///
/// The keys come out of the log and never from a message, and each question names a place: a device that counted when it
/// sealed the envelope may be out by now.
#[derive(Clone, Copy)]
pub struct SignersInLog<'a> {
    pub log: &'a TeamState,
    /// The clock of whoever asks. A device that waits for its time does not count before it.
    pub now: Stamp,
}

impl StrongDirectory for SignersInLog<'_> {
    fn verify_keys(&self, device: &DeviceId, at: VerifyAt) -> Result<VerifyKeys, DirectoryError> {
        let place = match at {
            VerifyAt::Now => self.log.head().ok_or(DirectoryError::Unknown)?.seq,
            VerifyAt::ChainSeq(place) => place,
            VerifyAt::Time(time) => self
                .log
                .last_place_before(time)
                .ok_or(DirectoryError::NotYetActive)?,
        };
        let then = self
            .log
            .at_place(place)
            .map_err(|_| DirectoryError::Unavailable)?;
        let Some(found) = then.device(device) else {
            return Err(match self.log.device(device) {
                Some(_) => DirectoryError::NotYetActive,
                None => DirectoryError::Unknown,
            });
        };
        match found.counts(self.now) {
            Counts::Yes => {}
            Counts::NotBefore(_) => return Err(DirectoryError::NotYetActive),
            Counts::No => return Err(DirectoryError::Revoked),
        }
        let keys = strong_of(found.keys).map_err(|_| DirectoryError::Unavailable)?;
        Ok(keys.verify)
    }
}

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

/// Takes the key of the person out of what `space_key_get` gave for `KeysOf::Owner`.
///
/// Whoever signed the envelope has to have counted at a place where he could make it: when this device came in, when the
/// row of the person last changed, or now. That alone would not be enough. What decides is that the key inside is the one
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
    let mine = keys
        .iter()
        .find(|key| is_for(key, &member, &KeyId::of_kem(&public.kem)) && key.epoch == named.epoch)
        .ok_or(NoPersonKey::NotGiven)?;
    let policy = Policy::strongest().at(now.as_secs());
    let envelope = StrongEnvelope::from_bytes(&policy, mine.envelope.as_bytes())
        .map_err(NoPersonKey::NotYours)?;
    let signers = SignersInLog { log, now };
    let changed = log
        .member(&member)
        .map_or(device.log_seq, |row| row.log_seq);
    let open = |at| open_on_device(&policy, &envelope, &strong, &member, &named, &signers, at);
    let when_it_came = open(VerifyAt::ChainSeq(device.log_seq));
    let opened = match when_it_came {
        Err(StrongError::Directory(_)) => match open(VerifyAt::ChainSeq(changed)) {
            Err(StrongError::Directory(_)) => open(VerifyAt::Now),
            other => other,
        },
        other => other,
    };
    opened.map_err(NoPersonKey::NotYours)
}

fn is_for(key: &WrappedKey, member: &MemberId, to: &KeyId) -> bool {
    key.kind == WrapKind::MemberKey
        && key.of == KeyOf::Member { member: *member }
        && key.recipient == *to
}
