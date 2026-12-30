//! The keys of one device in one account.

use std::fmt;

use azlin_enroll::join_code::JoinCode;
use azlin_keys::{
    member::{KeyBundle, KeyError},
    strong::{sign_of, StrongError, StrongKeys, STRONG_SUITE},
    EntropyError,
};
use azlin_regbase::{BoundError, DocumentKey, HardwareKey, KeyFault, StrongColumns};
use azlin_seams::{DeviceId, Entropy, Secret};
use azlin_teamlog::PublicKeys;

/// Why there are no keys.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NoKeys {
    #[error("this computer gives no random numbers: {0}")]
    Random(#[from] EntropyError),
    #[error(transparent)]
    Seeds(#[from] KeyError),
    #[error("{0}")]
    Strong(StrongError),
    #[error(transparent)]
    Public(#[from] BoundError),
    #[error(transparent)]
    Signing(#[from] KeyFault),
    /// What was kept on the disk is not what this program wrote.
    #[error("the keys that were kept are damaged")]
    Damaged,
    /// It was written by a newer version of the program.
    #[error("the keys were kept by a newer version")]
    Newer,
}

impl From<StrongError> for NoKeys {
    fn from(why: StrongError) -> NoKeys {
        NoKeys::Strong(why)
    }
}

/// The public half of these seeds, as the team log has it.
pub(super) fn public_of(seeds: &KeyBundle) -> Result<PublicKeys, NoKeys> {
    let public = StrongKeys::from_bundle(seeds)?.public()?;
    let columns = StrongColumns::from_bytes(&public.to_bytes())?;
    Ok(PublicKeys::from_columns(columns)?)
}

/// The id of a device and its keys. A device has new ones in each account, so nobody sees from them that two
/// accounts belong to one person.
pub struct OwnDevice {
    id: DeviceId,
    seeds: KeyBundle,
    public: PublicKeys,
}

impl OwnDevice {
    /// The bytes that [`OwnDevice::write`] fills.
    pub(super) const KEPT: usize = DeviceId::LEN + SEEDS;

    /// Draws an id and keys.
    ///
    /// # Errors
    ///
    /// No random numbers.
    pub fn draw(ent: &mut dyn Entropy) -> Result<OwnDevice, NoKeys> {
        let id = DeviceId::generate(ent)?;
        OwnDevice::of(id, KeyBundle::generate(ent)?)
    }

    fn of(id: DeviceId, seeds: KeyBundle) -> Result<OwnDevice, NoKeys> {
        let public = public_of(&seeds)?;
        Ok(OwnDevice { id, seeds, public })
    }

    #[must_use]
    pub const fn id(&self) -> DeviceId {
        self.id
    }

    #[must_use]
    pub const fn public(&self) -> &PublicKeys {
        &self.public
    }

    /// The keys that open what is sealed to this device, and that sign what it seals.
    ///
    /// # Errors
    ///
    /// The seeds make no keys. That does not happen with seeds that were drawn.
    pub fn strong(&self) -> Result<StrongKeys, NoKeys> {
        Ok(StrongKeys::from_bundle(&self.seeds)?)
    }

    /// The key that signs entries of the team log and the proofs of a connection. Its public half is the one in
    /// [`OwnDevice::public`].
    ///
    /// # Errors
    ///
    /// Like [`OwnDevice::strong`].
    pub fn signing_key(&self) -> Result<DocumentKey, NoKeys> {
        const SUITE: usize = 2;
        const SIGN: usize = 64;
        let seeds = sign_of(&self.seeds.signer())?.to_bytes();
        if seeds.len() != SIGN {
            return Err(NoKeys::Signing(KeyFault::BadSecret));
        }
        let mut secret = Secret::<{ SUITE + SIGN }>::from_bytes([0; SUITE + SIGN]);
        let suite = STRONG_SUITE.0.to_be_bytes();
        let bytes = suite.iter().chain(seeds.iter());
        for (to, from) in secret.expose_mut().iter_mut().zip(bytes) {
            *to = *from;
        }
        Ok(DocumentKey::from_secret(secret.expose())?)
    }

    /// The code that this device shows when it wants to be let in.
    #[must_use]
    pub fn join_code(&self, chip: Option<HardwareKey>) -> JoinCode {
        JoinCode {
            device: self.id,
            keys: self.public.columns().clone(),
            chip,
        }
    }

    pub(super) fn write<const N: usize>(&self, to: &mut Kept<N>) {
        to.put(self.id.as_bytes());
        to.put(self.seeds.to_plaintext().expose());
    }

    pub(super) fn read(from: &mut &[u8]) -> Result<OwnDevice, NoKeys> {
        let id = DeviceId::from_bytes(take(from)?);
        OwnDevice::of(id, read_seeds(from)?)
    }
}

impl fmt::Debug for OwnDevice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "OwnDevice({}, ***)", self.id)
    }
}

/// The bytes of the seeds of one device or one person.
pub(super) const SEEDS: usize = 128;

pub(super) fn read_seeds(from: &mut &[u8]) -> Result<KeyBundle, NoKeys> {
    let (seeds, rest) = from.split_at_checked(SEEDS).ok_or(NoKeys::Damaged)?;
    *from = rest;
    Ok(KeyBundle::from_plaintext(seeds)?)
}

/// The next bytes of what was kept. Only for what is no secret: they are copied and not wiped.
pub(super) fn take<const N: usize>(from: &mut &[u8]) -> Result<[u8; N], NoKeys> {
    let (bytes, rest) = from.split_first_chunk().ok_or(NoKeys::Damaged)?;
    *from = rest;
    Ok(*bytes)
}

/// Bytes with secrets in them, written one part after the other. They are wiped when they are dropped, and they
/// have their full length from the beginning: a buffer that grows leaves copies behind.
pub(super) struct Kept<const N: usize> {
    bytes: Secret<N>,
    written: usize,
}

impl<const N: usize> Kept<N> {
    pub(super) fn new() -> Kept<N> {
        Kept {
            bytes: Secret::from_bytes([0; N]),
            written: 0,
        }
    }

    pub(super) fn put(&mut self, part: &[u8]) {
        let room = self.bytes.expose_mut().iter_mut().skip(self.written);
        for (to, from) in room.zip(part) {
            *to = *from;
        }
        self.written = self.written.saturating_add(part.len());
    }

    pub(super) fn done(self) -> Secret<N> {
        self.bytes
    }
}
