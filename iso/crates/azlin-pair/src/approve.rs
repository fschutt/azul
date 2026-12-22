//! Approvals on a paired phone, without push notifications.
//!
//! The computer holds the request: [`Desk::post`] keeps it in memory with a fresh nonce,
//! [`Desk::serve`] answers the paired phones that dial in, [`Desk::wait`] returns their answer or
//! a timeout. The phone app, when it opens, calls [`fetch`] for each computer it is paired
//! with, shows [`render`]'s plain words, and answers with [`Asked::approve`] (its approval key
//! signs the statement that servers check) or [`Asked::refuse`] (a signed refusal, so the computer
//! can tell it was the phone that said no).
//!
//! The computer takes an answer only from a device the request names as eligible, for the
//! request it holds now (the nonce), before it expires, with every line it asked for unchanged,
//! a biometric at the strong tier, and a signature of that device's approval key. An answer
//! that fails a check drops the request: nothing is changed, and asking again makes a new one.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::time::{timeout_at, Instant};

use crate::approval::{self, ApproverSet};
use crate::bytes::{b64, b64_decode, hex, rfc3339, sha256};
use crate::device::{DeviceKey, Method, Prompt, Tier};
use crate::pair::{PairedComputer, PairedPhone};
use crate::secret::random;
use crate::transport::{expect_alpn, id_hex, recv_by, Channel, Dialer, EndpointId, Listener};
use crate::wire::{decode, encode, ApproveFrame, Direction, Sealed, Sealer, NONCE_LEN, VERSION};
use crate::{deadline_in, PairError, ALPN_APPROVE, CONNECT_SECS, SKEW_SECS};

/// An image to put live (an `azlin-activate-v1` statement).
pub const KIND_ACTIVATE: &str = "activate";
/// A change of the approver list (an `azlin-approvers-v1` document).
pub const KIND_APPROVERS: &str = "approvers";
/// A change of the release key this computer signs with (an `azlin-key-change-v1` statement).
pub const KIND_KEY: &str = "release-key";
/// The first line of a key change's statement.
pub const KEY_FORMAT: &str = "azlin-key-change-v1";
/// The first line of a signed refusal.
pub const REFUSE_FORMAT: &str = "azlin-refuse-v1";
/// The image fields of an activation, in the statement's order: what the computer fills in
/// from the signed manifest. The rest of the request (nonce, times, requester, approver, list)
/// is the desk's.
pub const IMAGE_KEYS: [&str; 8] = [
    "image_slug",
    "version",
    "arch",
    "channel",
    "floor",
    "manifest_sha256",
    "image_sig_key_id",
    "not_after",
];
/// How long an approval connection may stay quiet: long enough for the owner to read the
/// request and look at the phone.
const IDLE_SECS: i64 = crate::APPROVAL_TTL_SECS + 60;
/// How long one exchange may take once the connection is up.
const STEP_SECS: u64 = 30;
/// How many problems the desk remembers for its status.
const PROBLEMS_KEPT: usize = 20;

/// What the computer asks a phone to approve.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ask {
    /// An image to put live: the [`IMAGE_KEYS`] fields in that order, and the seq of the
    /// approver list the phones are in.
    Activate {
        image: Vec<(String, String)>,
        approver_set: u64,
    },
    /// The next approver list (its document) on top of the current one (`previous`); an
    /// approver of the current list signs it.
    Approvers { doc: String, previous: String },
    /// The release key with this id becomes the one this computer signs with.
    Key { key_id: String },
}

impl Ask {
    /// One line for a person.
    pub fn summary(&self) -> String {
        match self {
            Ask::Activate { image, .. } => {
                let get = |k: &str| {
                    image
                        .iter()
                        .find(|(key, _)| key == k)
                        .map(|(_, v)| v.as_str())
                        .unwrap_or("")
                };
                format!(
                    "put {} {} ({}) live",
                    get("image_slug"),
                    get("version"),
                    get("arch")
                )
            }
            Ask::Approvers { doc, .. } => match approval::ApproverSet::parse(doc) {
                Ok(s) => format!(
                    "approver list {}: {}",
                    s.seq,
                    s.approvers
                        .iter()
                        .map(|a| a.name.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
                Err(_) => "a change of the approver list".into(),
            },
            Ask::Key { key_id } => format!("sign releases with key {key_id}"),
        }
    }

    fn kind(&self) -> &'static str {
        match self {
            Ask::Activate { .. } => KIND_ACTIVATE,
            Ask::Approvers { .. } => KIND_APPROVERS,
            Ask::Key { .. } => KIND_KEY,
        }
    }

    /// Refuses what no phone could sign as asked: image fields other than [`IMAGE_KEYS`] in
    /// order or with a line break, an approver list that does not read.
    fn check(&self) -> Result<(), PairError> {
        match self {
            Ask::Activate { image, .. } => {
                let keys: Vec<&str> = image.iter().map(|(k, _)| k.as_str()).collect();
                if keys != IMAGE_KEYS {
                    return Err(PairError::Invalid(format!(
                        "an activation names {} in this order",
                        IMAGE_KEYS.join(", ")
                    )));
                }
                if image.iter().any(|(_, v)| v.contains(['\n', '\r'])) {
                    return Err(PairError::Invalid("a statement's value is one line".into()));
                }
                Ok(())
            }
            Ask::Approvers { doc, previous } => {
                let next = ApproverSet::parse(doc).map_err(PairError::Invalid)?;
                let prev = ApproverSet::parse(previous).map_err(PairError::Invalid)?;
                if !next.follows(&prev) {
                    return Err(PairError::Invalid(format!(
                        "list {} is not the one after list {}",
                        next.seq, prev.seq
                    )));
                }
                Ok(())
            }
            Ask::Key { key_id } => {
                if key_id.len() != 32 || !key_id.bytes().all(|b| b.is_ascii_hexdigit()) {
                    return Err(PairError::Invalid("not the id of a release key".into()));
                }
                Ok(())
            }
        }
    }
}

/// The statement a phone signs for a change of the release key: every line, in this order.
fn key_text(
    key_id: &str,
    nonce: &str,
    created: i64,
    expires: i64,
    requester: &str,
    approver: &str,
) -> String {
    format!(
        "{KEY_FORMAT}\nkey={key_id}\nnonce={nonce}\ncreated={created}\nexpires={expires}\nrequester={requester}\napprover={approver}\n"
    )
}

/// Whether a phone's check of its owner is enough for the request `text`: a biometric at the strong
/// tier; a stand-in ([`Tier::Test`]) only for an image that a test key signed.
fn gate_ok(kind: &str, text: &str, method: Method, tier: Tier) -> bool {
    let test_image = kind == KIND_ACTIVATE
        && text
            .lines()
            .find_map(|l| l.strip_prefix("image_sig_key_id="))
            .is_some_and(crate::approval::is_test_key_id);
    match tier {
        Tier::Strong => method.is_biometric(),
        Tier::Test => test_image,
        _ => false,
    }
}

/// A request as it travels to one phone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Request {
    /// The request's nonce (64 hex), which also names it.
    pub id: String,
    /// [`KIND_ACTIVATE`], [`KIND_APPROVERS`], or a kind a newer computer knows.
    pub kind: String,
    /// What the phone signs: for an activation the statement up to `approver_set` (the phone
    /// appends `method`, `tier` and `approved_at`); for an approver list its document.
    pub text: String,
    /// For an approver list, the current one: the phone shows who comes and who goes.
    #[serde(default)]
    pub previous: Option<String>,
    pub created: i64,
    pub expires: i64,
    /// The computer's device id and name.
    pub requester: String,
    pub requester_name: String,
}

