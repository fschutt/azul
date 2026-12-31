//! What the secret keys of a server are used for, and what is checked before that.
//!
//! [`Keeper`] is the one place of the storage that has the seed of the server. On a server it lives in a program of its own
//! ([`super::program`]), which has no network and a user of its own. The store asks it over a line ([`super::way`]), and each question names one
//! purpose ([`super::words`]).
//!
//! It does not trust the store. An example: somebody has taken the store over and asks for a credential. The keeper gives it one, because
//! that is what the store is there for. But the credential ends within hours, the count of the account ends it earlier, a key that the
//! operator has ended signs nothing any more, and the key itself never leaves.
//!
//! What it knows itself, and takes from nobody: the time ([`super::clock`]), the numbers of the keys ([`super::pins`]), and the maps that the
//! operator has signed. What it is told: the rows of the database. They count only as far as the numbers and the map allow it.
//!
//! Rows raise the numbers, and the numbers never fall. So a store that was taken over can say "key 6 was revoked", and this server signs nothing
//! with key 6 from then on, also after the store is a good one again. That stops this server alone and lets nobody in.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use azlin_chain::{Document, Signed};
use azlin_creds::{
    sign_ends, sign_space_head, sign_team_head, sign_time, AssertionIssuer, CredentialIssuer,
    DocumentError, GrantClaims, Holder as PaperFor, Signer,
};
use azlin_keys::{Entropy, OsEntropy};
use azlin_mesh::me::{Keys as _, Wanted};
use azlin_mesh::proof::Part;
use azlin_mesh::{Id, NetworkKind, SigningKeys};
use azlin_proto::hrana::jwt_exp;
use azlin_proto::keys::Seed;
use azlin_proto::placement::mark::Beside;
use azlin_proto::placement::sign::key_trust;
use azlin_proto::placement::ServerId;
use azlin_regbase::{KeyFault, LeaderTime, SignerId, SignerPublic};
use azlin_registry::keys::{
    identity_command, make_credential_key, open_identity, open_live, plan_rotation, reseal_command,
    try_waiting_key, KeyCmd, KeyError, KeyRows, LiveKey, Pinned,
};
use azlin_registry::rows::KeyKind;
use azlin_registry::session::MAX_CREDENTIAL_TTL;
use azlin_registry::MemRegistry;
use azlin_wire::ids::NodeId;
use azlin_wire::verbs::PackReceipt;

use super::boxes::OpensBoxes;
use super::clock::OwnClock;
use super::counts::{Counts, For, TooMany};
use super::form::InBytes;
use super::holder::Holder;
use super::identity::Waiting;
use super::others::Others;
use super::pins::{Before, NotKept, Pins};
use super::words::{
    AskNumbers, AskPublic, Begin, By, CatchUp, First, IdentityToName, LinkEnd, NoStep, Numbers,
    OpenBlockKey, OpenDatabases, OpenKey, OpenToken, ProveLink, PublicKeys, Raise, Rows, Says,
    Showed, SignAssertion, SignCredential, SignLogEnds, SignReceipt, SignSpaceHead, SignTeamHead,
    SignTheTime, Signature, Step, TakeMap, TakeStep, Token, WhoIsUnknown,
};
use super::{GROUP, RULES};
use crate::s3d::cluster::net::NETWORK;
use crate::s3d::map::{MapState, Offered};
use crate::s3d::meta::registry::issue::NotSigned;
use crate::s3d::node_rows::places::Change;
use crate::s3d::stored::ReceiptKey;

/// Everything that knows a secret key of this server.
pub struct Keeper {
    me: ServerId,
    seed: Seed,
    /// The folders in which the numbers of the keys lie.
    places: Vec<PathBuf>,
    /// Empty until somebody has said whether this server took part before ([`Begin`]).
    pins: OnceLock<Arc<Pins>>,
    holder: Holder,
    maps: Arc<MapState>,
    identity: Waiting,
    clock: OwnClock,
    opened: Mutex<Option<Arc<Opened>>>,
    counts: Counts,
    links: Arc<SigningKeys>,
    receipts: Result<ReceiptKey, KeyFault>,
}

