//! A person with a device: its key, and what it signs.

use std::{
    fmt,
    sync::{
        atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};

use azlin_client::{Account, HelloNeeds, Holder, Introduction, NoCredential, Renewal, Renewed};
use azlin_creds::{Credential, RefreshAnswerWire, RefreshFrom, RefreshRequest};
use azlin_regbase::{
    proof::{
        sign_hello_proof, sign_key_proof, verify_hello_proof, verify_key_proof, HelloFrom,
        HelloProof, ProofKeys,
    },
    AccountId, AsksFrom, ClientVersion, DeviceId, DocumentKey, Exporter, SignatureSet, SignerId,
    SignerPublic,
};
use azlin_seams::{Entropy, EntropyError};
use azlin_session::Issuers;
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
    account: AccountId,
    key: Arc<DocumentKey>,
    credential: Arc<CredentialBytes>,
    /// What a node gives out for a renewal.
    next_credential: Arc<Mutex<Vec<u8>>>,
    /// How often this person was asked who he is.
    asked: Arc<AtomicUsize>,
    /// How long this person needs to open the keychain, in milliseconds.
    needs: Arc<AtomicU64>,
    /// The keychain stays closed.
    refuses: Arc<AtomicBool>,
    /// The number of the last renewal that the nodes have answered.
    renewals: Arc<AtomicU32>,
}

impl fmt::Debug for Person {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str("Person")
    }
}

impl Person {
    /// Somebody of this account whose device has got its credential from this group.
    pub fn new(group: &Group, account: AccountId) -> Person {
        let key = DocumentKey::generate(&mut Random).unwrap();
        let credential = || group.credential_of(account, key.public().id());
        Person {
            account,
            credential: Arc::new(CredentialBytes::new(credential()).unwrap()),
            next_credential: Arc::new(Mutex::new(credential())),
            key: Arc::new(key),
            asked: Arc::new(AtomicUsize::new(0)),
            needs: Arc::new(AtomicU64::new(0)),
            refuses: Arc::new(AtomicBool::new(false)),
            renewals: Arc::new(AtomicU32::new(0)),
        }
    }

    pub const fn account(&self) -> AccountId {
        self.account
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

    /// The name of the key of this device.
    pub fn key_id(&self) -> SignerId {
        self.key.public().id()
    }

    pub fn next_credential(&self) -> Vec<u8> {
        self.next_credential.lock().unwrap().clone()
    }

    /// From now on this is what a node gives out for a renewal.
    pub fn gets_next(&self, credential: Vec<u8>) {
        *self.next_credential.lock().unwrap() = credential;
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
        let shown = hello.credential.as_bytes();
        let is_ours = shown == self.credential.as_bytes() || shown == self.next_credential();
        is_ours && verify_hello_proof(&from, &self.account, exporter, &named, None, &proof).is_ok()
    }

    /// From now on the nodes have answered so many renewals of this device.
    pub fn has_renewed(&self, times: u32) {
        self.renewals.store(times, Ordering::SeqCst);
    }

    /// The proof that this device has its key, for a `hello` on the connection with this exporter.
    fn proves(&self, exporter: &Exporter) -> Result<HelloProof, NoCredential> {
        let from = HelloFrom::Device(DEVICE);
        let proof = sign_hello_proof(&from, &self.account, exporter, &self.key, &mut Random);
        proof.map_err(|_| NoCredential)
    }

    /// What a node answers to a `session_refresh` on the connection with this exporter: a new credential for this device and its key. A
    /// question with a number that was there already gets none.
    pub fn refresh(&self, body: &[u8], exporter: &Exporter) -> Vec<u8> {
        let request = RefreshRequest::decode(body).expect("a request");
        let RefreshFrom::Device {
            device,
            proof,
            attempt,
            ..
        } = &request.from
        else {
            panic!("this device has a key");
        };
        let keys = ProofKeys {
            public: self.key.public(),
            hardware: None,
        };
        let checked = verify_key_proof(&request.from.says(), &self.account, exporter, &keys, proof);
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
            let last = self.renewals.fetch_max(*attempt, Ordering::SeqCst);
            let answer = if *attempt > last {
                let new = self.next_credential();
                RefreshAnswerWire::granted(new, None, Vec::new())
            } else {
                RefreshAnswerWire::NotTheNewest { attempt: last }
            };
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
        Ok(Introduction {
            credential: CredentialBytes::clone(&self.credential),
            holder: Holder::Key(self.proves(exporter)?),
        })
    }
}

/// One renewal of the credential of a person. It gives back what the node has answered.
pub struct Renews {
    person: Person,
    /// The number of the last question.
    attempt: AtomicU32,
}

impl Renews {
    /// By a program that has just started, and counts its questions from 1.
    pub fn of(person: &Person) -> Renews {
        Renews {
            person: person.clone(),
            attempt: AtomicU32::new(0),
        }
    }
}

impl Renewal for Renews {
    type Answered = RefreshAnswerWire;

    fn question(&self, exporter: &Exporter) -> Result<RefreshRequest, NoCredential> {
        let attempt = self.attempt.fetch_add(1, Ordering::SeqCst) + 1;
        let asks = AsksFrom::Device {
            device: DEVICE,
            last: None,
            attempt,
        };
        let (key, account) = (&self.person.key, self.person.account);
        let proof = sign_key_proof(&asks, &account, exporter, key, &mut Random);
        Ok(RefreshRequest {
            account,
            from: RefreshFrom::Device {
                device: DEVICE,
                proof: proof.map_err(|_| NoCredential)?,
                last: None,
                attempt,
            },
            client: ClientVersion::new(1, 0, 0),
        })
    }

    fn proves(&self, exporter: &Exporter) -> Result<HelloProof, NoCredential> {
        self.person.proves(exporter)
    }

    fn answered(
        &self,
        answer: RefreshAnswerWire,
        issuers: &dyn Issuers,
    ) -> Renewed<RefreshAnswerWire> {
        match &answer {
            RefreshAnswerWire::NotTheNewest { attempt } => {
                self.attempt.fetch_max(*attempt, Ordering::SeqCst);
                Renewed::AskAnother
            }
            RefreshAnswerWire::Granted { credential, .. }
                if issuers
                    .gave_out(&Credential::decode(credential).unwrap())
                    .is_err() =>
            {
                Renewed::AskAnother
            }
            RefreshAnswerWire::Granted { .. } | RefreshAnswerWire::Refused { .. } => {
                Renewed::Over(answer)
            }
        }
    }
}
