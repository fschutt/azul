//! The key agent: the one place the escrow seed exists, for the length of one recovery.
//!
//! [`KeyAgent`] is what the officers and the operator talk to. The real agent is an attested
//! confidential VM (the image and its attestation policy are ledger rows). [`SoftAgent`] is the
//! software double: the same checks and the same order, with the platform's signature made by a
//! [`SoftPlatform`] and the wipe observable.
//!
//! A recovery has these steps:
//!
//! 1. [`KeyAgent::begin`]: the agent checks its own image against the signed list of measurements,
//!    checks that the request names its escrow key and its generation of shares, and makes a session
//!    key pair (suite 4) that lives for this recovery only.
//! 2. [`KeyAgent::attest`]: one report for each officer's client, each with the client's nonce.
//! 3. [`KeyAgent::accept_share`]: one release for each officer. The checks run in this order:
//!    the request id, the roster (officer and index), a repeated index, the report the release names,
//!    the officer's signature, and last the opening of the sealed share.
//! 4. [`KeyAgent::finish`]: join the shares, check that they rebuild the escrow key, run the task,
//!    sign an audit record, hand it to the log, and only then return the result. A log that refuses
//!    the record gets no result out.
//!
//! Whatever the outcome, the agent wipes every buffer that held the seed, a share or a KEM secret and
//! reports what it wiped ([`WipeReport`]). It starts empty and ends empty ([`KeyAgent::is_empty`]).
//!
//! The honest limit of the double: it zeroes what it owns, in place, and checks the bytes. It cannot
//! see copies the compiler made on the stack or the allocator left behind. The real agent's answer
//! to that is its VM: the memory is encrypted and goes away with the VM.

use core::fmt;

use azul_crypto::hash::{hash_role, HashRole};
use azul_crypto::kem::{kem_keygen, KemPublic, KemSecret};
use azul_crypto::seal::open;
use azul_crypto::sig::{verify, SigningKeys, Verdict, VerifyKeys};
use azul_crypto::{ct, KeyId, Policy, Rng};
use zeroize::Zeroizing;

use crate::attest::{Attestation, AttestationPolicy, Measurement, SoftPlatform};
use crate::audit::{hex, record_text, AuditRecord, LogSink};
use crate::custody::Custody;
use crate::error::EscrowError;
use crate::key::{check_escrow_suite, EscrowKey, MasterSeed, ESCROW_SUITE};
use crate::release::{release_context, release_message, ShareRelease, RELEASE_DOMAIN};
use crate::request::{put, RecoveryRequest, Task};
use crate::rotate::{reshare, rotate, Handover, MemberWrap, Reshared, RetiringKey, Rotated};
use crate::shares::{join_and_check, SealedShare, SeedShare};
use crate::wipe::WipeReport;
use crate::wrap::{open_wrap, seal_recovered, wrap_key_id, wrap_open_error};

/// The most reports one recovery issues: one for each possible officer.
pub const MAX_REPORTS: usize = 255;

/// One officer on the roster of the agent: the share index and the keys the officer's releases are
/// verified with.
#[derive(Debug, Clone)]
pub struct RosterEntry {
    /// The share index of the officer, 1 to `n`.
    pub index: u8,
    /// The officer's signing keys (public).
    pub keys: VerifyKeys,
}

/// What an agent is started with. The operator takes all of it from signed registry data.
#[derive(Debug)]
pub struct AgentConfig {
    /// The escrow public key. The shares must rebuild exactly this key.
    pub escrow: EscrowKey,
    /// The generation of the shares the agent accepts.
    pub generation: u32,
    /// The custody: `k`, `n` and the suites.
    pub custody: Custody,
    /// The officers of this generation, `n` entries.
    pub roster: Vec<RosterEntry>,
    /// The measurement of the agent's own image.
    pub measurement: Measurement,
    /// The platform root, the release lane's keys and the signed list of measurements.
    pub attestation: AttestationPolicy,
    /// The double of the platform, which signs the reports.
    pub platform: SoftPlatform,
    /// The agent's own signing keys for the audit record (the suite of the custody).
    pub audit_signer: SigningKeys,
}

