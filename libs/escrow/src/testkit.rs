//! Helpers for the tests: a deterministic random source and throw-away keys. Every key made here is
//! a test key. It is made from a fixed stream and is thrown away with the test.

use azul_crypto::kem::{kem_keygen, KemPublic, KemSecret};
use azul_crypto::registry::SUITE_STRONG_1024;
use azul_crypto::sig::{sig_keygen, SigningKeys, VerifyKeys};
use azul_crypto::{Policy, Rng, RngError, SuiteId};

use crate::agent::{AgentConfig, KeyAgent, RosterEntry, SoftAgent};
use crate::attest::{AttestationPolicy, Measurement, MeasurementList, SoftPlatform};
use crate::custody::Custody;
use crate::key::{derive_escrow_key, EscrowKey, MasterSeed};
use crate::release::{release_share, ReportCheck, ShareRelease};
use crate::request::{RecoveryRequest, Task};
use crate::shares::{seal_share, split_seed, OfficerBundle, OfficerSecrets, SealedShare};
use crate::wrap::wrap_member_key;

/// A deterministic source (SplitMix64). ONLY for tests: a real caller never fixes its bytes.
pub(crate) struct TestRng(u64);

impl TestRng {
    pub(crate) fn new(seed: u64) -> TestRng {
        TestRng(seed)
    }

    fn draw(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
}

impl Rng for TestRng {
    fn fill(&mut self, out: &mut [u8]) -> Result<(), RngError> {
        for chunk in out.chunks_mut(8) {
            let bytes = self.draw().to_le_bytes();
            chunk.copy_from_slice(&bytes[..chunk.len()]);
        }
        Ok(())
    }
}

/// A source that fails.
pub(crate) struct BrokenRng;

impl Rng for BrokenRng {
    fn fill(&mut self, _out: &mut [u8]) -> Result<(), RngError> {
        Err(RngError)
    }
}

/// A seed of 64 bytes that all have the value `byte`.
pub(crate) fn seed_of(byte: u8) -> MasterSeed {
    MasterSeed::from_bytes(&[byte; 64]).unwrap()
}

/// The escrow key pair of the seed `seed_of(byte)`.
pub(crate) fn escrow_of(byte: u8) -> (MasterSeed, EscrowKey, KemSecret) {
    let seed = seed_of(byte);
    let (escrow, secret) = derive_escrow_key(&seed).unwrap();
    (seed, escrow, secret)
}

/// The bytes of the agent image the tests run (a throw-away value).
pub(crate) const IMAGE_V1: &[u8] = b"azlin escrow agent image v1 (a throw-away test value)";

/// A second image on the signed list.
pub(crate) const IMAGE_V2: &[u8] = b"azlin escrow agent image v2 (a throw-away test value)";

/// An image that is NOT on the signed list.
pub(crate) const IMAGE_V3: &[u8] = b"azlin escrow agent image v3 (a throw-away test value)";

/// The platform's keys (the double of the vendor's root).
pub(crate) fn platform_keys() -> (VerifyKeys, SigningKeys) {
    sig_keygen(SUITE_STRONG_1024, &mut TestRng::new(7001)).unwrap()
}

/// The keys of the release lane that signs the list of measurements.
pub(crate) fn release_keys() -> (VerifyKeys, SigningKeys) {
    sig_keygen(SUITE_STRONG_1024, &mut TestRng::new(7002)).unwrap()
}

/// The agent's own audit keys of a suite.
pub(crate) fn audit_keys(suite: SuiteId) -> (VerifyKeys, SigningKeys) {
    sig_keygen(suite, &mut TestRng::new(7003)).unwrap()
}

/// The signed list of the images `v1` and `v2`.
pub(crate) fn signed_list(policy: &Policy) -> MeasurementList {
    let both = vec![Measurement::of_image(IMAGE_V1), Measurement::of_image(IMAGE_V2)];
    MeasurementList::sign(policy, &release_keys().1, both, &mut TestRng::new(7004)).unwrap()
}

/// The policy an officer's client and the agent check against.
pub(crate) fn attestation_policy() -> AttestationPolicy {
    AttestationPolicy::new(platform_keys().0, release_keys().0, signed_list(&Policy::strongest()))
}

/// A complete escrow: the custody, the escrow key, the officers with their keys, the shares sealed
/// to them, one wrapped member key and the member's new key. Every key is a throw-away test key.
pub(crate) struct Rig {
    pub(crate) policy: Policy,
    pub(crate) custody: Custody,
    pub(crate) generation: u32,
    pub(crate) seed: MasterSeed,
    pub(crate) escrow: EscrowKey,
    pub(crate) officers: Vec<(OfficerBundle, OfficerSecrets)>,
    pub(crate) stored: Vec<SealedShare>,
    pub(crate) member_id: Vec<u8>,
    pub(crate) member_key: Vec<u8>,
    pub(crate) wrap: Vec<u8>,
    pub(crate) new_public: KemPublic,
    pub(crate) new_secret: KemSecret,
}

impl Rig {
    /// A rig for `custody`. The escrow seed is `seed_of(key_byte)`, the stream makes the rest.
    pub(crate) fn new(custody: Custody, key_byte: u8, stream: u64) -> Rig {
        let policy = Policy::strongest();
        let mut rng = TestRng::new(stream);
        let (seed, escrow, _) = escrow_of(key_byte);
        let officers: Vec<(OfficerBundle, OfficerSecrets)> =
            (0..custody.n()).map(|_| OfficerSecrets::generate(&[custody.share_suite()], custody.sig_suite(), &mut rng).unwrap()).collect();
        let shares = split_seed(&seed, &custody, &mut rng).unwrap();
        let generation = 1;
        let stored = shares
            .iter()
            .zip(&officers)
            .map(|(share, (bundle, _))| seal_share(&policy, share, &escrow.id(), generation, bundle, &custody, &mut rng).unwrap())
            .collect();
        let member_id = b"member-ada".to_vec();
        let member_key = b"the member key of Ada (a throw-away test value)".to_vec();
        let wrap = wrap_member_key(&policy, &member_id, &member_key, &escrow, &mut rng).unwrap();
        let (new_public, new_secret) = kem_keygen(SUITE_STRONG_1024, &mut rng).unwrap();
        Rig { policy, custody, generation, seed, escrow, officers, stored, member_id, member_key, wrap, new_public, new_secret }
    }