/// What a phone is told when nothing is pending: the request that expired last, so a phone
/// opened too late can say so.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExpiredNote {
    pub summary: String,
    pub expired_at: i64,
}

/// The answer the computer took.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    /// Approved. `text` is the signed statement (an activation's approval file) or an
    /// approver list's signature line.
    Approved {
        device_id: String,
        name: String,
        text: String,
        method: Method,
        approved_at: i64,
    },
    /// Refused on the phone; `text` is the signed refusal.
    Refused {
        device_id: String,
        name: String,
        text: String,
    },
}

/// The pending request as the computer shows it while it waits.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingView {
    pub id: String,
    pub summary: String,
    pub created: i64,
    pub expires: i64,
    /// The names of the phones that may answer.
    pub eligible: Vec<String>,
}

/// What the computer shows while it waits.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct DeskStatus {
    pub pending: Option<PendingView>,
    /// The names of the phones that connected since the request was posted.
    pub connected: Vec<String>,
    /// Answers or connections that failed a check, newest last.
    pub problems: Vec<String>,
}

/// The nonces already answered, each remembered until its request's expiry plus the tolerated
/// clock difference, so an answer is taken once.
#[derive(Debug, Clone, Default)]
pub struct NonceBook {
    seen: BTreeMap<String, i64>,
}

impl NonceBook {
    /// Takes `nonce`: false when it was taken before and is still remembered.
    pub fn take(&mut self, nonce: &str, expires: i64, now: i64) -> bool {
        self.seen.retain(|_, until| *until >= now);
        if self.seen.contains_key(nonce) {
            return false;
        }
        self.seen
            .insert(nonce.to_string(), expires.saturating_add(SKEW_SECS));
        true
    }

    /// Whether `nonce` was taken and is still remembered.
    pub fn seen(&self, nonce: &str) -> bool {
        self.seen.contains_key(nonce)
    }
}

/// The request the desk holds.
struct Pending {
    ask: Ask,
    nonce: String,
    created: i64,
    expires: i64,
    /// Its expiry on tokio's clock, for [`Desk::wait`].
    deadline: Instant,
    /// The device ids that may answer.
    eligible: Vec<String>,
    summary: String,
}

struct DeskState {
    phones: Vec<PairedPhone>,
    pending: Option<Pending>,
    expired: Option<ExpiredNote>,
    used: NonceBook,
    /// The answer (or why the request was dropped), until [`Desk::wait`] takes it.
    outcome: Option<Result<Verdict, PairError>>,
    connected: Vec<String>,
    problems: Vec<String>,
}

impl DeskState {
    fn expire(&mut self) {
        if let Some(p) = self.pending.take() {
            self.expired = Some(ExpiredNote {
                summary: p.summary,
                expired_at: p.expires,
            });
        }
    }

    fn problem(&mut self, what: String) {
        self.problems.push(what);
        if self.problems.len() > PROBLEMS_KEPT {
            self.problems.remove(0);
        }
    }

    fn name_of(&self, device_id: &str) -> String {
        self.phones
            .iter()
            .find(|p| p.record.device_id == device_id)
            .map(|p| p.record.info.name.clone())
            .unwrap_or_else(|| device_id.to_string())
    }
}

/// The computer's side: the request it holds and the phones that may answer it. Cloning shares
/// it (the serving tasks and the waiting caller hold one each).
#[derive(Clone)]
pub struct Desk {
    state: Arc<Mutex<DeskState>>,
    notify: Arc<tokio::sync::Notify>,
    /// The computer's device id and name, as requests name the requester.
    me: Arc<(String, String)>,
    clock: Arc<dyn Fn() -> i64 + Send + Sync>,
}

