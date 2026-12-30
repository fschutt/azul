//! The keys of the metadata group in the process of the node.
//!
//! [`Keys`] is what the rest of the node sees. It has typed questions only: which key is open, write this credential, write this
//! assertion, do this step for the group's keys. There is no question that gives a key out and none that signs bytes. So the program that
//! holds the keys can become one of its own, and the callers stay as they are.
//!
//! What it does for one credential:
//!
//! ```text
//!  open()        the rows of now ──► is the open key still the active one? ──► its id
//!  credential()  the id again ──► may it still sign by the numbers on this disk? ──► signed
//! ```
//!
//! An example of the second line: key 5 is open, and the entry that revokes it is applied in the same second. The numbers were on the disk
//! before that entry counted, so key 5 signs nothing any more, whoever still asks for it.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use azlin_creds::{AssertionClaims, AssertionIssuer, CredentialIssuer, GrantClaims, Signer};
use azlin_keys::OsEntropy;
use azlin_proto::keys::Seed;
use azlin_proto::placement::ServerId;
use azlin_regbase::{
    AccountId, AnchorSet, KeyEpoch, LeaderTime, MetaGroupId, SignerId, SignerPublic, VoterId,
};
use azlin_registry::keys::{
    identity_command, make_credential_key, open_identity, open_live, plan_rotation, reseal_command,
    try_waiting_key, KeyCmd, KeyError, KeyRows, LiveKey, Pinned, PlanError, RotationPlan,
    RotationRules, StagePlan,
};
use azlin_registry::rows::{KeyKind, VoterSet};
use azlin_registry::{RegistryRead, StoreError};
use futures::future::BoxFuture;

use super::holder::Holder;
use super::identity::Waiting;
use super::others::{NotItsKey, Others};
use super::pins::{Before, NotKept, Pins};
use crate::s3d::map::MapState;
use crate::s3d::meta::registry::issue::{NotSigned, Signs};
use crate::s3d::meta::registry::look::look;
use crate::s3d::meta::StateMachine;

/// The group whose keys this server holds.
pub(super) const GROUP: MetaGroupId = MetaGroupId::FIRST;

/// So many papers one account gets in an hour. Ten thousand devices that all come back in the morning get their credentials and some
/// assertions each (est.).
const PAPERS_IN_AN_HOUR: u32 = 50_000;
/// So many signed heads one account gets in an hour, those of its team log and of all its spaces (est.). A head counts for ten minutes, so
/// the answers of these minutes can have the same one.
const HEADS_IN_AN_HOUR: u32 = 200_000;
/// So many accounts are counted. When there are more, all begin again at zero: the count is a brake and no lock.
const ACCOUNTS_COUNTED: usize = 200_000;

/// What the leader has done for the keys of the group. Each step gives one command for the log.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// The identity key that this server has made comes in, because the newest signed map names it.
    Identity,
    /// The next credential key is made, as the plan says.
    NextKey(StagePlan),
    /// The credential key that waits is tried.
    Try,
    /// A voter that has no copy of a key yet gets one.
    CopyFor(KeyKind, KeyEpoch, VoterId),
}

/// Why a step gave no command.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum NoStep {
    #[error("{0}")]
    Key(KeyError),
    #[error("{0}")]
    Plan(PlanError),
    #[error("{0}")]
    NotKept(#[from] NotKept),
    /// This server has made no identity key, or the newest map names another one.
    #[error("the newest signed map names no identity key that this server has made")]
    NotNamed,
    #[error("{0}")]
    Fault(String),
}

/// For whom something is signed. Each account has so many papers and so many heads in an hour.
pub(super) enum For {
    Paper(AccountId),
    Head(AccountId),
    /// The time, which many devices get in one document.
    Everybody,
}

/// An open credential key, and everything that decided that it may be open.
pub(super) struct Opened {
    pub(super) key: LiveKey,
    pub(super) id: SignerId,
    by: Basis,
}

/// What [`open_live`] looks at. While none of it changes, its answer does not either.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Basis {
    pins: Pinned,
    rows: KeyRows,
    voters: VoterSet,
    anchors: AnchorSet,
}

/// How many papers each account got in this hour.
struct Papers {
    most: u32,
    since: Instant,
    of: HashMap<AccountId, u32>,
}

impl Papers {
    fn new(most: u32) -> Papers {
        Papers {
            most,
            since: Instant::now(),
            of: HashMap::new(),
        }
    }