/// An open credential key, and everything that decided that it may be open.
struct Opened {
    key: LiveKey,
    id: SignerId,
    by: Basis,
}

/// What [`open_live`] looks at. While none of it changes, its answer does not either.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Basis {
    pins: Pinned,
    rows: Rows,
}

/// The rows of a question, and the numbers after a look at them.
struct Looked {
    view: MemRegistry,
    rows: KeyRows,
    pins: Pinned,
}

/// Why a question gets no answer now.
enum Halt<E> {
    /// The keeper has to hear something else first.
    First(First),
    Why(E),
}

impl<E> Halt<E> {
    fn map<F>(self, why: impl FnOnce(E) -> F) -> Halt<F> {
        match self {
            Halt::First(first) => Halt::First(first),
            Halt::Why(e) => Halt::Why(why(e)),
        }
    }
}

impl<E> From<First> for Halt<E> {
    fn from(first: First) -> Halt<E> {
        Halt::First(first)
    }
}

/// The two kinds of "no" apart: what has to come first, and the answer that nothing is done.
fn apart<T, E>(done: Result<T, Halt<E>>) -> Result<Result<T, E>, First> {
    match done {
        Ok(value) => Ok(Ok(value)),
        Err(Halt::Why(why)) => Ok(Err(why)),
        Err(Halt::First(first)) => Err(first),
    }
}

fn text(why: impl std::fmt::Display) -> String {
    why.to_string()
}

impl Keeper {
    /// `home` is the folder with the files of the keeper, `places` are the ones for the numbers of the keys. `maps` has checked the
    /// signature of each map that it gives.
    #[must_use]
    pub fn new(
        seed: Seed,
        me: ServerId,
        home: &Path,
        places: Vec<PathBuf>,
        maps: Arc<MapState>,
        clock: OwnClock,
    ) -> Keeper {
        let holder = Holder::new(&seed, me, Others::open(home), maps.clone());
        Keeper {
            me,
            places,
            pins: OnceLock::new(),
            identity: Waiting::open(home, holder.key(), me),
            holder,
            maps,
            clock,
            opened: Mutex::new(None),
            counts: Counts::new(),
            links: Arc::new(seed.mesh_keys()),
            receipts: ReceiptKey::of(&seed),
            seed,
        }
    }

    /// The same with numbers that are open already.
    #[cfg(test)]
    pub(crate) fn with_pins(self, pins: Arc<Pins>) -> Keeper {
        assert!(self.pins.set(pins).is_ok());
        self
    }

    /// What proves to another server and to a client which server this is.
    #[must_use]
    pub fn links(&self) -> &Arc<SigningKeys> {
        &self.links
    }

    #[must_use]
    pub fn public(&self) -> PublicKeys {
        PublicKeys {
            sealed_to: self.holder.key().public(),
            links: self.links.verify_keys(),
        }
    }

    /// Opens the numbers of the keys, if they are not open yet. A server that has a map took part before, whatever `said` is.
    pub fn begin(&self, said: Before) {
        let before = match (said, self.maps.memory()) {
            (Before::New, None) => Before::New,
            (Before::New, Some(_)) | (Before::Known, _) => Before::Known,
        };
        self.pins
            .get_or_init(|| Arc::new(Pins::open(&self.places, self.seed.clone(), self.me, before)));
    }

    /// Counts one signature more, for a test that wants to see the end of them.
    #[cfg(test)]
    pub(super) fn one_more(&self, whom: For) -> Result<(), TooMany> {
        self.counts.one_more(whom)
    }

    fn pins(&self) -> Result<&Pins, First> {
        self.pins.get().map(|pins| &**pins).ok_or(First::Begin)
    }

    /// Whether the keeper has seen the map by which somebody asks. Example: the store has taken map 8, which removes server 3, and the
    /// keeper still has map 7. A key sealed by map 7 would have a copy for server 3.
    fn has_seen(&self, by: &By) -> Result<(), First> {
        let Some(theirs) = &by.map else {
            return Ok(());
        };
        let own = self.maps.current();
        let own = own.and_then(|current| current.memory.mark().ok());
        let own = own.ok_or(First::Map)?;
        match theirs.beside(&own) {
            Beside::Same | Beside::Older => Ok(()),
            Beside::Newer => Err(First::Map),
            Beside::AnotherWithThisNumber => match self.maps.dispute() {
                Some(_) => Ok(()),
                None => Err(First::Map),
            },
        }
    }