impl Desk {
    /// The desk of the computer `device_id` named `name`, answering the paired `phones`.
    pub fn new(device_id: &str, name: &str, phones: Vec<PairedPhone>) -> Desk {
        Desk {
            state: Arc::new(Mutex::new(DeskState {
                phones,
                pending: None,
                expired: None,
                used: NonceBook::default(),
                outcome: None,
                connected: Vec::new(),
                problems: Vec::new(),
            })),
            notify: Arc::new(tokio::sync::Notify::new()),
            me: Arc::new((device_id.to_string(), name.to_string())),
            clock: Arc::new(crate::now),
        }
    }

    /// The same desk on another clock (the tests' clock that jumps).
    #[must_use]
    pub fn with_clock(mut self, clock: Arc<dyn Fn() -> i64 + Send + Sync>) -> Desk {
        self.clock = clock;
        self
    }

    fn lock(&self) -> MutexGuard<'_, DeskState> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn now(&self) -> i64 {
        (self.clock)()
    }

    /// The endpoint ids the approval endpoint lets in: the paired phones'.
    pub fn allowed(&self) -> Vec<EndpointId> {
        self.lock()
            .phones
            .iter()
            .filter_map(|p| crate::transport::id_from_hex(&p.record.endpoint_id))
            .collect()
    }

    /// Posts `ask` for the phones `eligible` (device ids of paired phones), valid for `ttl`
    /// seconds. One request at a time: another one still pending is refused.
    pub fn post(
        &self,
        ask: Ask,
        eligible: Vec<String>,
        ttl: i64,
    ) -> Result<PendingView, PairError> {
        ask.check()?;
        let now = self.now();
        let mut s = self.lock();
        if s.pending.as_ref().is_some_and(|p| now <= p.expires) {
            return Err(PairError::Invalid("a request is waiting already".into()));
        }
        s.expire();
        if eligible.is_empty()
            || eligible
                .iter()
                .any(|e| !s.phones.iter().any(|p| &p.record.device_id == e))
        {
            return Err(PairError::NotEligible);
        }
        let p = Pending {
            summary: ask.summary(),
            ask,
            nonce: hex(&random::<NONCE_LEN>()?),
            created: now,
            expires: now.saturating_add(ttl),
            deadline: deadline_in(ttl),
            eligible,
        };
        let view = PendingView {
            id: p.nonce.clone(),
            summary: p.summary.clone(),
            created: p.created,
            expires: p.expires,
            eligible: p.eligible.iter().map(|e| s.name_of(e)).collect(),
        };
        s.pending = Some(p);
        s.outcome = None;
        s.connected.clear();
        Ok(view)
    }

    /// Drops the pending request; a phone that answers later is told so.
    pub fn cancel(&self) {
        let mut s = self.lock();
        s.expire();
        s.outcome = Some(Err(PairError::RefusedHere));
        drop(s);
        self.notify.notify_one();
    }

    pub fn status(&self) -> DeskStatus {
        let s = self.lock();
        DeskStatus {
            pending: s.pending.as_ref().map(|p| PendingView {
                id: p.nonce.clone(),
                summary: p.summary.clone(),
                created: p.created,
                expires: p.expires,
                eligible: p.eligible.iter().map(|e| s.name_of(e)).collect(),
            }),
            connected: s.connected.clone(),
            problems: s.problems.clone(),
        }
    }

    /// The answer to the pending request: [`PairError::Timeout`] when none came before it
    /// expired (nothing changed; asking again makes a new request), the check that failed when
    /// an answer did not verify, [`PairError::NothingPending`] when nothing was posted.
    pub async fn wait(&self) -> Result<Verdict, PairError> {
        loop {
            let deadline = {
                let mut s = self.lock();
                if let Some(o) = s.outcome.take() {
                    return o;
                }
                match &s.pending {
                    Some(p) => p.deadline,
                    None => return Err(PairError::NothingPending),
                }
            };
            tokio::select! {
                _ = self.notify.notified() => {}
                _ = tokio::time::sleep_until(deadline) => {
                    let mut s = self.lock();
                    if let Some(o) = s.outcome.take() {
                        return o;
                    }
                    s.expire();
                    return Err(PairError::Timeout);
                }
            }
        }
    }

    /// Serves the phones that dial `listener` until it closes, each connection in a task of
    /// its own.
    pub async fn serve(&self, listener: &dyn Listener) {
        while let Some(ch) = listener.accept().await {
            let desk = self.clone();
            tokio::spawn(async move { desk.handle(ch).await });
        }
    }

    /// One phone's connection.
    pub async fn handle(&self, ch: Box<dyn Channel>) {
        let peer = id_hex(&ch.peer());
        if let Err(e) = self.session(ch).await {
            if !matches!(e, PairError::Closed) {
                self.lock()
                    .problem(format!("a connection from {peer}: {e}"));
            }
        }
    }

    async fn session(&self, mut ch: Box<dyn Channel>) -> Result<(), PairError> {
        expect_alpn(ch.as_ref(), ALPN_APPROVE)?;
        let step = Instant::now() + Duration::from_secs(STEP_SECS);
        let (device_id, phone_nonce) =
            match decode::<ApproveFrame>(&recv_by(ch.as_mut(), step).await?)? {
                ApproveFrame::Hello {
                    v,
                    device_id,
                    nonce,
                } if v == VERSION && nonce.len() == NONCE_LEN => (device_id, nonce),
                _ => {
                    return Err(PairError::Protocol(
                        "an approval connection starts with hello".into(),
                    ))
                }
            };
        let phone = self
            .lock()
            .phones
            .iter()
            .find(|p| p.record.device_id == device_id)
            .cloned()
            .ok_or(PairError::NotEligible)?;
        if phone.record.endpoint_id != id_hex(&ch.peer()) {
            return Err(PairError::WrongPeer {
                expected: phone.record.endpoint_id.clone(),
                found: id_hex(&ch.peer()),
            });
        }
        let computer_nonce = random::<NONCE_LEN>()?.to_vec();
        ch.send(&encode(&ApproveFrame::HelloAck {
            nonce: computer_nonce.clone(),
        })?)
        .await?;
        let mut s = Sealed::new(
            ch,
            Sealer::new(
                &phone.pair_key,
                &phone_nonce,
                &computer_nonce,
                Direction::ComputerToPhone,
            )?,
            Sealer::new(
                &phone.pair_key,
                &phone_nonce,
                &computer_nonce,
                Direction::PhoneToComputer,
            )?,
        );
        {
            let mut st = self.lock();
            let name = phone.record.info.name.clone();
            if !st.connected.contains(&name) {
                st.connected.push(name);
            }
        }
        loop {
            match s.recv(deadline_in(IDLE_SECS)).await? {
                ApproveFrame::Fetch => {
                    let offer = self.offer(&device_id);
                    s.send(&offer).await?;
                }
                ApproveFrame::Answer {
                    request_id,
                    verdict,
                    text,
                } => {
                    let (accepted, reason) =
                        match self.take_answer(&phone, &request_id, &verdict, &text) {
                            Ok(()) => (true, String::new()),
                            Err(e) => {
                                let who = phone.record.info.name.clone();
                                self.lock()
                                    .problem(format!("the answer from {who} was not taken: {e}"));
                                (false, e.to_string())
                            }
                        };
                    s.send(&ApproveFrame::Outcome { accepted, reason }).await?;
                    s.ch.close().await;
                    return Ok(());
                }
                _ => return Err(PairError::Protocol("fetch or answer was expected".into())),
            }
        }
    }

    /// What a phone that asks is told: the request, when it may answer it.
    fn offer(&self, device_id: &str) -> ApproveFrame {
        let now = self.now();
        let mut s = self.lock();
        if s.pending.as_ref().is_some_and(|p| now > p.expires) {
            s.expire();
        }
        match &s.pending {
            Some(p) if p.eligible.iter().any(|e| e == device_id) => ApproveFrame::Pending {
                request: self.request_for(p, device_id),
            },
            _ => ApproveFrame::Nothing {
                expired: s.expired.clone(),
            },
        }
    }

    /// The request as the phone `device_id` gets it.
    fn request_for(&self, p: &Pending, device_id: &str) -> Request {
        let (text, previous) = match &p.ask {
            Ask::Activate {
                image,
                approver_set,
            } => {
                let mut fields: Vec<(&str, String)> =
                    image.iter().map(|(k, v)| (k.as_str(), v.clone())).collect();
                fields.extend([
                    ("nonce", p.nonce.clone()),
                    ("created", p.created.to_string()),
                    ("expires", p.expires.to_string()),
                    ("requester", self.me.0.clone()),
                    ("approver", device_id.to_string()),
                    ("approver_set", approver_set.to_string()),
                ]);
                (approval::request_text(&fields), None)
            }
            Ask::Approvers { doc, previous } => (doc.clone(), Some(previous.clone())),
            Ask::Key { key_id } => (
                key_text(
                    key_id, &p.nonce, p.created, p.expires, &self.me.0, device_id,
                ),
                None,
            ),
        };
        Request {
            id: p.nonce.clone(),
            kind: p.ask.kind().to_string(),
            text,
            previous,
            created: p.created,
            expires: p.expires,
            requester: self.me.0.clone(),
            requester_name: self.me.1.clone(),
        }
    }

    /// Takes a phone's answer when it holds; an answer for this request that fails a check
    /// drops the request.
    fn take_answer(
        &self,
        phone: &PairedPhone,
        request_id: &str,
        verdict: &str,
        text: &str,
    ) -> Result<(), PairError> {
        let now = self.now();
        let mut s = self.lock();
        let Some(p) = s.pending.as_ref() else {
            return Err(if s.used.seen(request_id) {
                PairError::Replayed
            } else {
                PairError::NothingPending
            });
        };
        if p.nonce != request_id {
            return Err(if s.used.seen(request_id) {
                PairError::Replayed
            } else {
                PairError::Mismatch("an answer to another request".into())
            });
        }
        if now > p.expires {
            s.expire();
            return Err(PairError::Expired);
        }
        if !p.eligible.iter().any(|e| e == &phone.record.device_id) {
            return Err(PairError::NotEligible);
        }
        let sent = self.request_for(p, &phone.record.device_id);
        let checked = verify_answer(&sent, &p.ask, phone, verdict, text, now);
        let (nonce, expires) = (p.nonce.clone(), p.expires);
        let fresh = s.used.take(&nonce, expires, now);
        s.pending = None;
        let r = match (fresh, checked) {
            (false, _) => Err(PairError::Replayed),
            (true, Ok(v)) => Ok(v),
            (true, Err(e)) => Err(e),
        };
        let answer = r.clone().map(|_| ());
        s.outcome = Some(r);
        drop(s);
        self.notify.notify_one();
        answer
    }
}