    fn one_more(&mut self, account: AccountId, now: Instant) -> Result<(), NotSigned> {
        let hour_is_over =
            now.saturating_duration_since(self.since) >= Duration::from_secs(60 * 60);
        let is_full = self.of.len() >= ACCOUNTS_COUNTED && !self.of.contains_key(&account);
        if hour_is_over || is_full {
            self.of.clear();
            self.since = now;
        }
        let papers = self.of.entry(account).or_insert(0);
        if *papers >= self.most {
            return Err(NotSigned::TooMany);
        }
        *papers = papers.saturating_add(1);
        Ok(())
    }
}

/// The keys of the group on this server.
#[derive(Clone)]
pub struct Keys {
    held: Arc<Held>,
    sm: StateMachine,
}

/// Everything that knows a key.
struct Held {
    holder: Holder,
    pins: Arc<Pins>,
    maps: Arc<MapState>,
    identity: Waiting,
    opened: Mutex<Option<Arc<Opened>>>,
    papers: Mutex<Papers>,
    heads: Mutex<Papers>,
}

impl Keys {
    /// `pins` were opened before the first map was read ([`Pins::open`]). `home` is the folder of the node's state.
    pub fn new(
        seed: &Seed,
        me: ServerId,
        home: &Path,
        pins: Arc<Pins>,
        maps: Arc<MapState>,
        sm: StateMachine,
    ) -> Keys {
        let holder = Holder::new(seed, me, Others::open(home), maps.clone());
        let identity = Waiting::open(home, holder.key(), me);
        let held = Held {
            holder,
            pins,
            maps,
            identity,
            opened: Mutex::new(None),
            papers: Mutex::new(Papers::new(PAPERS_IN_AN_HOUR)),
            heads: Mutex::new(Papers::new(HEADS_IN_AN_HOUR)),
        };
        Keys {
            held: Arc::new(held),
            sm,
        }
    }

    /// What the leader has to do for the keys of the group at `now`. [`Keys::step`] does the parts of it that need a key.
    ///
    /// # Errors
    /// This server has no numbers, or the registry has not taken the newest map yet. Then it makes no key.
    pub async fn plan(
        &self,
        now: LeaderTime,
        rules: RotationRules,
    ) -> Result<RotationPlan, NoStep> {
        self.with_rows(move |held, view| {
            let rows = KeyRows::read(&view, GROUP)?;
            held.identity.is_in(&rows);
            let pins = match held.pinned(&rows) {
                Ok(pins) => pins,
                Err(why) => return Ok(Err(why)),
            };
            match plan_rotation(&view, GROUP, now, &rules, &pins) {
                Ok(plan) => Ok(Ok(plan)),
                Err(PlanError::Store(why)) => Err(why),
                Err(why @ (PlanError::Pin(_) | PlanError::Anchors(_) | PlanError::Time)) => {
                    Ok(Err(NoStep::Plan(why)))
                }
            }
        })
        .await
    }

    /// One step, and the command that the leader logs.
    ///
    /// # Errors
    /// Nothing was made. The leader asks for a plan again at its next look.
    pub async fn step(&self, step: Step, now: LeaderTime) -> Result<KeyCmd, NoStep> {
        self.with_rows(move |held, view| match held.step(step, view, now) {
            Ok(cmd) => Ok(Ok(cmd)),
            Err(NoStep::Key(KeyError::Store(why)) | NoStep::Plan(PlanError::Store(why))) => {
                Err(why)
            }
            Err(why) => Ok(Err(why)),
        })
        .await
    }

    /// The public half of a new identity key for the operator, who signs a map that names it. It is the same one until it is in the
    /// registry.
    ///
    /// # Errors
    /// No key could be made or written down.
    pub async fn identity_to_name(&self) -> Result<SignerPublic, NoStep> {
        let held = self.held.clone();
        let made = tokio::task::spawn_blocking(move || held.identity.public());
        let made = made.await.map_err(|why| NoStep::Fault(why.to_string()))?;
        made.map_err(NoStep::Fault)
    }

    /// The public half of this server's box key, which another voter asks for before it seals a key of the group to this one.
    pub fn box_key(&self) -> String {
        self.held.holder.key().public_b64()
    }

    /// The other voters to which nothing can be sealed before they have shown their box key.
    ///
    /// # Errors
    /// The database does not answer.
    pub async fn to_ask(&self) -> Result<Vec<ServerId>, NoStep> {
        self.with_rows(|held, view| Ok(Ok(held.holder.to_ask(view.voters()?.as_slice()))))
            .await
    }