    /// The configuration of an honest agent that runs the image `v1`.
    pub(crate) fn config(&self) -> AgentConfig {
        let roster = self
            .officers
            .iter()
            .enumerate()
            .map(|(i, (bundle, _))| RosterEntry { index: u8::try_from(i + 1).unwrap(), keys: bundle.verify.clone() })
            .collect();
        AgentConfig {
            escrow: self.escrow.clone(),
            generation: self.generation,
            custody: self.custody,
            roster,
            measurement: Measurement::of_image(IMAGE_V1),
            attestation: attestation_policy(),
            platform: SoftPlatform::new(platform_keys().1),
            audit_signer: audit_keys(self.custody.sig_suite()).1,
        }
    }

    /// An honest agent.
    pub(crate) fn agent(&self) -> SoftAgent {
        SoftAgent::new(self.config()).unwrap()
    }

    /// The keys an audit record of this custody is verified with.
    pub(crate) fn audit_verify(&self) -> VerifyKeys {
        audit_keys(self.custody.sig_suite()).0
    }

    /// The request to recover the member key to the member's new key.
    pub(crate) fn request(&self, ticket: &str) -> RecoveryRequest {
        let task = Task::Recover { member_id: self.member_id.clone(), wrap: self.wrap.clone(), new_key: self.new_public.clone() };
        RecoveryRequest::new(self.escrow.id(), self.generation, ticket, task).unwrap()
    }

    /// The release of officer `officer` (0 based) to a running agent: the officer's client asks for a
    /// report with a nonce of its own, checks it and releases the stored share.
    pub(crate) fn release(&self, agent: &mut SoftAgent, request: &RecoveryRequest, officer: usize, rng: &mut TestRng) -> ShareRelease {
        let nonce = [u8::try_from(officer).unwrap() + 1; 24];
        let report = agent.attest(&nonce, rng).unwrap();
        let attest = attestation_policy();
        let check = ReportCheck { policy: &attest, attestation: &report, nonce: &nonce };
        release_share(&self.policy, &check, request, &self.stored[officer], &self.officers[officer].1, rng).unwrap()
    }
}