/// Checks a phone's answer to the request `sent` (as that phone got it): an approval of every
/// line asked, by a biometric at the strong tier, at a time inside the request's life, signed by
/// the phone's approval key; or a refusal of this request signed by that key.
fn verify_answer(
    sent: &Request,
    ask: &Ask,
    phone: &PairedPhone,
    verdict: &str,
    text: &str,
    now: i64,
) -> Result<Verdict, PairError> {
    let rec = &phone.record;
    let key = &rec.info.approval_public;
    let mismatch = |why: &str| PairError::Mismatch(why.to_string());
    match (verdict, ask) {
        ("approve", Ask::Activate { .. }) => {
            let a = approval::Activation::parse(text).map_err(PairError::Mismatch)?;
            // every line the computer asked for, unchanged; the parse already holds the rest to
            // exactly method, tier and approved_at
            if !a.signed.starts_with(sent.text.as_bytes()) {
                return Err(mismatch("the statement is not the one asked for"));
            }
            let method = Method::parse(a.get("method"))
                .filter(|m| m.is_biometric())
                .ok_or_else(|| mismatch("an image goes live only with a biometric"))?;
            let tier = [Tier::Strong, Tier::Test]
                .into_iter()
                .find(|t| t.as_str() == a.get("tier"))
                .ok_or_else(|| mismatch("an image goes live only at the strong tier"))?;
            if !gate_ok(&sent.kind, &sent.text, method, tier) {
                return Err(mismatch("a stand-in approves images of a test key only"));
            }
            let approved_at: i64 = a
                .get("approved_at")
                .parse()
                .map_err(|_| mismatch("approved_at is not a time"))?;
            if approved_at < sent.created.saturating_sub(SKEW_SECS)
                || approved_at > sent.expires.saturating_add(SKEW_SECS)
            {
                return Err(mismatch("approved outside the request's life"));
            }
            if !approval::verify(key, &a.signed, &a.sig) {
                return Err(PairError::BadSignature);
            }
            Ok(Verdict::Approved {
                device_id: rec.device_id.clone(),
                name: rec.info.name.clone(),
                text: text.to_string(),
                method,
                approved_at,
            })
        }
        ("approve", Ask::Approvers { doc, .. }) => {
            let line = text.strip_suffix('\n').unwrap_or(text);
            let mut p = line.split(' ');
            let (Some("approver"), Some(id), Some(sig), None) =
                (p.next(), p.next(), p.next(), p.next())
            else {
                return Err(mismatch("an approver's signature line was expected"));
            };
            if id != rec.device_id {
                return Err(mismatch("signed in another device's name"));
            }
            if !gate_ok(&sent.kind, &sent.text, rec.info.method, rec.info.tier) {
                return Err(mismatch(
                    "the approver list changes only with a biometric at the strong tier",
                ));
            }
            let der = b64_decode(sig).ok_or_else(|| mismatch("the signature is not base64"))?;
            if !approval::verify(key, &approval::approvers_message(doc), &der) {
                return Err(PairError::BadSignature);
            }
            Ok(Verdict::Approved {
                device_id: rec.device_id.clone(),
                name: rec.info.name.clone(),
                text: approval::approver_sig_line(&rec.device_id, &der),
                method: rec.info.method,
                approved_at: now,
            })
        }
        ("approve", Ask::Key { .. }) => {
            let der = text
                .strip_prefix(sent.text.as_str())
                .and_then(|rest| rest.strip_prefix("sig="))
                .and_then(|rest| rest.strip_suffix('\n'))
                .and_then(b64_decode)
                .ok_or_else(|| mismatch("the statement is not the one asked for"))?;
            if !gate_ok(&sent.kind, &sent.text, rec.info.method, rec.info.tier) {
                return Err(mismatch(
                    "a release key changes only with a biometric at the strong tier",
                ));
            }
            if !approval::verify(key, sent.text.as_bytes(), &der) {
                return Err(PairError::BadSignature);
            }
            Ok(Verdict::Approved {
                device_id: rec.device_id.clone(),
                name: rec.info.name.clone(),
                text: text.to_string(),
                method: rec.info.method,
                approved_at: now,
            })
        }
        ("refuse", _) => {
            let (signed, sig) = approval::split_signature(text)
                .ok_or_else(|| mismatch("a refusal ends with its sig= line"))?;
            let head = format!(
                "{REFUSE_FORMAT}\nrequest={}\ndigest={}\napprover={}\nrefused_at=",
                sent.id,
                hex(&sha256(sent.text.as_bytes())),
                rec.device_id
            );
            let tail_ok = signed
                .strip_prefix(head.as_str())
                .and_then(|t| t.strip_suffix('\n'))
                .is_some_and(|t| t.parse::<i64>().is_ok());
            if !tail_ok {
                return Err(mismatch(
                    "the refusal is not of this request by this device",
                ));
            }
            if !approval::verify(key, signed.as_bytes(), &sig) {
                return Err(PairError::BadSignature);
            }
            Ok(Verdict::Refused {
                device_id: rec.device_id.clone(),
                name: rec.info.name.clone(),
                text: text.to_string(),
            })
        }
        _ => Err(PairError::Protocol(format!("an answer of kind {verdict}"))),
    }
}