/// What the agent gives back after a task.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TaskResult {
    /// The member key, sealed to the member's new key.
    Recovered {
        /// The member the key belongs to.
        member_id: Vec<u8>,
        /// The AZX envelope of the member key, sealed to the member's new key.
        envelope: Vec<u8>,
    },
    /// The same key with new shares of the next generation.
    Reshared(Reshared),
    /// A new key, every wrap sealed to it, and new shares.
    Rotated(Rotated),
}

/// The result of a task and the signed audit record that is already in the log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    /// The record the log took before this outcome was returned.
    pub audit: AuditRecord,
    /// What the task made.
    pub result: TaskResult,
}

/// The interface of a key agent.
pub trait KeyAgent {
    /// Starts a recovery. Gives the request id, which the officers sign for.
    ///
    /// # Errors
    ///
    /// `RecoveryRunning` when one runs already, `Attestation` when the agent's own image is not on
    /// the signed list, `WrongEscrowKey` or `StaleGeneration` when the request names another key or
    /// generation, and the errors of the session key generation.
    fn begin(&mut self, request: RecoveryRequest, rng: &mut dyn Rng) -> Result<Vec<u8>, EscrowError>;

    /// A report for one officer's client, with the client's nonce.
    ///
    /// # Errors
    ///
    /// `NoRecovery`, `Attestation(Nonce)` for a nonce outside 16 to 64 bytes, `TooLarge` after
    /// [`MAX_REPORTS`] reports.
    fn attest(&mut self, nonce: &[u8], rng: &mut dyn Rng) -> Result<Attestation, EscrowError>;

    /// Takes one release. A release that fails any check changes nothing.
    ///
    /// # Errors
    ///
    /// `NoRecovery`, `ReleaseNotBound`, `OfficerNotListed`, `RepeatedShare`, `OfficerSignature`,
    /// `ShareDoesNotOpen`, `Malformed`.
    fn accept_share(&mut self, release: &ShareRelease) -> Result<(), EscrowError>;

    /// Joins the shares, runs the task, signs the audit record, hands it to `sink` and returns the
    /// result. The agent wipes on every path. `now` is the time in seconds since 1970, from the
    /// caller (this crate reads no clock).
    ///
    /// # Errors
    ///
    /// `NoRecovery`, `TooFewShares`, `SeedMismatch`, `WrapDoesNotOpen`, `Sink` when the log refuses
    /// the record (no result is returned then), and the errors of sealing and signing.
    fn finish(&mut self, now: u64, sink: &mut dyn LogSink, rng: &mut dyn Rng) -> Result<Outcome, EscrowError>;

    /// Ends a running recovery without a result and wipes.
    fn abort(&mut self);

    /// Whether the agent holds nothing: no session, no share, no key.
    fn is_empty(&self) -> bool;
}

/// What one recovery holds. Every field that holds secret bytes is wiped by [`Session::wipe`].
struct Session {
    request: RecoveryRequest,
    request_id: Vec<u8>,
    session_public: KemPublic,
    session_secret: KemSecret,
    issued: Vec<Vec<u8>>,
    officers: Vec<(u8, KeyId)>,
    shares: Vec<SeedShare>,
    seed: Option<MasterSeed>,
    escrow_secret: Option<KemSecret>,
    member_key: Option<Zeroizing<Vec<u8>>>,
    report: WipeReport,
}

impl Session {
    /// Wipes everything that held secret bytes and gives the report.
    fn wipe(mut self) -> WipeReport {
        let mut report = core::mem::take(&mut self.report);
        for share in &mut self.shares {
            report.wipe_share(share);
        }
        if let Some(seed) = self.seed.as_mut() {
            report.wipe_seed("seed", seed);
        }
        if let Some(secret) = self.escrow_secret.as_mut() {
            report.wipe_secret("escrow-secret", secret);
        }
        report.wipe_secret("session-secret", &mut self.session_secret);
        if let Some(key) = self.member_key.as_mut() {
            report.wipe_bytes("member-key", key.as_mut_slice());
        }
        report
    }
}