    /// The numbers of the keys after a look at the newest map and at the rows of `by`, both on the disk already.
    fn looked(&self, by: &By) -> Result<Looked, Halt<String>> {
        let pins = self.pins()?;
        self.has_seen(by)?;
        let why = |why: &dyn std::fmt::Display| Halt::Why(why.to_string());
        let view = by.rows.view().map_err(|e| why(&e))?;
        let rows = KeyRows::read(&view, GROUP).map_err(|e| why(&e))?;
        if let Some(current) = self.maps.current() {
            let mark = current.memory.mark().map_err(|e| why(&e))?;
            pins.seen_map(&current.map, mark).map_err(|e| why(&e))?;
        }
        let pins = pins.looked_at(&rows).map_err(|e| why(&e))?;
        Ok(Looked { view, rows, pins })
    }

    /// Whether the map in use is the newest one that this server has ever used, by the numbers on the disk. A folder that came out of a
    /// backup has an older map, and by that one a key would be sealed to a server that is out since then.
    fn has_newest(&self, pins: &Pinned) -> Result<(), First> {
        let Pinned::Known(pins) = pins else {
            return Ok(());
        };
        let own = self.maps.current();
        let own = own.and_then(|current| current.memory.mark().ok());
        let own = own.ok_or(First::Map)?;
        match pins.map().beside(&own) {
            Beside::Newer => Err(First::Map),
            Beside::Same | Beside::Older | Beside::AnotherWithThisNumber => Ok(()),
        }
    }

    /// The key that is active in the rows of `by`.
    fn open(&self, by: By) -> Result<SignerId, Halt<NotSigned>> {
        let looked = self.looked(&by);
        let Looked { view, pins, .. } = looked.map_err(|halt| halt.map(NotSigned::Fault))?;
        let by = Basis {
            pins,
            rows: by.rows,
        };
        let mut opened = self.opened.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(open) = &*opened {
            if open.by == by {
                return Ok(open.id);
            }
        }
        // whatever comes now, the old one is no longer open
        *opened = None;
        let key = open_live(&view, &self.holder, GROUP, &by.pins);
        let key = key.map_err(|why| Halt::Why(not_signed(&why)))?;
        let id = key.signer().public().id();
        *opened = Some(Arc::new(Opened { key, id, by }));
        Ok(id)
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
        let may_sign = match self.pins.get().map(|pins| pins.now()) {
            Some(Pinned::Known(pins)) => pins.pin(KeyKind::Credential).may_sign(open.key.epoch()),
            Some(Pinned::Missing) | None => false,
        };
        if !may_sign {
            *opened = None;
            return Err(NotSigned::AnotherKey);
        }
        Ok(open.clone())
    }

    /// Signs something that has the time `at` in it.
    fn sign<T>(
        &self,
        key: SignerId,
        whom: For,
        at: LeaderTime,
        write: impl FnOnce(&Opened) -> Result<T, String>,
    ) -> Result<T, NotSigned> {
        self.clock.agrees(at)?;
        let opened = self.still(key)?;
        let counted = self.counts.one_more(whom);
        counted.map_err(|TooMany| NotSigned::TooMany)?;
        write(&opened).map_err(NotSigned::Fault)
    }

    /// Signs one of the documents of the group. The store has the document and puts the signature to it.
    fn document<T: Document>(
        &self,
        key: SignerId,
        whom: For,
        at: LeaderTime,
        sign: impl FnOnce(&dyn Signer, &mut dyn Entropy) -> Result<Signed<T>, DocumentError>,
    ) -> Result<Signature, NotSigned> {
        self.sign(key, whom, at, |open| {
            let signed = sign(open.key.signer(), &mut OsEntropy).map_err(text)?;
            Ok(Signature {
                signer: signed.signer(),
                signatures: signed.signatures().to_vec(),
            })
        })
    }

