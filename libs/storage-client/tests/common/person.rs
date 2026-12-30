//! A person with a device: its key, and what it signs.

use std::{
    fmt,
    sync::{
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
        Arc,
    },
    time::Duration,
};

use azlin_client::{Account, HelloNeeds, Holder, Introduction, NoCredential, Renewal};
use azlin_creds::{RefreshAnswerWire, RefreshFrom, RefreshRequest};
use azlin_regbase::{
    proof::{
        sign_hello_proof, sign_key_proof, verify_hello_proof, verify_key_proof, HelloFrom,
        HelloProof, ProofKeys, ProofPurpose,
    },
    AccountId, ClientVersion, DeviceId, DocumentKey, Exporter, SignatureSet, SignerPublic,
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

use super::group::Group;

pub const ACCOUNT: AccountId = AccountId::from_bytes([1; 16]);
pub const DEVICE: DeviceId = DeviceId::from_bytes([2; 16]);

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
    credential: Arc<CredentialBytes>,
    /// What a node gives out for a renewal.
    next_credential: Arc<Vec<u8>>,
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
    /// Somebody whose device has got its credential from this group.
    pub fn new(group: &Group) -> Person {
        let key = DocumentKey::generate(&mut Random).unwrap();
        let credential = || group.credential(key.public().id());
        Person {
            credential: Arc::new(CredentialBytes::new(credential()).unwrap()),
            next_credential: Arc::new(credential()),
            key: Arc::new(key),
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

    pub fn next_credential(&self) -> &[u8] {
        &self.next_credential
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
        hello.credential == *self.credential
            && verify_hello_proof(&from, &ACCOUNT, exporter, &named, None, &proof).is_ok()
    }

    /// What a node answers to a `session_refresh` on the connection with this exporter: a new credential for this device and its key.
    pub fn refresh(&self, body: &[u8], exporter: &Exporter) -> Vec<u8> {
        let request = RefreshRequest::decode(body).expect("a request");
        let RefreshFrom::Device { device, proof, .. } = &request.from else {
            panic!("this device has a key");
        };
        let keys = ProofKeys {
            public: self.key.public(),
            hardware: None,
        };
        let (purpose, subject) = (ProofPurpose::Refresh, device.as_bytes());
        let checked = verify_key_proof(purpose, &ACCOUNT, subject, exporter, &keys, proof);
        let is_ours = *device == DEVICE && checked.is_ok();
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
            let new = self.next_credential.to_vec();
            let answer = RefreshAnswerWire::granted(new, Vec::new(), Vec::new());
            bytes.extend_from_slice(&answer.encode().unwrap());
        }
        bytes
    }
}

impl Account for Person {
    fn hello_needs(&self) -> HelloNeeds {
        HelloNeeds::Nothing
    }

    fn hello(&self, exporter: &Exporter) -> Result<Introduction, NoCredential> {
        self.asked.fetch_add(1, Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(self.needs.load(Ordering::SeqCst)));
        if self.refuses.load(Ordering::SeqCst) {
            return Err(NoCredential);
        }
        let from = HelloFrom::Device(DEVICE);
        let proof = sign_hello_proof(&from, &ACCOUNT, exporter, &self.key, &mut Random);
        Ok(Introduction {
            credential: CredentialBytes::clone(&self.credential),
            holder: Holder::Key(proof.map_err(|_| NoCredential)?),
        })
    }
}

/// One renewal of the credential of a person. It gives back what the node has answered.
pub struct Renews(pub Person);

impl Renewal for Renews {
    type Answered = RefreshAnswerWire;

    fn question(&self, exporter: &Exporter) -> Result<RefreshRequest, NoCredential> {
        let (purpose, subject) = (ProofPurpose::Refresh, DEVICE.as_bytes());
        let key = &self.0.key;
        let proof = sign_key_proof(purpose, &ACCOUNT, subject, exporter, key, &mut Random);
        Ok(RefreshRequest {
            account: ACCOUNT,
            from: RefreshFrom::Device {
                device: DEVICE,
                proof: proof.map_err(|_| NoCredential)?,
                last: None,
            },
            client: ClientVersion::new(1, 0, 0),
        })
    }

    fn answered(self, answer: RefreshAnswerWire) -> RefreshAnswerWire {
        answer
    }
}
