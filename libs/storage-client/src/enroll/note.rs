//! The note for a new device: how far the lists of the account go, told by the device that lets it in.
//!
//! A device that has never seen anything takes whatever it is shown first. Example: Anna's new laptop asks a server that
//! was broken into, and the server shows the team log of last month, in which the stolen phone still counts. Her old
//! phone knows better, so it puts its places into the entry's change, sealed to the laptop. The hash of the sealed bytes
//! stands in the signed entry: anybody can seal something to a public key, the server too.
//!
//! A person who comes back with her paper has no device that could write a note, and neither has the first device of an
//! account.

use azlin_cbor::{decode, encode, Limits, Value};
use azlin_keys::strong::StrongError;
use azlin_regbase::{
    written::{case, case_of, fields, group, hash_of_something, parts},
    NotRead, Place, Written,
};
use azlin_seams::{AccountId, DeviceId, Entropy, Hash48, SpaceId};
use azlin_sync_node::{Served, Version};
use azlin_teamlog::{note_hash, TooLong};
use azlin_wire::values::SealedNote;
use azul_crypto::{kem::KemPublic, policy::Policy, seal, Rng, RngError};

use super::{
    entry::NoEntry,
    own_keys::{NoKeys, OwnDevice},
};

/// The most spaces in a note. Whoever has more leaves out those that were used longest ago.
pub const NOTE_SPACES: usize = 4096;

/// What the note is sealed for. The account and the device follow it.
const NOTE_CONTEXT: &[u8] = b"azlin-device-note-v1";

/// How far the lists of the account went for the device that wrote the note.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceNote {
    /// The last entry of the team log that it had read, before the one that lets the new device in.
    pub team: Place,
    /// The spaces of the person, those that were used last first.
    pub spaces: Vec<SpaceNote>,
}

/// How far one space went.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SpaceNote {
    pub space: SpaceId,
    /// The last entry of its member list.
    pub chain: Place,
    /// Its newest head. `None`: there are no files in it.
    pub files: Option<Served>,
}

/// Why there is no note, when there should be one, or why the one that came is not taken. The person is told: somebody
/// changed or held back what her own device wrote. The new device goes on without a note.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum BadNote {
    /// The signed entry names one, and the server gave none.
    #[error("the server did not give the note of the other device")]
    HeldBack,
    /// The signed entry names none, and the server gave one.
    #[error("the server gave a note that no device of the account wrote")]
    NobodyWroteIt,
    /// It is another one than the signed entry names.
    #[error("the server gave another note than the one that the other device wrote")]
    Changed,
    /// It has the right hash and cannot be opened or read. The other device made a mistake.
    #[error("the note of the other device cannot be read")]
    Unreadable,
}

/// What a new device knows before it asks for anything.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Foreknown {
    /// The entry names no note.
    Nothing,
    /// These places. The new device takes them as the highest that it has ever seen.
    Places(DeviceNote),
}

/// The bytes that the seal is bound to. Both ids have a fixed length, so there is one way to read them.
fn context(account: &AccountId, device: &DeviceId) -> Vec<u8> {
    [NOTE_CONTEXT, account.as_bytes(), device.as_bytes()].concat()
}

impl DeviceNote {
    /// The note for the device `to`, and the hash that the entry names. Spaces above [`NOTE_SPACES`] are left out.
    pub(super) fn seal(
        &self,
        policy: &Policy,
        account: &AccountId,
        to: (&DeviceId, &KemPublic),
        ent: &mut dyn Entropy,
    ) -> Result<(SealedNote, Hash48), NoEntry> {
        let (device, key) = to;
        let plain = encode(&self.to_value(), &Limits::OBJECT).map_err(|_| TooLong)?;
        let context = context(account, device);
        let sealed = seal::seal_to(policy, key, &context, &plain, &mut Random(ent))
            .map_err(|why| NoKeys::Strong(StrongError::from(why)))?;
        let hash = note_hash(&sealed);
        Ok((SealedNote::new(sealed).ok_or(TooLong)?, hash))
    }