/// The software double of the key agent.
pub struct SoftAgent {
    config: AgentConfig,
    policy: Policy,
    session: Option<Session>,
    last_wipe: Option<WipeReport>,
}

impl fmt::Debug for SoftAgent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SoftAgent").field("running", &self.session.is_some()).finish_non_exhaustive()
    }
}

fn check_config(config: &AgentConfig) -> Result<(), EscrowError> {
    check_escrow_suite(config.escrow.public().suite)?;
    let n = usize::from(config.custody.n());
    if config.roster.len() != n {
        return Err(EscrowError::Malformed("escrow-roster-size"));
    }
    for (i, entry) in config.roster.iter().enumerate() {
        if entry.index == 0 || usize::from(entry.index) > n {
            return Err(EscrowError::Malformed("escrow-roster-index"));
        }
        if entry.keys.suite != config.custody.sig_suite() {
            return Err(EscrowError::Malformed("escrow-roster-suite"));
        }
        let repeated = config.roster.iter().take(i).any(|other| other.index == entry.index || other.keys.bundle_id() == entry.keys.bundle_id());
        if repeated {
            return Err(EscrowError::Malformed("escrow-roster-repeated"));
        }
    }
    if config.audit_signer.suite() != config.custody.sig_suite() {
        return Err(EscrowError::Malformed("escrow-audit-signer-suite"));
    }
    Ok(())
}

