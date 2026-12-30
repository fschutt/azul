//! A person with a device: its key, and what it signs.

use std::{
    fmt,
    sync::{
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
        Arc,
    },
    time::Duration,
};

use azlin_client::{Account, Holder, Introduction, NoCredential};
use azlin_creds::refresh::{RefreshAnswerWire, RefreshProof, RefreshRequest, RefreshSubject};
use azlin_regbase::{
    proof::{
        sign_hello_proof, sign_key_proof, verify_hello_proof, verify_key_proof, HelloFrom,
        HelloProof, ProofKeys, ProofPurpose,
    },
    AccountId, Challenge, ClientVersion, DeviceId, DocumentKey, Exporter, SignatureSet,
    SignerPublic,
};
use azlin_seams::{Entropy, EntropyError};
use azlin_wire::{
    head::Header,
    question::Answered,
    refuse::{Forbidden, WhyForbidden},
    values::CredentialBytes,
    verbs::{HelloBody, Proof, SessionRefreshAnswer},
};
use azul_crypto::{rng::OsRng, Rng};

use super::storage::CHALLENGE;

pub const ACCOUNT: AccountId = AccountId::from_bytes([1; 16]);
const DEVICE: DeviceId = DeviceId::from_bytes([2; 16]);
const CREDENTIAL: &[u8] = b"the credential of this test";
pub const NEW_CREDENTIAL: &[u8] = b"the next credential of this test";

/// The randomness of the system.
pub struct Random;

impl Entropy for Random {
    fn fill(&mut self, out: &mut [u8]) -> Result<(), EntropyError> {
        OsRng.fill(out).map_err(|_| EntropyError::Os)
    }
}

#[derive(Clone)]
pub struct Person {
    key: Arc<DocumentKey>,
    /// How often this person was asked who he is.
    asked: Arc<AtomicUsize>,
    /// How long this person needs to open the keychain, in milliseconds.
    needs: Arc<AtomicU64>,
    /// The keychain stays closed.
    refuses: Arc<AtomicBool>,
}

impl fmt::Debug for Person {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str("Person")
    }
}

impl Person {
    pub fn new() -> Person {
        Person {
            key: Arc::new(DocumentKey::generate(&mut Random).unwrap()),
            asked: Arc::new(AtomicUsize::new(0)),
            needs: Arc::new(AtomicU64::new(0)),
            refuses: Arc::new(AtomicBool::new(false)),
        }
    }

    /// From now on this person takes so long until the keychain is open.
    pub fn takes_time(&self, milliseconds: u64) {
        self.needs.store(milliseconds, Ordering::SeqCst);
    }

    /// From now on this person does not open the keychain.
    pub fn refuses(&self) {
        self.refuses.store(true, Ordering::SeqCst);
    }

    pub fn was_asked(&self) -> usize {
        self.asked.load(Ordering::SeqCst)
    }

    /// Whether this `hello` is from this person's device, and for the connection with this exporter.
    pub fn is_proven(&self, hello: &HelloBody, exporter: &Exporter) -> bool {
        let Proof::Key { public, signatures } = &hello.proof else {
            return false;
        };
        let proof = HelloProof {
            public: SignerPublic::from_bytes(public.as_bytes()).unwrap(),
            signature: SignatureSet::from_bytes(signatures.as_bytes()).unwrap(),
            hardware: None,
        };
        let from = HelloFrom::Device(DEVICE);
        let named = self.key.public().id();
        hello.credential.as_bytes() == CREDENTIAL
            && verify_hello_proof(&from, &ACCOUNT, exporter, &named, None, &proof).is_ok()
    }

    /// What a node answers to a `session_refresh`: a new credential for this device and its key.
    pub fn refresh(&self, body: &[u8]) -> Vec<u8> {
        let request = RefreshRequest::decode(body).expect("a request");
        let RefreshProof::Key(proof) = &request.proof else {
            panic!("this device has no token");
        };
        let keys = ProofKeys {
            public: self.key.public(),
            hardware: None,
        };
        let subject = DEVICE.as_bytes();
        let is_ours = proof.challenge == CHALLENGE
            && verify_key_proof(ProofPurpose::Refresh, &ACCOUNT, subject, &keys, proof).is_ok();
        let said = if is_ours {
            Answered::Done(SessionRefreshAnswer {})
        } else {
            Answered::Refused(
                Forbidden {
                    why: WhyForbidden::NotProven,
                }
                .into(),
            )
        };
        let mut bytes = said.start().unwrap();
        if is_ours {
            let new = RefreshAnswerWire::granted(NEW_CREDENTIAL.to_vec(), None, None, Vec::new());
            bytes.extend_from_slice(&new.encode().unwrap());
        }
        bytes
    }
}

impl Account for Person {
    fn hello(&self, exporter: &Exporter) -> Result<Introduction, NoCredential> {
        self.asked.fetch_add(1, Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(self.needs.load(Ordering::SeqCst)));
        if self.refuses.load(Ordering::SeqCst) {
            return Err(NoCredential);
        }
        let from = HelloFrom::Device(DEVICE);
        let proof = sign_hello_proof(&from, &ACCOUNT, exporter, &self.key, &mut Random);
        Ok(Introduction {
            credential: CredentialBytes::new(CREDENTIAL.to_vec()).unwrap(),
            holder: Holder::Key(proof.map_err(|_| NoCredential)?),
        })
    }

    fn renewal(&self, challenge: &Challenge) -> Result<RefreshRequest, NoCredential> {
        let subject = DEVICE.as_bytes();
        let purpose = ProofPurpose::Refresh;
        let proof = sign_key_proof(
            purpose,
            &ACCOUNT,
            subject,
            challenge,
            &self.key,
            &mut Random,
        );
        Ok(RefreshRequest {
            account: ACCOUNT,
            subject: RefreshSubject::Device(DEVICE),
            proof: RefreshProof::Key(proof.map_err(|_| NoCredential)?),
            client: ClientVersion::new(1, 0, 0),
        })
    }
}