    fn step(&self, asked: TakeStep) -> Result<KeyCmd, Halt<NoStep>> {
        let TakeStep { step, now, by } = asked;
        self.clock
            .agrees(now)
            .map_err(|why| Halt::Why(NoStep::AnotherTime(why)))?;
        let looked = self.looked(&by);
        let Looked { view, rows, pins } = looked.map_err(|halt| halt.map(NoStep::Fault))?;
        self.has_newest(&pins)?;
        let ent = &mut OsEntropy;
        let holder = &self.holder.under(by.disputed);
        let made = match step {
            Step::Identity => {
                let made = self.identity_step(&view, &rows, &pins, by.disputed);
                return made.map_err(Halt::Why);
            }
            Step::NextKey => {
                let plan = plan_rotation(&view, GROUP, now, &RULES, &pins);
                let plan = plan.map_err(|why| Halt::Why(NoStep::fault(why)))?;
                let next = plan.stage.ok_or(Halt::Why(NoStep::NotDue))?;
                open_identity(&view, holder, GROUP, &pins).and_then(|identity| {
                    make_credential_key(&view, holder, &identity, GROUP, &next, ent)
                })
            }
            Step::Try => try_waiting_key(&view, holder, GROUP, &pins, now, ent),
            Step::CopyFor(kind, epoch, to) => {
                reseal_command(&view, holder, GROUP, (kind, epoch, to), &pins, ent)
            }
        };
        made.map_err(|why| Halt::Why(NoStep::fault(why)))
    }

    fn identity_step(
        &self,
        view: &MemRegistry,
        rows: &KeyRows,
        pins: &Pinned,
        disputed: super::words::Disputed,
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
        let pins = pins.of_group(GROUP).map_err(NoStep::fault)?;
        let seen = pins.pin(KeyKind::Identity);
        let epoch = rows.next_epoch(KeyKind::Identity, seen);
        let epoch = epoch.ok_or_else(|| {
            NoStep::fault("the numbers of this server and of the registry lie too far apart")
        })?;
        let holder = self.holder.under(disputed);
        let ent = &mut OsEntropy;
        identity_command(view, &holder, GROUP, epoch, key, seen, ent).map_err(NoStep::fault)
    }

    /// The tokens in a list that the operator has signed for this server. The root key and the cluster are those of node.toml, which init
    /// has given to this program too.
    fn databases(&self, asked: OpenDatabases) -> Result<Change, String> {
        let OpenDatabases { keys, list, first } = asked;
        let issuer = self.maps.starts_from();
        let issuer = issuer.ok_or("this server knows no root key")?;
        let trust = key_trust(Some(&issuer), &[], &keys);
        let list = list.check_kept(&trust).map_err(text)?;
        let key = self.holder.key();
        let opened = Change::open(self.me, &list, keys, first, |bound, envelope| {
            key.open_strong(bound, envelope)
        });
        opened.map_err(text)
    }

    fn receipt(&self, asked: SignReceipt) -> Result<PackReceipt, String> {
        let SignReceipt { text: says } = asked;
        let id = Id::of(&self.links.verify_keys());
        if says.node != NodeId::from_bytes(*id.bytes()) {
            return Err("it speaks for another server".into());
        }
        self.clock.agrees(says.time).map_err(text)?;
        let key = self.receipts.as_ref().map_err(text)?;
        key.sign(says).map_err(text)
    }
}

