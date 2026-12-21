//! The keys of a device, and the keys a secret stands for (an invitation, the recovery code).
//!
//! Both are a signing key and a sealing key of suite 3 of azlin-crypto (Ed25519 with ML-DSA-87, and
//! P-384 with ML-KEM-1024). A signature covers `signing_input(domain, bytes)`, so a signature of one kind of record
//! is none of another.

use azlin_seams::{hash32, sign_set, signing_input, DeviceId, Domain, MixedVerifier, SignerKey};
use azul_crypto::{
    kdf::{kdf, Context},
    kem::{kem_keygen, kem_keygen_from_seed, KemPublic, KemSecret},
    registry::SUITE_STRONG_1024,
    rng::OsRng,
    seal,
    sig::{sig_keygen, SigningKeys},
    Policy,
};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::util::{b64, corrupt, crypto, hex, now, unb64, unhex, Result};

const DEVICE_ID_DOMAIN: &str = "azlin-space-kit device id v1";
const SECRET_SIGN: Context = Context("azlin-space-kit secret: signing keys v1");
const SECRET_KEM: Context = Context("azlin-space-kit secret: sealing key v1");
/// The two signing seeds of suite 3, 32 bytes each.
const SIGN_SEEDS: usize = 64;

pub(crate) fn policy() -> Policy {
    Policy::strongest().at(now())
}

/// The public half of a pair, as a signed record names it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PublicKeys {
    pub(crate) sign: String,
    pub(crate) kem: String,
}

impl PublicKeys {
    pub(crate) fn sign_bundle(&self) -> Result<Vec<u8>> {
        unb64("a signing key", &self.sign)
    }

    pub(crate) fn kem_bytes(&self) -> Result<Vec<u8>> {
        unb64("a sealing key", &self.kem)
    }

    /// The id of these keys: it commits to both, so nobody swaps one of them under a known id.
    pub(crate) fn id(&self) -> Result<DeviceId> {
        let hash = hash32(DEVICE_ID_DOMAIN, &[&self.sign_bundle()?, &self.kem_bytes()?]);
        let mut id = [0u8; 16];
        id.copy_from_slice(hash.as_bytes().get(..16).unwrap_or(&[0; 16]));
        Ok(DeviceId::from_bytes(id))
    }

    /// Checks `sig` over `bytes` in `domain`.
    pub(crate) fn verify(&self, what: &str, domain: Domain, bytes: &[u8], sig: &[u8]) -> Result<()> {
        SignerKey::strong(self.sign_bundle()?)
            .verify(&MixedVerifier::new(policy()), &signing_input(&domain, bytes), sig)
            .map_err(|_| corrupt(what, "its signature is not the one of the key it names"))
    }

    /// `data` sealed so that only the holder of these keys opens it, bound to `ctx`.
    pub(crate) fn seal(&self, what: &str, ctx: &[u8], data: &[u8]) -> Result<Vec<u8>> {
        let to = KemPublic { suite: SUITE_STRONG_1024, bytes: self.kem_bytes()? };
        seal::seal_to(&policy(), &to, ctx, data, &mut OsRng).map_err(crypto(what))
    }
}

/// A pair with its secrets. Never printed.
pub(crate) struct SecretKeys {
    sign: SigningKeys,
    kem: KemSecret,
    pub(crate) public: PublicKeys,
    pub(crate) id: DeviceId,
}

impl std::fmt::Debug for SecretKeys {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "SecretKeys({})", hex(self.id.as_bytes()))
    }
}

impl SecretKeys {
    fn of(sign: SigningKeys, kem: KemSecret) -> Result<SecretKeys> {
        let public = PublicKeys {
            sign: b64(&sign.verify_keys().to_bytes()),
            kem: b64(&kem.public().map_err(crypto("a sealing key"))?.bytes),
        };
        let id = public.id()?;
        Ok(SecretKeys { sign, kem, public, id })
    }

    pub(crate) fn generate() -> Result<SecretKeys> {
        let (_, sign) = sig_keygen(SUITE_STRONG_1024, &mut OsRng).map_err(crypto("a new signing key"))?;
        let (_, kem) = kem_keygen(SUITE_STRONG_1024, &mut OsRng).map_err(crypto("a new sealing key"))?;
        SecretKeys::of(sign, kem)
    }

    /// The keys that a 32-byte random secret stands for: the same secret gives the same keys.
    pub(crate) fn of_secret(secret: &[u8; 32]) -> Result<SecretKeys> {
        let mut seeds = Zeroizing::new([0u8; SIGN_SEEDS]);
        kdf(&SECRET_SIGN, &[secret], seeds.as_mut_slice()).map_err(crypto("a signing key"))?;
        let sign = SigningKeys::from_bytes(SUITE_STRONG_1024, seeds.as_slice()).map_err(crypto("a signing key"))?;
        let mut seed = Zeroizing::new([0u8; 32]);
        kdf(&SECRET_KEM, &[secret], seed.as_mut_slice()).map_err(crypto("a sealing key"))?;
        let (_, kem) = kem_keygen_from_seed(SUITE_STRONG_1024, &seed).map_err(crypto("a sealing key"))?;
        SecretKeys::of(sign, kem)
    }

    pub(crate) fn to_stored(&self) -> StoredKeys {
        StoredKeys { sign: b64(&self.sign.to_bytes()), kem: b64(&self.kem.to_bytes()) }
    }

    pub(crate) fn from_stored(stored: &StoredKeys) -> Result<SecretKeys> {
        let what = "the keys of this device";
        let sign = Zeroizing::new(unb64(what, &stored.sign)?);
        let kem = Zeroizing::new(unb64(what, &stored.kem)?);
        SecretKeys::of(
            SigningKeys::from_bytes(SUITE_STRONG_1024, &sign).map_err(crypto(what))?,
            KemSecret::from_bytes(SUITE_STRONG_1024, &kem).map_err(crypto(what))?,
        )
    }

    /// Signs `preimage` as it is (the space chain frames its own).
    pub(crate) fn sign_preimage(&self, preimage: &[u8]) -> Result<Vec<u8>> {
        sign_set(&policy(), &self.sign, preimage, &mut OsRng).map_err(crypto("a signature"))
    }

    pub(crate) fn sign(&self, domain: Domain, bytes: &[u8]) -> Result<Vec<u8>> {
        self.sign_preimage(&signing_input(&domain, bytes))
    }

    pub(crate) fn open(&self, what: &str, ctx: &[u8], sealed: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
        seal::open(&policy(), &self.kem, ctx, sealed).map_err(crypto(what))
    }
}

/// The secrets of a pair as the keyring keeps them.
#[derive(Serialize, Deserialize)]
pub(crate) struct StoredKeys {
    sign: String,
    kem: String,
}

impl Drop for StoredKeys {
    fn drop(&mut self) {
        use zeroize::Zeroize as _;
        self.sign.zeroize();
        self.kem.zeroize();
    }
}

/// A device or member id from its 32 hex digits.
pub(crate) fn id16(what: &str, text: &str) -> Result<[u8; 16]> {
    unhex::<16>(what, text)
}