    /// Opens the note that came for the device `own`. `named` is the hash in the entry that let it in.
    ///
    /// # Errors
    ///
    /// See [`BadNote`].
    pub fn open(
        policy: &Policy,
        account: &AccountId,
        own: &OwnDevice,
        named: Option<&Hash48>,
        came: Option<&SealedNote>,
    ) -> Result<Foreknown, BadNote> {
        let (named, came) = match (named, came) {
            (None, None) => return Ok(Foreknown::Nothing),
            (Some(_), None) => return Err(BadNote::HeldBack),
            (None, Some(_)) => return Err(BadNote::NobodyWroteIt),
            (Some(named), Some(came)) => (named, came.as_bytes()),
        };
        if note_hash(came) != *named {
            return Err(BadNote::Changed);
        }
        let keys = own.strong().map_err(|_| BadNote::Unreadable)?;
        let context = context(account, &own.id());
        let plain = seal::open(policy, keys.kem_secret(), &context, came)
            .map_err(|_| BadNote::Unreadable)?;
        let value = decode(&plain, &Limits::OBJECT).map_err(|_| BadNote::Unreadable)?;
        let note = DeviceNote::from_value(&value).map_err(|_| BadNote::Unreadable)?;
        Ok(Foreknown::Places(note))
    }
}

/// The random numbers of the caller, as the sealing asks for them.
struct Random<'a>(&'a mut dyn Entropy);

impl Rng for Random<'_> {
    fn fill(&mut self, out: &mut [u8]) -> Result<(), RngError> {
        self.0.fill(out).map_err(|_| RngError)
    }
}

impl Written for DeviceNote {
    fn to_value(&self) -> Value {
        let spaces = self.spaces.iter().take(NOTE_SPACES);
        group([
            self.team.to_value(),
            Value::Array(spaces.map(Written::to_value).collect()),
        ])
    }

    fn from_value(value: &Value) -> Result<Self, NotRead> {
        let [team, spaces] = fields(value)?;
        let spaces = spaces.as_array().ok_or(NotRead::OtherKind)?;
        if spaces.len() > NOTE_SPACES {
            return Err(NotRead::OverLimit);
        }
        Ok(DeviceNote {
            team: Written::from_value(team)?,
            spaces: spaces
                .iter()
                .map(Written::from_value)
                .collect::<Result<Vec<SpaceNote>, NotRead>>()?,
        })
    }
}

impl Written for SpaceNote {
    fn to_value(&self) -> Value {
        // As every optional value of the protocol is written: case 1 for "there is none", case 2 with the value.
        let files = match &self.files {
            None => case(1, []),
            Some(head) => case(
                2,
                [group([
                    Value::Uint(head.version.get()),
                    head.value_hash.to_value(),
                    head.restore_epoch.to_value(),
                ])],
            ),
        };
        group([self.space.to_value(), self.chain.to_value(), files])
    }

    fn from_value(value: &Value) -> Result<Self, NotRead> {
        let [space, chain, files] = fields(value)?;
        let files = match case_of(files)? {
            (1, rest) => {
                let [] = parts(rest)?;
                None
            }
            (2, rest) => {
                let [head] = parts(rest)?;
                let [number, hash, restores] = fields(head)?;
                let number = number.as_uint().ok_or(NotRead::OtherKind)?;
                Some(Served {
                    version: Version::new(number).ok_or(NotRead::OverLimit)?,
                    value_hash: hash_of_something(hash)?,
                    restore_epoch: Written::from_value(restores)?,
                })
            }
            _ => return Err(NotRead::UnknownCase),
        };
        Ok(SpaceNote {
            space: Written::from_value(space)?,
            chain: Written::from_value(chain)?,
            files,
        })
    }
}