/// The unsigned refusal of `req` by the device `device_id` at `now`.
pub fn refusal_text(req: &Request, device_id: &str, now: i64) -> String {
    format!(
        "{REFUSE_FORMAT}\nrequest={}\ndigest={}\napprover={device_id}\nrefused_at={now}\n",
        req.id,
        hex(&sha256(req.text.as_bytes()))
    )
}

/// What the computer said to an answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    pub accepted: bool,
    /// Why it was not taken (empty when it was).
    pub reason: String,
}

/// What a phone found on a computer.
pub enum Fetched {
    /// A request it may answer.
    Asked(Box<Asked>),
    /// Nothing; the last request that expired, if one did.
    Nothing(Option<ExpiredNote>),
}

/// A request the phone fetched, with the connection to answer on.
pub struct Asked {
    pub request: Request,
    /// The request in plain words.
    pub shown: Shown,
    computer: PairedComputer,
    s: Sealed,
}

/// The phone's side: dials `computer` and asks what is pending (`now` renders the time left).
pub async fn fetch(
    dialer: &dyn Dialer,
    computer: &PairedComputer,
    now: i64,
) -> Result<Fetched, PairError> {
    let mut s = greet(dialer, computer).await?;
    let step = Instant::now() + Duration::from_secs(STEP_SECS);
    s.send(&ApproveFrame::Fetch).await?;
    match s.recv(step).await? {
        ApproveFrame::Pending { request } => {
            let shown = render(&request, now);
            Ok(Fetched::Asked(Box::new(Asked {
                request,
                shown,
                computer: computer.clone(),
                s,
            })))
        }
        ApproveFrame::Nothing { expired } => {
            s.ch.close().await;
            Ok(Fetched::Nothing(expired))
        }
        _ => Err(PairError::Protocol(
            "a request or nothing was expected".into(),
        )),
    }
}

