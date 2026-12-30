//! What the tests of this crate share: a device, the answers of a server, and a place for the record that
//! two programs have together.

use std::sync::{Arc, Mutex, OnceLock};

use azlin_creds::{
    certify, verify_given_out, Canonical, Certificate, Credential, CredentialClaims, Holder,
    OwnDevice, RefreshAnswerWire, SeedSigner, CREDENTIAL_V3,
};
use azlin_keys::{ChainSeq, Entropy, EntropyError, UnixTime};
use azlin_regbase::{
    new_key_suite, AccountId, AnchorSet, ClientVersion, CredentialNonce, DayStart, DeviceId,
    DocumentKey, Exporter, KeyEpoch, KeyWindow, LeaderTime, MemberId, MetaGroupId, Place,
    PolicyEpoch, SignatureSet,
};
use azlin_seams::{hash48, RestoreEpoch};

use crate::{Issuers, Keep, KeepFault, LocalTime, Me, NotAlone, NotGivenOut, Stored, Who};

pub(crate) const ACCOUNT: AccountId = AccountId::from_bytes([1; 16]);
pub(crate) const MEMBER: MemberId = MemberId::from_bytes([2; 16]);
pub(crate) const DEVICE: DeviceId = DeviceId::from_bytes([3; 16]);
pub(crate) const CLIENT: ClientVersion = ClientVersion::new(1, 2, 3);

/// The clock of the servers. The one of the device says something else, on purpose.
pub(crate) const SERVER_NOW: u64 = 1_800_000_000;
/// The clock of the device is four years behind.
pub(crate) const HERE: u64 = 1_670_000_000;
pub(crate) const HOUR: u64 = 3_600;
/// How long the credentials of the tests are good.
pub(crate) const LIFE: u64 = 12 * HOUR;

pub(crate) fn at(secs: u64) -> LocalTime {
    LocalTime::from_secs(HERE + secs)
}

/// Always the same random bytes (SplitMix64).
pub(crate) struct Drawn(u64);

pub(crate) fn random() -> Drawn {
    Drawn(7)
}