/// The lines of the audit record that name the custody and the officers the new shares go to.
fn handover_lines(lines: &mut Vec<(&'static str, String)>, handover: &Handover) {
    lines.push(("new-custody", format!("{}-of-{}", handover.custody().k(), handover.custody().n())));
    for (i, officer) in handover.officers().iter().enumerate() {
        lines.push(("new-officer", format!("{} {}", i + 1, hex(&officer.id().0))));
    }
}

/// A SHA-384 over what a reshare or a rotation hands out: every sealed share, every wrap and the
/// new public record, each with its length. The audit record binds the result by it.
fn result_digest(sealed: &[SealedShare], wraps: &[MemberWrap], record: Option<&[u8]>) -> Vec<u8> {
    let mut message = Vec::new();
    for item in sealed {
        put(&mut message, &item.envelope);
    }
    for item in wraps {
        put(&mut message, &item.wrap);
    }
    if let Some(record) = record {
        put(&mut message, record);
    }
    hash_role(HashRole::Content, &message).bytes
}

impl SoftAgent {
    /// An agent with its configuration. The roster must have exactly `n` entries with distinct
    /// indices (1 to `n`) and distinct officers, all of the custody's signature suite.
    ///
    /// # Errors
    ///
    /// `Malformed` naming the roster or the audit signer, `SuiteTooWeak` for an escrow key that is
    /// not suite 4.
    pub fn new(config: AgentConfig) -> Result<SoftAgent, EscrowError> {
        check_config(&config)?;
        Ok(SoftAgent { config, policy: Policy::strongest(), session: None, last_wipe: None })
    }

    /// What the last recovery wiped, if one has ended.
    #[must_use]
    pub fn last_wipe(&self) -> Option<&WipeReport> {
        self.last_wipe.as_ref()
    }

    /// The configuration the agent runs with.
    #[must_use]
    pub fn config(&self) -> &AgentConfig {
        &self.config
    }

    /// The task, from the first share to the audit record. Every secret it makes is kept in the
    /// session so that the caller's wipe reaches it.
    fn run(config: &AgentConfig, policy: &Policy, session: &mut Session, now: u64, sink: &mut dyn LogSink, rng: &mut dyn Rng) -> Result<Outcome, EscrowError> {
        let need = usize::from(config.custody.k());
        let have = session.shares.len();
        if have < need {
            return Err(EscrowError::TooFewShares { have, need });
        }
        let (seed, secret) = join_and_check(&session.shares, &config.escrow)?;
        let seed = session.seed.insert(seed);
        let secret = session.escrow_secret.insert(secret);
        let escrow_id = config.escrow.id();
        let mut lines: Vec<(&'static str, String)> = vec![
            ("ticket", session.request.ticket().to_owned()),
            ("request", hex(&session.request_id)),
            ("task", session.request.task().name().to_owned()),
            ("escrow-key", hex(&escrow_id.0)),
            ("generation", session.request.generation().to_string()),
            ("custody", format!("{}-of-{}", config.custody.k(), config.custody.n())),
            ("agent-image", config.measurement.hex()),
            ("agent-session-key", hex(&session.session_public.key_id().0)),
            ("time", now.to_string()),
        ];
        for (index, officer) in &session.officers {
            lines.push(("officer", format!("{index} {}", hex(&officer.0))));
        }
        let result = match session.request.task() {
            Task::Recover { member_id, wrap, new_key } => {
                let plain = open_wrap(policy, secret, &escrow_id, member_id, wrap).map_err(wrap_open_error)?;
                let plain = session.member_key.insert(plain);
                let envelope = seal_recovered(policy, member_id, &escrow_id, plain.as_slice(), new_key, rng)?;
                lines.push(("member", hex(member_id)));
                lines.push(("wrap", hex(&hash_role(HashRole::Content, wrap).bytes)));
                lines.push(("new-key", hex(&new_key.key_id().0)));
                lines.push(("result", hex(&hash_role(HashRole::Content, &envelope).bytes)));
                TaskResult::Recovered { member_id: member_id.clone(), envelope }
            }
            Task::Reshare { handover } => {
                let reshared = reshare(policy, seed, &config.escrow, session.request.generation(), handover, rng, &mut session.report)?;
                lines.push(("new-generation", reshared.generation.to_string()));
                handover_lines(&mut lines, handover);
                lines.push(("result", hex(&result_digest(&reshared.sealed, &[], None))));
                TaskResult::Reshared(reshared)
            }
            Task::Rotate { handover, wraps } => {
                let old = RetiringKey { escrow: &config.escrow, secret };
                let rotated = rotate(policy, &old, wraps, handover, rng, &mut session.report)?;
                lines.push(("new-escrow-key", hex(&rotated.escrow.id().0)));
                lines.push(("new-generation", rotated.generation.to_string()));
                lines.push(("wraps", rotated.wraps.len().to_string()));
                handover_lines(&mut lines, handover);
                lines.push(("result", hex(&result_digest(&rotated.sealed, &rotated.wraps, Some(&rotated.escrow.to_record())))));
                TaskResult::Rotated(rotated)
            }
        };
        let audit = AuditRecord::sign(policy, &config.audit_signer, record_text(&lines), rng)?;
        sink.append(&audit).map_err(|refused| EscrowError::Sink(refused.0))?;
        Ok(Outcome { audit, result })
    }
}

impl KeyAgent for SoftAgent {
    fn begin(&mut self, request: RecoveryRequest, rng: &mut dyn Rng) -> Result<Vec<u8>, EscrowError> {
        if self.session.is_some() {
            return Err(EscrowError::RecoveryRunning);
        }
        self.config.attestation.check_image(&self.policy, &self.config.measurement)?;
        let escrow_id = self.config.escrow.id();
        if *request.escrow_key_id() != escrow_id {
            return Err(EscrowError::WrongEscrowKey);
        }
        if request.generation() != self.config.generation {
            return Err(EscrowError::StaleGeneration { got: request.generation(), want: self.config.generation });
        }
        match request.task() {
            Task::Recover { wrap, .. } => {
                if wrap_key_id(wrap)? != escrow_id {
                    return Err(EscrowError::WrongEscrowKey);
                }
            }
            Task::Reshare { .. } => {}
            Task::Rotate { wraps, .. } => {
                for item in wraps {
                    if wrap_key_id(&item.wrap)? != escrow_id {
                        return Err(EscrowError::WrongEscrowKey);
                    }
                }
            }
        }
        let (session_public, session_secret) = kem_keygen(ESCROW_SUITE, rng)?;
        let request_id = request.id();
        self.session = Some(Session {
            request,
            request_id: request_id.clone(),
            session_public,
            session_secret,
            issued: Vec::new(),
            officers: Vec::new(),
            shares: Vec::new(),
            seed: None,
            escrow_secret: None,
            member_key: None,
            report: WipeReport::default(),
        });
        Ok(request_id)
    }

    fn attest(&mut self, nonce: &[u8], rng: &mut dyn Rng) -> Result<Attestation, EscrowError> {
        let session = self.session.as_mut().ok_or(EscrowError::NoRecovery)?;
        if session.issued.len() >= MAX_REPORTS {
            return Err(EscrowError::TooLarge { what: "escrow-reports", len: session.issued.len() + 1, max: MAX_REPORTS });
        }
        let report = self.config.platform.attest(&self.policy, &self.config.measurement, &session.session_public, nonce, rng)?;
        session.issued.push(report.digest());
        Ok(report)
    }

    fn accept_share(&mut self, release: &ShareRelease) -> Result<(), EscrowError> {
        let session = self.session.as_mut().ok_or(EscrowError::NoRecovery)?;
        if !ct::ct_eq(&release.request_id, &session.request_id) {
            return Err(EscrowError::ReleaseNotBound);
        }
        let entry = self
            .config
            .roster
            .iter()
            .find(|entry| entry.index == release.index && entry.keys.bundle_id() == release.officer)
            .ok_or(EscrowError::OfficerNotListed)?;
        if session.shares.iter().any(|share| share.index() == release.index) {
            return Err(EscrowError::RepeatedShare(release.index));
        }
        if !session.issued.iter().any(|digest| ct::ct_eq(digest, &release.report_digest)) {
            return Err(EscrowError::ReleaseNotBound);
        }
        if release.signature.suite != self.config.custody.sig_suite() {
            return Err(EscrowError::OfficerSignature);
        }
        let message = release_message(&release.request_id, &release.report_digest, &release.officer, release.index, &release.sealed);
        match verify(&self.policy, &entry.keys, RELEASE_DOMAIN, &message, &release.signature) {
            Verdict::Verified(_) => {}
            Verdict::Unverified(_) => return Err(EscrowError::OfficerSignature),
        }
        let ctx = release_context(&release.request_id, &release.report_digest, &release.officer, release.index);
        let mut plain = open(&self.policy, &session.session_secret, &ctx, &release.sealed).map_err(|_| EscrowError::ShareDoesNotOpen)?;
        let share = SeedShare::from_bytes(&plain);
        session.report.wipe_bytes("share-plain", plain.as_mut_slice());
        let share = share?;
        if share.index() != release.index {
            return Err(EscrowError::Malformed("escrow-share-index"));
        }
        session.officers.push((release.index, release.officer));
        session.shares.push(share);
        Ok(())
    }

    fn finish(&mut self, now: u64, sink: &mut dyn LogSink, rng: &mut dyn Rng) -> Result<Outcome, EscrowError> {
        let mut session = self.session.take().ok_or(EscrowError::NoRecovery)?;
        let result = SoftAgent::run(&self.config, &self.policy, &mut session, now, sink, rng);
        self.last_wipe = Some(session.wipe());
        result
    }

    fn abort(&mut self) {
        if let Some(session) = self.session.take() {
            self.last_wipe = Some(session.wipe());
        }
    }

    fn is_empty(&self) -> bool {
        self.session.is_none()
    }
}

#[cfg(test)]
#[path = "agent_test.rs"]
mod agent_test;