/// Dials `computer` for approvals and greets it: the sealed connection.
async fn greet(dialer: &dyn Dialer, computer: &PairedComputer) -> Result<Sealed, PairError> {
    let peer = computer
        .peer()
        .ok_or_else(|| PairError::Invalid("the computer's endpoint id does not read".into()))?;
    let connect_by = Instant::now() + Duration::from_secs(CONNECT_SECS);
    let mut ch = timeout_at(connect_by, dialer.dial(&peer, ALPN_APPROVE))
        .await
        .map_err(|_| PairError::Unreachable("no answer from the computer".into()))??;
    expect_alpn(ch.as_ref(), ALPN_APPROVE)?;
    if ch.peer() != peer.id {
        return Err(PairError::WrongPeer {
            expected: computer.endpoint_id.clone(),
            found: id_hex(&ch.peer()),
        });
    }
    let phone_nonce = random::<NONCE_LEN>()?.to_vec();
    ch.send(&encode(&ApproveFrame::Hello {
        v: VERSION,
        device_id: computer.my_device_id.clone(),
        nonce: phone_nonce.clone(),
    })?)
    .await?;
    let step = Instant::now() + Duration::from_secs(STEP_SECS);
    let computer_nonce = match decode::<ApproveFrame>(&recv_by(ch.as_mut(), step).await?)? {
        ApproveFrame::HelloAck { nonce } if nonce.len() == NONCE_LEN => nonce,
        _ => {
            return Err(PairError::Protocol(
                "the computer did not greet back".into(),
            ))
        }
    };
    Ok(Sealed::new(
        ch,
        Sealer::new(
            &computer.pair_key,
            &phone_nonce,
            &computer_nonce,
            Direction::PhoneToComputer,
        )?,
        Sealer::new(
            &computer.pair_key,
            &phone_nonce,
            &computer_nonce,
            Direction::ComputerToPhone,
        )?,
    ))
}

impl Asked {
    /// A greeted connection with an empty request, for the tests of answers nobody fetched
    /// (a replay).
    #[cfg(test)]
    pub(crate) async fn connect_for_test(
        dialer: &dyn Dialer,
        computer: &PairedComputer,
    ) -> Result<Asked, PairError> {
        let s = greet(dialer, computer).await?;
        let request = Request {
            id: String::new(),
            kind: KIND_ACTIVATE.into(),
            text: String::new(),
            previous: None,
            created: 0,
            expires: 0,
            requester: String::new(),
            requester_name: String::new(),
        };
        Ok(Asked {
            shown: render(&request, 0),
            request,
            computer: computer.clone(),
            s,
        })
    }

    /// Approves: refused by the phone itself after the request expired (by its own clock, with
    /// the tolerated difference), for a statement that does not name this phone and computer,
    /// or for a key whose gate is not a strong biometric. Otherwise the approval key signs
    /// (its biometric prompt shows the request's title) and the computer's outcome comes back.
    pub async fn approve(mut self, key: &dyn DeviceKey, now: i64) -> Result<Outcome, PairError> {
        self.check(now)?;
        let (method, tier) = key.gate();
        if !gate_ok(&self.request.kind, &self.request.text, method, tier) {
            return Err(PairError::Key(
                "an approval needs a biometric at the strong tier".into(),
            ));
        }
        let text = match self.request.kind.as_str() {
            KIND_ACTIVATE => {
                let signed =
                    approval::complete(&self.request.text, method.as_str(), tier.as_str(), now);
                let der = key.sign(signed.as_bytes(), &self.shown.prompt()).await?;
                approval::activation_file(&signed, &der)
            }
            KIND_APPROVERS => {
                let msg = approval::approvers_message(&self.request.text);
                let der = key.sign(&msg, &self.shown.prompt()).await?;
                approval::approver_sig_line(&self.computer.my_device_id, &der)
            }
            KIND_KEY => {
                let der = key
                    .sign(self.request.text.as_bytes(), &self.shown.prompt())
                    .await?;
                format!("{}sig={}\n", self.request.text, b64(&der))
            }
            other => {
                return Err(PairError::Invalid(format!(
                    "this app cannot approve a request of kind {other}"
                )))
            }
        };
        self.answer("approve", text).await
    }

    /// Refuses, signed, so the computer can show that the phone said no.
    pub async fn refuse(mut self, key: &dyn DeviceKey, now: i64) -> Result<Outcome, PairError> {
        let unsigned = refusal_text(&self.request, &self.computer.my_device_id, now);
        let prompt = Prompt {
            title: "Refuse the request".into(),
            text: self.shown.title.clone(),
        };
        let der = key.sign(unsigned.as_bytes(), &prompt).await?;
        let text = format!("{unsigned}sig={}\n", b64(&der));
        self.answer("refuse", text).await
    }