/// The end of a credential with these facts.
///
/// The rows say how long it lives, for example one hour when the account is banned. That is counted from the stamp, which lies near the
/// clock of this server, and never for longer than any credential lives. So an end next week that somebody writes into the facts gives a
/// credential of today.
fn end_of(facts: &GrantClaims) -> Option<LeaderTime> {
    let lives = facts.expires_at.elapsed_since(facts.issued_at)?;
    facts.issued_at.checked_add(lives.min(MAX_CREDENTIAL_TTL))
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

// ---- the answers -----------------------------------------------------------------------------------------------------------------

impl Says<Begin> for Keeper {
    fn says(&self, asked: Begin) -> Result<(), First> {
        self.begin(asked.before);
        Ok(())
    }
}

impl Says<TakeMap> for Keeper {
    fn says(&self, asked: TakeMap) -> Result<Result<(), String>, First> {
        let now = match self.clock.now() {
            Ok(now) => i64::try_from(now).unwrap_or(i64::MAX),
            Err(why) => return Ok(Err(text(why))),
        };
        let offered = self.maps.offered(&asked.keys, &asked.row, now);
        Ok(match offered {
            // an older one: this program has a newer map than the store, and goes by that
            Offered::Same | Offered::Took(_) | Offered::Older => Ok(()),
            Offered::Refused(why) => Err(format!("the map does not count here: {why}")),
            Offered::NotWritten => Err("the map could not be written to the disk".into()),
        })
    }
}

impl Says<Raise> for Keeper {
    fn says(&self, asked: Raise) -> Result<Result<(), NotKept>, First> {
        let pins = self.pins()?;
        let rows = super::words::view_of(&asked.keys);
        let rows = rows.and_then(|view| KeyRows::read(&view, GROUP));
        Ok(match rows {
            Ok(rows) => pins.looked_at(&rows).map(drop),
            Err(why) => Err(NotKept::because(why)),
        })
    }
}

impl Says<AskNumbers> for Keeper {
    fn says(&self, asked: AskNumbers) -> Result<Result<Numbers, String>, First> {
        apart(self.looked(&asked.by).map(|looked| {
            self.identity.is_in(&looked.rows);
            looked.pins.into()
        }))
    }
}

impl Says<CatchUp> for Keeper {
    fn says(&self, _: CatchUp) -> Result<(), First> {
        self.pins()?.catch_up();
        Ok(())
    }
}

impl Says<TakeStep> for Keeper {
    fn says(&self, asked: TakeStep) -> Result<Result<InBytes<KeyCmd>, NoStep>, First> {
        apart(self.step(asked).map(InBytes))
    }
}

impl Says<OpenKey> for Keeper {
    fn says(&self, asked: OpenKey) -> Result<Result<InBytes<SignerId>, NotSigned>, First> {
        apart(self.open(asked.by).map(InBytes))
    }
}

impl Says<SignCredential> for Keeper {
    fn says(&self, asked: SignCredential) -> Result<Result<InBytes<Vec<u8>>, NotSigned>, First> {
        let SignCredential { key, facts } = asked;
        let whom = match &facts.holder {
            PaperFor::Key(_) => For::Paper(facts.account),
            PaperFor::WhoeverHasIt => For::Visit(facts.account),
        };
        let at = facts.issued_at;
        let paper = self.sign(key, whom, at, |open| {
            let expires_at = end_of(&facts).ok_or("a credential that ends before it begins")?;
            let facts = GrantClaims {
                expires_at,
                ..facts
            };
            let ent = &mut OsEntropy;
            let cert = open.key.certificate().clone();
            let anchors = &open.by.rows.anchors;
            let issuer = CredentialIssuer::new(open.key.signer(), cert, anchors, at, ent);
            let paper = issuer.map_err(text)?.issue(facts, ent).map_err(text)?;
            paper.encode().map_err(text)
        });
        Ok(paper.map(InBytes))
    }
}

impl Says<SignAssertion> for Keeper {
    fn says(&self, asked: SignAssertion) -> Result<Result<InBytes<Vec<u8>>, NotSigned>, First> {
        let SignAssertion { key, facts } = asked;
        let (whom, at) = (For::Paper(facts.account), facts.issued);
        let paper = self.sign(key, whom, at, |open| {
            let ent = &mut OsEntropy;
            let cert = open.key.certificate().clone();
            let anchors = &open.by.rows.anchors;
            let issuer = AssertionIssuer::new(open.key.signer(), cert, anchors, at, ent);
            let paper = issuer.map_err(text)?.issue(facts, ent).map_err(text)?;
            paper.encode().map_err(text)
        });
        Ok(paper.map(InBytes))
    }
}

impl Says<SignTeamHead> for Keeper {
    fn says(&self, asked: SignTeamHead) -> Result<Result<Signature, NotSigned>, First> {
        let SignTeamHead { key, says } = asked;
        let (whom, at) = (For::Head(says.account), says.signed);
        Ok(self.document(key, whom, at, |by, ent| sign_team_head(by, says, ent)))
    }
}

impl Says<SignSpaceHead> for Keeper {
    fn says(&self, asked: SignSpaceHead) -> Result<Result<Signature, NotSigned>, First> {
        let SignSpaceHead { key, says } = asked;
        let (whom, at) = (For::Head(says.account), says.signed);
        Ok(self.document(key, whom, at, |by, ent| sign_space_head(by, says, ent)))
    }
}

impl Says<SignLogEnds> for Keeper {
    fn says(&self, asked: SignLogEnds) -> Result<Result<Signature, NotSigned>, First> {
        let SignLogEnds { key, says } = asked;
        let (whom, at) = (For::Head(says.account), says.at);
        Ok(self.document(key, whom, at, |by, ent| sign_ends(by, says, ent)))
    }
}

impl Says<SignTheTime> for Keeper {
    fn says(&self, asked: SignTheTime) -> Result<Result<Signature, NotSigned>, First> {
        let SignTheTime { key, says } = asked;
        if says.group != GROUP {
            return Ok(Err(NotSigned::Fault(format!(
                "the time of {:?}, and this server has the key of {GROUP:?}",
                says.group
            ))));
        }
        let at = says.time;
        Ok(self.document(key, For::Everybody, at, |by, ent| sign_time(by, says, ent)))
    }
}

impl Says<IdentityToName> for Keeper {
    fn says(&self, _: IdentityToName) -> Result<Result<InBytes<SignerPublic>, String>, First> {
        Ok(self.identity.public().map(InBytes))
    }
}

impl Says<WhoIsUnknown> for Keeper {
    fn says(&self, asked: WhoIsUnknown) -> Result<Result<Vec<ServerId>, String>, First> {
        self.has_seen(&asked.by)?;
        Ok(Ok(self.holder.to_ask(asked.by.rows.voters.as_slice())))
    }
}

impl Says<Showed> for Keeper {
    fn says(&self, asked: Showed) -> Result<Result<(), String>, First> {
        Ok(self.holder.showed(asked.server, &asked.key).map_err(text))
    }
}

impl Says<AskPublic> for Keeper {
    fn says(&self, _: AskPublic) -> Result<PublicKeys, First> {
        Ok(self.public())
    }
}

impl Says<OpenBlockKey> for Keeper {
    fn says(
        &self,
        asked: OpenBlockKey,
    ) -> Result<Result<InBytes<azlin_proto::keys::BoxKey>, String>, First> {
        Ok(self.holder.key().block_key(&asked.sealed).map(InBytes))
    }
}

impl Says<OpenToken> for Keeper {
    fn says(&self, asked: OpenToken) -> Result<Result<Token, String>, First> {
        let opened = self.holder.key().token(&asked.sealed);
        // only a text that ends some day is a renewed token. So nobody reads another secret that is sealed to this server with this question
        Ok(opened.and_then(|token| match jwt_exp(token.expose()) {
            Some(_ends) => Ok(Token(token)),
            None => Err("what lies in it is no token that has an end".into()),
        }))
    }
}

impl Says<OpenDatabases> for Keeper {
    fn says(&self, asked: OpenDatabases) -> Result<Result<Change, String>, First> {
        Ok(self.databases(asked))
    }
}

impl Says<ProveLink> for Keeper {
    fn says(&self, asked: ProveLink) -> Result<Result<InBytes<Vec<u8>>, String>, First> {
        let Ok(exporter) = asked.exporter.as_slice().try_into() else {
            return Ok(Err("the value of the connection has another length".into()));
        };
        let wanted = Wanted {
            part: match asked.end {
                LinkEnd::Caller => Part::Caller,
                LinkEnd::Answerer => Part::Answerer,
            },
            kind: NetworkKind::Storage,
            network: NETWORK,
            other: &asked.other,
            exporter,
        };
        Ok(self.links.prove(&wanted).map(InBytes).map_err(text))
    }
}

impl Says<SignReceipt> for Keeper {
    fn says(&self, asked: SignReceipt) -> Result<Result<InBytes<PackReceipt>, String>, First> {
        Ok(self.receipt(asked).map(InBytes))
    }
}

#[cfg(test)]
#[path = "keeper_test.rs"]
mod tests;