    /// Keeps the box key that `server` has shown, when it is the one that the newest signed map names.
    ///
    /// # Errors
    /// It is not.
    pub async fn showed(&self, server: ServerId, key: String) -> Result<(), NotItsKey> {
        let held = self.held.clone();
        // it writes a file
        let kept = tokio::task::spawn_blocking(move || held.holder.showed(server, &key));
        kept.await.unwrap_or(Err(NotItsKey::NotKept))
    }

    /// Runs `ask` with rows of one state of the database, on a thread that may wait for a disk.
    async fn with_rows<T: Send + 'static>(
        &self,
        ask: impl FnOnce(&Held, &dyn RegistryRead) -> Result<Result<T, NoStep>, StoreError>
            + Send
            + 'static,
    ) -> Result<T, NoStep> {
        let held = self.held.clone();
        let asked = look(&self.sm, move |view| ask(&held, view)).await;
        asked.map_err(|why| NoStep::Fault(why.to_string()))?
    }

    /// The key that is active in the rows of now.
    pub(super) async fn active(&self) -> Result<Arc<Opened>, NotSigned> {
        let held = self.held.clone();
        let asked = look(&self.sm, move |view| held.active(view)).await;
        asked.map_err(|why| NotSigned::Fault(why.to_string()))?
    }

    /// Has something signed on a thread of its own: two signatures of suite 3 take some milliseconds.
    pub(super) async fn sign<T: Send + 'static>(
        &self,
        key: SignerId,
        whom: For,
        write: impl FnOnce(&Opened) -> Result<T, String> + Send + 'static,
    ) -> Result<T, NotSigned> {
        let opened = self.held.still(key)?;
        self.held.count(whom)?;
        let written = tokio::task::spawn_blocking(move || write(&opened));
        let written = written.await.map_err(|why| why.to_string()).flatten();
        written.map_err(NotSigned::Fault)
    }
}

impl Held {
    fn count(&self, whom: For) -> Result<(), NotSigned> {
        let (papers, account) = match whom {
            For::Paper(account) => (&self.papers, account),
            For::Head(account) => (&self.heads, account),
            For::Everybody => return Ok(()),
        };
        let mut papers = papers.lock().unwrap_or_else(PoisonError::into_inner);
        papers.one_more(account, Instant::now())
    }

    /// The numbers of the keys after a look at the newest map and at `rows`, both on the disk already.
    fn pinned(&self, rows: &KeyRows) -> Result<Pinned, NoStep> {
        if let Some(current) = self.maps.current() {
            let mark = current.memory.mark();
            let mark = mark.map_err(|why| NoStep::Fault(why.to_string()))?;
            self.pins.seen_map(&current.map, mark)?;
        }
        Ok(self.pins.looked_at(rows)?)
    }

    fn active(
        &self,
        view: &dyn RegistryRead,
    ) -> Result<Result<Arc<Opened>, NotSigned>, StoreError> {
        let rows = KeyRows::read(&view, GROUP)?;
        let pins = match self.pinned(&rows) {
            Ok(pins) => pins,
            Err(why) => return Ok(Err(NotSigned::Fault(why.to_string()))),
        };
        let by = Basis {
            pins,
            rows,
            voters: view.voters()?,
            anchors: view.anchors()?,
        };
        let mut opened = self.opened.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(open) = &*opened {
            if open.by == by {
                return Ok(Ok(open.clone()));
            }
        }
        // whatever comes now, the old one is no longer open
        *opened = None;
        match open_live(&view, &self.holder, GROUP, &by.pins) {
            Ok(key) => {
                let id = key.signer().public().id();
                let open = Arc::new(Opened { key, id, by });
                *opened = Some(open.clone());
                Ok(Ok(open))
            }
            Err(KeyError::Store(why)) => Err(why),
            Err(why) => Ok(Err(not_signed(&why))),
        }
    }

    /// The open key, when it is `key` and may still sign by the numbers of this server.
    fn still(&self, key: SignerId) -> Result<Arc<Opened>, NotSigned> {
        let mut opened = self.opened.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(open) = &*opened else {
            return Err(NotSigned::NoKey);
        };
        if open.id != key {
            return Err(NotSigned::AnotherKey);
        }
        let may_sign = match self.pins.now() {
            Pinned::Known(pins) => pins.pin(KeyKind::Credential).may_sign(open.key.epoch()),
            Pinned::Missing => false,
        };
        if !may_sign {
            *opened = None;
            return Err(NotSigned::AnotherKey);
        }
        Ok(open.clone())
    }