    /// The phone's own checks before it signs anything: the request is alive by the phone's
    /// clock (with the tolerated difference), comes from the computer this connection reached,
    /// and names this phone; an activation has exactly the requester's lines, an approver list
    /// is the one after a list this phone is in.
    fn check(&self, now: i64) -> Result<(), PairError> {
        let r = &self.request;
        let mismatch = |why: &str| PairError::Mismatch(why.to_string());
        if now > r.expires.saturating_add(SKEW_SECS) {
            return Err(PairError::Expired);
        }
        if r.created > now.saturating_add(SKEW_SECS) {
            return Err(PairError::Invalid(
                "a request from the future: the clocks differ".into(),
            ));
        }
        if r.requester != self.computer.device_id {
            return Err(mismatch("the request names another computer"));
        }
        match r.kind.as_str() {
            KIND_ACTIVATE => {
                let mut lines = r.text.lines();
                if lines.next() != Some(approval::ACTIVATE_FORMAT) || !r.text.ends_with('\n') {
                    return Err(mismatch("not an activation statement"));
                }
                let fields: Vec<(&str, &str)> = lines
                    .map(|l| l.split_once('=').unwrap_or((l, "")))
                    .collect();
                let want = approval::request_keys();
                if fields.len() != want.len() || fields.iter().zip(want).any(|((k, _), w)| k != w) {
                    return Err(mismatch("the statement's lines are not the requester's"));
                }
                let get = |key: &str| {
                    fields
                        .iter()
                        .find(|(k, _)| *k == key)
                        .map(|(_, v)| *v)
                        .unwrap_or("")
                };
                if get("nonce") != r.id
                    || get("created") != r.created.to_string()
                    || get("expires") != r.expires.to_string()
                    || get("requester") != r.requester
                {
                    return Err(mismatch("the statement differs from its request"));
                }
                if get("approver") != self.computer.my_device_id {
                    return Err(PairError::NotEligible);
                }
                Ok(())
            }
            KIND_APPROVERS => {
                let next = ApproverSet::parse(&r.text).map_err(PairError::Mismatch)?;
                let prev = ApproverSet::parse(r.previous.as_deref().unwrap_or(""))
                    .map_err(PairError::Mismatch)?;
                if !next.follows(&prev) {
                    return Err(mismatch("the list is not the one after the current list"));
                }
                if !keys_are_their_ids(&next) {
                    return Err(mismatch("the list names a key by the id of another"));
                }
                if !prev
                    .approvers
                    .iter()
                    .any(|a| a.device_id == self.computer.my_device_id)
                {
                    return Err(PairError::NotEligible);
                }
                Ok(())
            }
            KIND_KEY => {
                let key_id = r
                    .text
                    .lines()
                    .find_map(|l| l.strip_prefix("key="))
                    .unwrap_or_default();
                let me = &self.computer.my_device_id;
                if r.text != key_text(key_id, &r.id, r.created, r.expires, &r.requester, me) {
                    return Err(mismatch("the statement differs from its request"));
                }
                Ok(())
            }
            other => Err(PairError::Invalid(format!(
                "this app cannot approve a request of kind {other}"
            ))),
        }
    }

    /// Sends `text` as the answer and reads the computer's outcome (the tests also send
    /// answers a real phone never would).
    pub(crate) async fn answer(
        &mut self,
        verdict: &str,
        text: String,
    ) -> Result<Outcome, PairError> {
        self.s
            .send(&ApproveFrame::Answer {
                request_id: self.request.id.clone(),
                verdict: verdict.to_string(),
                text,
            })
            .await?;
        let step = Instant::now() + Duration::from_secs(STEP_SECS);
        let o = self.s.recv(step).await?;
        self.s.ch.close().await;
        match o {
            ApproveFrame::Outcome { accepted, reason } => Ok(Outcome { accepted, reason }),
            _ => Err(PairError::Protocol("an outcome was expected".into())),
        }
    }
}

/// What a request is about, as facts: a screen says them in the language of its reader.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Subject {
    /// An image goes live.
    Image {
        slug: String,
        version: String,
        arch: String,
        /// The lowest version that may be installed afterwards; empty: none is named.
        floor: String,
        manifest_sha256: String,
        /// The release key that signed the image.
        key_id: String,
        /// Until when it may be installed, seconds since 1970.
        not_after: Option<i64>,
    },
    /// The list of the phones that may approve changes.
    Approvers {
        seq: u64,
        added: Vec<(String, String)>,
        removed: Vec<(String, String)>,
        /// The names of all who may approve afterwards.
        after: Vec<String>,
    },
    /// The computer signs releases with another key.
    ReleaseKey { key_id: String },
    /// Something this version does not know. It can only be refused.
    Unknown { kind: String },
}

/// A request in plain words, for the phone's screen.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Shown {
    /// The same as facts.
    pub subject: Subject,
    /// The computer that asks, by its name.
    pub computer: String,
    pub title: String,
    /// What a person reads first.
    pub lines: Vec<String>,
    /// Every line of what would be signed: nothing is hidden behind the summary.
    pub all: Vec<String>,
    /// Seconds until the request expires (0 when past).
    pub expires_in: i64,
    /// Whether this app can approve it (a request of an unknown kind can only be refused).
    pub approvable: bool,
}

impl Shown {
    /// What the system shows beside its question for the finger or the face: the lines a person reads
    /// first.
    #[must_use]
    pub fn prompt(&self) -> Prompt {
        Prompt {
            title: self.title.clone(),
            text: self.lines.join("\n"),
        }
    }
}