impl Entropy for Drawn {
    fn fill(&mut self, out: &mut [u8]) -> Result<(), EntropyError> {
        for part in out.chunks_mut(8) {
            self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut word = self.0;
            word = (word ^ (word >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            word = (word ^ (word >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            word ^= word >> 31;
            part.copy_from_slice(&word.to_le_bytes()[..part.len()]);
        }
        Ok(())
    }
}

/// A random source that has broken.
pub(crate) struct Broken;

impl Entropy for Broken {
    fn fill(&mut self, _: &mut [u8]) -> Result<(), EntropyError> {
        Err(EntropyError::Os)
    }
}

pub(crate) fn key(byte: u8) -> DocumentKey {
    let secret = [new_key_suite().0.to_be_bytes().as_slice(), &[byte; 64]].concat();
    DocumentKey::from_secret(&secret).unwrap()
}

/// The key of the device.
pub(crate) fn device_key() -> &'static DocumentKey {
    static KEY: OnceLock<DocumentKey> = OnceLock::new();
    KEY.get_or_init(|| key(11))
}

pub(crate) fn connection(byte: u8) -> Exporter {
    Exporter::from_bytes([byte; Exporter::LEN])
}

/// The device of the tests.
pub(crate) fn laptop() -> Me {
    Me {
        account: ACCOUNT,
        who: Who::Device {
            device: DEVICE,
            key: device_key().public().id(),
        },
    }
}

/// Entry `seq` of the team log.
pub(crate) fn place(seq: u64) -> Place {
    Place {
        seq: ChainSeq::new(seq),
        hash: hash48("azlin-session-test", &[&seq.to_be_bytes()]),
        restores: RestoreEpoch::ZERO,
    }
}

/// The number of the credential that was given out `after` seconds after the first one.
pub(crate) fn nonce(after: u64) -> CredentialNonce {
    let mut bytes = [9; 16];
    bytes[..8].copy_from_slice(&after.to_be_bytes());
    CredentialNonce::from_bytes(bytes)
}

/// The claims of a credential that was given out `after` seconds after the first one.
pub(crate) fn claims(after: u64) -> CredentialClaims {
    CredentialClaims {
        account: ACCOUNT,
        member: MEMBER,
        device: Some(DEVICE),
        policy_epoch: PolicyEpoch::new(1),
        scopes: None,
        issued_at: UnixTime::from_secs(SERVER_NOW + after),
        expires_at: UnixTime::from_secs(SERVER_NOW + after + LIFE),
        key_epoch: KeyEpoch::new(1),
        nonce: nonce(after),
        sso: None,
        holder: Holder::Key(device_key().public().id()),
        hardware: None,
        place: place(5),
    }
}

/// Until when the first key of the servers signs, in seconds after the first credential.
pub(crate) const KEY_ENDS: u64 = 28 * 24 * HOUR;

/// The key of the servers with this number.
fn group_key(number: KeyEpoch) -> DocumentKey {
    key(21 + u8::try_from(number.get()).unwrap())
}

/// The certificate of that key, signed by the identity key of the servers.
fn certificate(number: KeyEpoch) -> Certificate {
    certify(
        &SeedSigner::new(key(21)),
        MetaGroupId::new(1),
        number,
        group_key(number).public().clone(),
        LeaderTime::from_secs(SERVER_NOW - 86_400),
        LeaderTime::from_secs(SERVER_NOW + KEY_ENDS),
        &mut random(),
    )
    .unwrap()
}

/// The bytes of a credential that the servers have given out. The number of their key stands in the claims.
pub(crate) fn signed(claims: CredentialClaims) -> Vec<u8> {
    let key = group_key(claims.key_epoch);
    let payload = claims.canonical_bytes().unwrap();
    let signature = key.sign(&CREDENTIAL_V3, &payload, &mut random()).unwrap();
    let certificate = certificate(claims.key_epoch);
    let made = Credential::from_parts(claims, certificate, signature).unwrap();
    made.encode().unwrap()
}

/// The signed list of the servers. It names their identity key, and the first of their keys that counts.
pub(crate) struct List {
    pub(crate) signs_from: KeyEpoch,
}

impl Issuers for List {
    fn gave_out(&self, credential: &Credential) -> Result<(), NotGivenOut> {
        let window = KeyWindow {
            public: key(21).public().clone(),
            not_before: LeaderTime::from_secs(0),
            not_after: None,
            revoked_from: None,
        };
        let anchors = AnchorSet {
            identity: vec![(MetaGroupId::new(1), window)],
            ..AnchorSet::empty()
        };
        let still_signs = credential.certificate().epoch >= self.signs_from;
        match verify_given_out(credential, &anchors) {
            Ok(()) if still_signs => Ok(()),
            Ok(()) | Err(_) => Err(NotGivenOut),
        }
    }
}

/// For the tests that are not about the signature of the servers: each credential is one of theirs.
pub(crate) struct TakesAll;

impl Issuers for TakesAll {
    fn gave_out(&self, _: &Credential) -> Result<(), NotGivenOut> {
        Ok(())
    }
}

/// The bytes of a credential that somebody has made up: a true certificate beside a true signature over other
/// bytes. Most tests take it for a good one ([`TakesAll`]), because to sign each of them would take long.
pub(crate) fn credential(claims: CredentialClaims) -> Vec<u8> {
    static MADE: OnceLock<(Certificate, SignatureSet)> = OnceLock::new();
    let (certificate, signature) = MADE.get_or_init(|| {
        let first = KeyEpoch::new(1);
        let signature = group_key(first).sign(&CREDENTIAL_V3, b"a test", &mut random());
        (certificate(first), signature.unwrap())
    });
    Credential::from_parts(claims, certificate.clone(), signature.clone())
        .unwrap()
        .encode()
        .unwrap()
}

/// The devices of the person, as the server sends them: this one alone.
pub(crate) fn own() -> Vec<OwnDevice> {
    vec![OwnDevice {
        device: DEVICE,
        last_seen: DayStart::of(LeaderTime::from_secs(SERVER_NOW)),
        twice_on: None,
    }]
}

/// The server gives a credential with these claims.
pub(crate) fn granted(claims: CredentialClaims) -> RefreshAnswerWire {
    RefreshAnswerWire::granted(credential(claims), Vec::new(), own())
}

/// A place in the memory. A clone of it is the same place, as two programs of one computer see it.
#[derive(Clone, Default)]
pub(crate) struct Shelf(Arc<Mutex<OnShelf>>);

#[derive(Default)]
struct OnShelf {
    record: Option<Vec<u8>>,
    is_taken: bool,
    is_full: bool,
    is_locked: bool,
    written: usize,
}

/// As long as this is there, no other program asks.
pub(crate) struct Mine(Shelf);

impl Drop for Mine {
    fn drop(&mut self) {
        self.0 .0.lock().unwrap().is_taken = false;
    }
}

impl Shelf {
    /// The disk takes nothing any more, or takes something again.
    pub(crate) fn is_full(&self, is_full: bool) {
        self.0.lock().unwrap().is_full = is_full;
    }

    /// The keychain is locked, or open again.
    pub(crate) fn is_locked(&self, is_locked: bool) {
        self.0.lock().unwrap().is_locked = is_locked;
    }

    pub(crate) fn has(&self, record: &[u8]) {
        self.0.lock().unwrap().record = Some(record.to_vec());
    }

    pub(crate) fn record(&self) -> Option<Vec<u8>> {
        self.0.lock().unwrap().record.clone()
    }

    pub(crate) fn written(&self) -> usize {
        self.0.lock().unwrap().written
    }
}

impl Keep for Shelf {
    type Alone = Mine;

    fn alone(&self) -> Result<Mine, NotAlone> {
        let mut shelf = self.0.lock().unwrap();
        if shelf.is_locked {
            return Err(KeepFault::NotRead.into());
        }
        if shelf.is_taken {
            return Err(NotAlone::Taken);
        }
        shelf.is_taken = true;
        Ok(Mine(self.clone()))
    }

    fn read(&self) -> Result<Stored, KeepFault> {
        let shelf = self.0.lock().unwrap();
        if shelf.is_locked {
            return Err(KeepFault::NotRead);
        }
        Ok(match &shelf.record {
            None => Stored::Nothing,
            Some(record) => Stored::Record(record.clone()),
        })
    }

    fn write(&self, _: &Mine, record: &[u8]) -> Result<(), KeepFault> {
        let mut shelf = self.0.lock().unwrap();
        if shelf.is_full || shelf.is_locked {
            return Err(KeepFault::NotWritten);
        }
        shelf.record = Some(record.to_vec());
        shelf.written += 1;
        Ok(())
    }
}