    fn step(&self, step: Step, view: &dyn RegistryRead, now: LeaderTime) -> Result<KeyCmd, NoStep> {
        let ent = &mut OsEntropy;
        let rows = KeyRows::read(&view, GROUP).map_err(KeyError::from)?;
        let pins = self.pinned(&rows)?;
        let made = match step {
            Step::Identity => return self.identity_step(view, &rows, &pins),
            Step::NextKey(plan) => open_identity(&view, &self.holder, GROUP, &pins)
                .and_then(|id| make_credential_key(&view, &self.holder, &id, GROUP, &plan, ent)),
            Step::Try => try_waiting_key(&view, &self.holder, GROUP, &pins, now, ent),
            Step::CopyFor(kind, epoch, to) => {
                reseal_command(&view, &self.holder, GROUP, (kind, epoch, to), &pins, ent)
            }
        };
        made.map_err(NoStep::Key)
    }

    fn identity_step(
        &self,
        view: &dyn RegistryRead,
        rows: &KeyRows,
        pins: &Pinned,
    ) -> Result<KeyCmd, NoStep> {
        let key = self.identity.key().map_err(NoStep::Fault)?;
        let current = self.maps.current().ok_or(NoStep::NotNamed)?;
        let key = key.ok_or(NoStep::NotNamed)?;
        let id = key.public().id();
        let mut names = current.map.groups.iter();
        if !names.any(|named| {
            named.group == GROUP.get() && named.key.signer_id().bytes() == id.as_bytes()
        }) {
            return Err(NoStep::NotNamed);
        }
        let pins = pins.of_group(GROUP).map_err(KeyError::from);
        let seen = pins.map_err(NoStep::Key)?.pin(KeyKind::Identity);
        let epoch = rows.next_epoch(KeyKind::Identity, seen);
        let epoch = epoch.ok_or_else(|| {
            NoStep::Fault("the numbers of this server and of the registry lie too far apart".into())
        })?;
        identity_command(&view, &self.holder, GROUP, epoch, key, seen, &mut OsEntropy)
            .map_err(NoStep::Key)
    }
}

impl From<KeyError> for NoStep {
    fn from(why: KeyError) -> NoStep {
        NoStep::Key(why)
    }
}

/// Which of the reasons mean that this server has no key to sign with, and which are a fault that somebody has to see.
fn not_signed(why: &KeyError) -> NotSigned {
    match why {
        KeyError::NotAVoter | KeyError::NoVoters | KeyError::NoKey(_) | KeyError::NoCopy { .. } => {
            NotSigned::NoKey
        }
        KeyError::Store(_)
        | KeyError::Pin(_)
        | KeyError::Anchors(_)
        | KeyError::OlderThanSeen { .. }
        | KeyError::Holder(_)
        | KeyError::AnotherKey { .. }
        | KeyError::Fault(_)
        | KeyError::Certificate(_)
        | KeyError::Probe(_) => NotSigned::Fault(why.to_string()),
    }
}

impl Signs for Keys {
    fn open(&self) -> BoxFuture<'_, Result<SignerId, NotSigned>> {
        Box::pin(async { Ok(self.active().await?.id) })
    }

    fn credential(
        &self,
        key: SignerId,
        facts: GrantClaims,
    ) -> BoxFuture<'_, Result<Vec<u8>, NotSigned>> {
        Box::pin(self.sign(key, For::Paper(facts.account), move |open| {
            let ent = &mut OsEntropy;
            let (at, cert) = (facts.issued_at, open.key.certificate().clone());
            let issuer = CredentialIssuer::new(open.key.signer(), cert, &open.by.anchors, at, ent);
            let issuer = issuer.map_err(|why| why.to_string())?;
            let paper = issuer.issue(facts, ent).map_err(|why| why.to_string())?;
            paper.encode().map_err(|why| why.to_string())
        }))
    }

    fn assertion(
        &self,
        key: SignerId,
        facts: AssertionClaims,
    ) -> BoxFuture<'_, Result<Vec<u8>, NotSigned>> {
        Box::pin(self.sign(key, For::Paper(facts.account), move |open| {
            let ent = &mut OsEntropy;
            let (at, cert) = (facts.issued, open.key.certificate().clone());
            let issuer = AssertionIssuer::new(open.key.signer(), cert, &open.by.anchors, at, ent);
            let issuer = issuer.map_err(|why| why.to_string())?;
            let paper = issuer.issue(facts, ent).map_err(|why| why.to_string())?;
            paper.encode().map_err(|why| why.to_string())
        }))
    }
}

#[cfg(test)]
#[path = "here_test.rs"]
mod tests;