/// `text` with a mark in the place of every character that a person would not see and that could change
/// how the rest reads.
fn seen(text: &str) -> String {
    text.chars()
        .map(|c| {
            if crate::bytes::hides(c) {
                char::REPLACEMENT_CHARACTER
            } else {
                c
            }
        })
        .collect()
}

/// Whether every phone of `list` is named by the id of its own key ([`crate::device::device_id`]). A list that puts
/// another key under a known id would look unchanged to a person, so a phone signs none.
fn keys_are_their_ids(list: &ApproverSet) -> bool {
    list.approvers
        .iter()
        .all(|a| a.device_id == crate::device::device_id(&a.public_key))
}

/// `req` in plain words at `now`. Everything in it was written by somebody else, so characters that hide or
/// reorder text are shown as a mark ([`seen`]).
pub fn render(req: &Request, now: i64) -> Shown {
    let all: Vec<String> = req.text.lines().map(seen).collect();
    let expires_in = req.expires.saturating_sub(now).max(0);
    let computer = seen(&req.requester_name);
    let left = format!("{}:{:02}", expires_in / 60, expires_in % 60);
    let asked = rfc3339(req.created);
    match req.kind.as_str() {
        KIND_ACTIVATE => {
            let get = |k: &str| {
                all.iter()
                    .find_map(|l| l.strip_prefix(k).and_then(|r| r.strip_prefix('=')))
                    .unwrap_or("")
                    .to_string()
            };
            let hash = get("manifest_sha256");
            let groups: Vec<&str> = (0..8).filter_map(|i| hash.get(i * 4..i * 4 + 4)).collect();
            let mut lines = vec![format!(
                "Image {}, version {}, for {} servers",
                get("image_slug"),
                get("version"),
                get("arch")
            )];
            let floor = get("floor");
            if !floor.is_empty() {
                lines.push(format!("Lowest version allowed afterwards: {floor}"));
            }
            lines.push(format!("Manifest {} ...", groups.join(" ")));
            lines.push(format!(
                "Signed with release key {}",
                get("image_sig_key_id")
            ));
            lines.push(format!(
                "Installable until {}",
                get("not_after")
                    .parse::<i64>()
                    .map(rfc3339)
                    .unwrap_or_default()
            ));
            lines.push(format!("Asked at {asked}, expires in {left}"));
            Shown {
                subject: Subject::Image {
                    slug: get("image_slug"),
                    version: get("version"),
                    arch: get("arch"),
                    floor: get("floor"),
                    manifest_sha256: get("manifest_sha256"),
                    key_id: get("image_sig_key_id"),
                    not_after: get("not_after").parse().ok(),
                },
                title: format!("AzCtl on \"{computer}\" asks you to put an image live"),
                computer,
                lines,
                all,
                expires_in,
                approvable: true,
            }
        }
        KIND_APPROVERS => {
            let lists = ApproverSet::parse(&req.text).ok().zip(
                req.previous
                    .as_deref()
                    .and_then(|p| ApproverSet::parse(p).ok()),
            );
            let named = |a: &approval::Approver| (seen(&a.name), seen(&a.device_id));
            let without = |list: &ApproverSet, other: &ApproverSet| -> Vec<(String, String)> {
                let gone = list
                    .approvers
                    .iter()
                    .filter(|a| other.approver(&a.device_id).is_none());
                gone.map(named).collect()
            };
            let mut lines = Vec::new();
            let subject = if let Some((next, prev)) = &lists {
                let (added, removed) = (without(next, prev), without(prev, next));
                let after: Vec<String> = next.approvers.iter().map(|a| seen(&a.name)).collect();
                lines.push(format!("List {} replaces list {}", next.seq, prev.seq));
                lines.extend(added.iter().map(|(name, id)| format!("Adds {name} ({id})")));
                lines.extend(
                    removed
                        .iter()
                        .map(|(name, id)| format!("Removes {name} ({id})")),
                );
                for (now, before) in next
                    .approvers
                    .iter()
                    .filter_map(|a| Some((a, prev.approver(&a.device_id)?)))
                {
                    if now.name != before.name {
                        let (name, id) = named(before);
                        lines.push(format!("{name} ({id}) is called {} now", seen(&now.name)));
                    }
                }
                lines.push(format!("May approve afterwards: {}", after.join(", ")));
                Subject::Approvers {
                    seq: next.seq,
                    added,
                    removed,
                    after,
                }
            } else {
                lines.extend(all.iter().cloned());
                Subject::Unknown {
                    kind: seen(&req.kind),
                }
            };
            lines.push(format!("Asked at {asked}, expires in {left}"));
            Shown {
                subject,
                title: format!("AzCtl on \"{computer}\" asks you to change who may approve images"),
                computer,
                lines,
                all,
                expires_in,
                approvable: lists.is_some_and(|(next, _)| keys_are_their_ids(&next)),
            }
        }
        KIND_KEY => {
            let id = all
                .iter()
                .find_map(|l| l.strip_prefix("key="))
                .unwrap_or("")
                .to_string();
            Shown {
                subject: Subject::ReleaseKey { key_id: id.clone() },
                title: format!(
                    "AzCtl on \"{computer}\" asks you to change the key that signs releases"
                ),
                computer,
                lines: vec![
                    format!("New key {id}"),
                    format!("Asked at {asked}, expires in {left}"),
                ],
                all: all.clone(),
                expires_in,
                approvable: true,
            }
        }
        other => Shown {
            subject: Subject::Unknown { kind: seen(other) },
            title: format!(
                "\"{computer}\" asks you to approve something this app does not know ({})",
                seen(other)
            ),
            computer,
            lines: all.clone(),
            all,
            expires_in,
            approvable: false,
        },
    }
}

#[cfg(test)]
#[path = "approve_test.rs"]
mod approve_test;
