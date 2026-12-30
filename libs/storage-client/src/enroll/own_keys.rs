//! The keys of one device in one account.

use std::fmt;

use azlin_enroll::join_code::JoinCode;
use azlin_keys::{
    member::{KeyBundle, KeyError},
    strong::{sign_of, StrongError, StrongKeys},
    EntropyError,
};
use azlin_regbase::{BoundError, DocumentKey, HardwareKey, KeyFault, StrongColumns};
use azlin_seams::{hash48, DeviceId, Entropy, Secret};
use azlin_teamlog::PublicKeys;
use azul_crypto::sig::SigningKeys;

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

/// Keys that sign, in the form in which they sign documents.
pub(super) fn document_key(keys: &SigningKeys) -> Result<DocumentKey, NoKeys> {
    const SUITE: usize = 2;
    const SIGN: usize = 64;
    let seeds = keys.to_bytes();
    if seeds.len() != SIGN {
        return Err(NoKeys::Signing(KeyFault::BadSecret));
    }
    let mut secret = Kept::<{ SUITE + SIGN }>::new();
    secret.put(&keys.suite().0.to_be_bytes());
    secret.put(&seeds);
    Ok(DocumentKey::from_secret(secret.done().expose())?)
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
        document_key(&sign_of(&self.seeds.signer())?)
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

/// The bytes that [`OwnDevice::to_secret_bytes`] gives.
pub const KEPT_DEVICE: usize = BEFORE_KEPT + OwnDevice::KEPT;

/// The domain of the hash over what is kept.
const DEVICE_DOMAIN: &str = "azlin-own-device-kept-v1";

impl OwnDevice {
    /// What the program keeps as long as the device is in the account. Whoever has these bytes can do what the device
    /// can: they belong into the keyring of the system or into a file that only this person reads.
    #[must_use]
    pub fn to_secret_bytes(&self) -> Secret<KEPT_DEVICE> {
        let mut body = Kept::<{ OwnDevice::KEPT }>::new();
        self.write(&mut body);
        with_hash(DEVICE_DOMAIN, &body.done())
    }

    /// Reads what was kept.
    ///
    /// # Errors
    ///
    /// The bytes are not what [`OwnDevice::to_secret_bytes`] wrote.
    pub fn from_secret_bytes(kept: &[u8]) -> Result<OwnDevice, NoKeys> {
        let mut rest = behind_hash(DEVICE_DOMAIN, kept)?;
        let device = OwnDevice::read(&mut rest)?;
        if rest.is_empty() {
            Ok(device)
        } else {
            Err(NoKeys::Damaged)
        }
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

/// The form of the bytes that are kept.
const FORM: u8 = 1;

/// The bytes of a hash.
const HASH: usize = 48;

/// What stands before everything that is kept: the form, and a hash over the rest.
pub(super) const BEFORE_KEPT: usize = 1 + HASH;

/// What is kept: the form, a hash, and `body`. With one wrong bit in a seed the program would have other keys than the
/// ones in the log, and nobody would know why nothing opens.
pub(super) fn with_hash<const BODY: usize, const ALL: usize>(
    domain: &str,
    body: &Secret<BODY>,
) -> Secret<ALL> {
    const { assert!(ALL == BEFORE_KEPT + BODY) };
    let mut kept = Kept::new();
    kept.put(&[FORM]);
    kept.put(hash48(domain, &[body.expose()]).as_bytes());
    kept.put(body.expose());
    kept.done()
}

/// The body, when its hash is right.
pub(super) fn behind_hash<'a>(domain: &str, kept: &'a [u8]) -> Result<&'a [u8], NoKeys> {
    let mut rest = kept;
    let [form] = take(&mut rest)?;
    if form != FORM {
        return Err(NoKeys::Newer);
    }
    let hash: [u8; HASH] = take(&mut rest)?;
    if hash48(domain, &[rest]).as_bytes() == &hash {
        Ok(rest)
    } else {
        Err(NoKeys::Damaged)
    }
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
