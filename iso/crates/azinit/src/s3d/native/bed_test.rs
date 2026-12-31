//! What the tests of the verbs stand on: a node of its own in memory, an authority that signs credentials, and a
//! client that needs no socket.
//!
//! The metadata group is the real one, `meta.db` with its rules, and the shards lie on twelve folders. What the
//! tests put in its place is everything around them: the other servers, the clock, and the moment at which something
//! fails. The rows of the accounts are those of the group. The control database has none for them, as on a real server.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use azlin_chain::{
    RestoreSig, RestoreSigner, Signed as SignedPaper, SignedEnds, SpaceHead, TeamHead, TimeAnswer,
    TimeQuestion, TimeQuestions,
};
use azlin_content::pack::{pack_id, pack_name, PackHeader};
use azlin_content::units::PackLen;
use azlin_content::PackClass;
use azlin_creds::{
    certify, AppPerms, AppScope, CredentialIssuer, GrantClaims, Holder, Scope, ScopedOp, Scopes,
    SeedSigner, Signer,
};
use azlin_guest_proof::testkit::Servers;
use azlin_keys::{ChainSeq, Entropy, EntropyError};
use azlin_known::{Read, Why};
use azlin_proto::contract4::native::Status;
use azlin_proto::control::{ControlSnapshot, ReadOnlyWhy};
use azlin_proto::ingest::bucket_id;
use azlin_proto::placement::sign::MapTrust;
use azlin_proto::raft::{ObjectMeta, QuotaCheck, RaftRequest, RaftResponse, Sure};
use azlin_proto::units::ByteSize;
use azlin_regbase::{
    sign_hello_proof, AccountId, AccountKind, AnchorSet, AnchorsFrom, ClientVersion,
    CredentialNonce, DeviceId, DocumentKey, Exporter, Features, HelloFrom, KeyEpoch, KeyWindow,
    LeaderTime, MapEpoch, MapHash, MapMark, MemberId, MetaGroupId, Place as PlaceInLog,
    PolicyEpoch, SignerId, SpaceId,
};
use azlin_registry::account::note;
use azlin_registry::canon::from_slice;
use azlin_registry::check::{identity_keys_now, Places, SignedWith};
use azlin_registry::dispatch::sync::{SyncCmd, SyncReply};
use azlin_registry::dispatch::{Answer as Reply, Checks, Command};
use azlin_registry::keys::{credential_key_standing, EpochPin, KeyPins, KeyStanding, Pinned};
use azlin_registry::restore::coming::{all_back, ComesBack};
use azlin_registry::restore::Plan;
use azlin_registry::rows::{AccountRow, AccountState, KeyKind, KeyState};
use azlin_registry::sync_rows::{FilesBack, ObjectAt, RestoreRow, SyncFact, SyncRow};
use azlin_registry::testkit::Fixture;
use azlin_registry::{Change, KeyEpochRow, MemRegistry, RegistryRead, RegistryStore, StoreError};
use azlin_seams::{ByteCount, Epoch, Hash48, RestoreEpoch};
use azlin_wire::body::BodyLength;
use azlin_wire::head::Header;
use azlin_wire::ids::{Named, NodeId, ObjectName, RepositoryName, UploadId};
use azlin_wire::question::{Answer, Answered, Question};
use azlin_wire::refuse::{Leader, Refusal, WhyWait};
use azlin_wire::values::{
    CredentialBytes, HeadBytes, List, ObjectLength, PublicKey, ReadBytes, RecordBytes, ShardPlace,
    Signatures,
};
use azlin_wire::verbs::{
    Caller, HasMap, Hello, HelloBody, HowMuch, Load, MayLose, NewHead, ObjectClass, ObjectGet,
    ObjectHealth, PackCommit, PackCommitAnswer, PackPut, PackPutAnswer, PackReceipt, Pieces,
    Platform, Proof, ReceiptText, Record, WhichObjects,
};
use bytes::Bytes;
use futures::Stream;
use tokio::sync::{mpsc, oneshot, Notify};

use super::account::Account;
use super::allowed::{About, Asker, By, May, Reach, Right, Said, Seen, Whether, Yes};
use super::answer::Ended;
use super::between::{
    After, Behind, Body, Broke, ComesFrom, ExporterValue, Gone, Link, Out, Start,
};
use super::credential::Judge;
use super::limits::pace::Rates;
use super::limits::{Fair, Share, Sizes};
use super::listed::{self, Row as ListedRow};
use super::names::{where_lies, Bucket, Place, Shelf};
use super::on_disks::OnDisks;
use super::operator::Desks;
use super::pay::Prices;
use super::room::Used;
use super::session::Guest;
use super::settings;
use super::store::{Moves, Standing, Store, TooFast, Way};
use super::verbs::{Rules, Verbs};
use crate::s3d::feed::test_source::Memory;
use crate::s3d::feed::{Feed, Room};
use crate::s3d::ingest::tests::{stage0, Stage0};
use crate::s3d::map::Signed;
use crate::s3d::meta::db::MetaDb;
use crate::s3d::meta::registry::account::in_the_state;
use crate::s3d::meta::registry::checks::Checker;
use crate::s3d::meta::registry::issue::{AskedRefresh, Refreshed};
use crate::s3d::meta::registry::member::{AskedPaper, Paper};
use crate::s3d::meta::registry::row::RowSays;
use crate::s3d::meta::registry::visitors::{AskedVisit, Visited};
use crate::s3d::meta::registry::SqlRegistry;
use crate::s3d::placed::tests::MemMeta;
use crate::s3d::placed::write_session;
use crate::s3d::store::faults::DiskFault;
use crate::s3d::stored::{Stored, Wanted};
use crate::s3d::{ingest, seal_entry, LeaderView, NodeError};

/// The time at which every test begins.
pub(crate) const NOW: u64 = 1_800_000_000;
pub(crate) const HOUR: u64 = 3_600;

/// Where every connection of the tests comes from.
pub(crate) const HERE: ComesFrom = ComesFrom::from_bytes([9; 16]);

pub(crate) const ALICE: AccountId = AccountId::from_bytes([0xa1; 16]);
pub(crate) const BOB: AccountId = AccountId::from_bytes([0xb0; 16]);
/// A space of Alice, and one of Bob.
pub(crate) const HERS: SpaceId = SpaceId::from_bytes([1; 16]);
pub(crate) const HIS: SpaceId = SpaceId::from_bytes([2; 16]);

/// The device of [`Authority::device`].
pub(crate) const LAPTOP: DeviceId = DeviceId::from_bytes([7; 16]);

/// Something that goes wrong in the metadata group.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Fault {
    /// No row can be read.
    NoRows,
    /// The rows about the keys of the group cannot be read, until the test ends it.
    NoKeyRows,
    /// Whether somebody may, and the accounts, cannot be read, until the test ends it.
    NoAccounts,
    /// The next entry of this kind does not get there, and nobody hears of it.
    LostBefore(&'static str),
    /// The next entry of this kind counts, and its answer gets lost.
    LostAfter(&'static str),
    /// The group answers the next entry of this kind with an error, and does not do it.
    NotDone(&'static str),
    /// The group has no leader for every entry of this kind: nothing is logged. It stays so until the test ends it.
    NoLeaderFor(&'static str),
    /// The next entry of this kind counts, its answer gets lost, and from then on the group has no leader.
    LostAfterThenNoLeader(&'static str),
    /// The group has no leader until the test ends it: no entry is logged and no row is read.
    NoLeader,
    /// The group takes entries of this kind and says nothing, until the test ends it. Then it does what they ask.
    /// [`ROW`] is a question for a row, of an object or of the registry. [`READS_ON`] is one for how far the leader has read.
    Silent(&'static str),
}

/// The name for [`Fault::Silent`] of a question for a row.
pub(crate) const ROW: &str = "row";
/// The name for [`Fault::Silent`] of a question for how far the leader has read.
pub(crate) const READS_ON: &str = "reads on";
/// The name for [`Fault::Silent`] of a question for a new credential, before the leader has it.
pub(crate) const REFRESH: &str = "refresh";

/// The kind of the entry that makes an object. It goes around a commit and counts only while the name is free, so its own
/// kind says less than that of what it goes around.
const COMMIT: &str = "Commit";

/// See [`Desk::entries`].
fn kind_of(request: &RaftRequest) -> &'static str {
    match request {
        RaftRequest::PutIfAbsent { inner } => inner.kind(),
        request => request.kind(),
    }
}

/// What the node says while nobody leads the group: nothing was logged.
fn no_leader() -> NodeError {
    NodeError::Unavailable("no majority: no leader (test)".to_string())
}

/// The signed map with this number.
pub(crate) fn map_number(number: u64) -> MapMark {
    let hash = MapHash::of(&format!("map {number}"));
    MapMark::new(MapEpoch::new(number).unwrap(), hash).unwrap()
}

/// The place of an entry in the team log.
pub(crate) fn log_place(number: u64) -> PlaceInLog {
    PlaceInLog {
        seq: ChainSeq::new(number),
        hash: Hash48::from_bytes([5; 48]),
        restores: RestoreEpoch::ZERO,
    }
}

/// The numbers of a server that has read map 3, by which credential keys sign from this number on.
pub(crate) fn numbers_from(number: u32) -> Pinned {
    let identity = EpochPin::new(KeyEpoch::new(1), KeyEpoch::new(1));
    let credential = EpochPin::new(KeyEpoch::new(number), KeyEpoch::new(number));
    let pins = KeyPins::of(MetaGroupId::FIRST, map_number(3), identity, credential);
    Pinned::Known(pins)
}

/// What the tests change while the node runs.
pub(crate) struct World {
    pub(crate) now: u64,
    pub(crate) standing: Standing,
    /// Accounts that the leader has and this node has not read of yet. It has them after it has caught up.
    pub(crate) unread: HashSet<AccountId>,
    pub(crate) map: Option<MapMark>,
    pub(crate) fault: Option<Fault>,
    /// Out of whose share each question came that had a right.
    pub(crate) seats: Vec<Share>,
    /// How many bodies may still move at the same time.
    pub(crate) turns: usize,
    /// What this node knows about the rights of a person, instead of what his credential says.
    pub(crate) rights: HashMap<MemberId, May>,
    /// What the registry says to somebody without a credential who wants to come into an account, or who has the address of a file request.
    /// `None`: he may not.
    pub(crate) strangers: Option<May>,
    /// Spaces that somebody may do no more in, whatever `rights` says about him.
    pub(crate) out_of: HashSet<(MemberId, SpaceId)>,
    /// What the registry has besides the rights.
    pub(crate) registry: MemRegistry,
    /// What it has about the keys of the group. It stands beside the other rows, so a test that puts a registry of its own
    /// there still lets people in.
    pub(crate) keys: MemRegistry,
    /// What the leader has about the keys and this server has not read yet. It has it after it has caught up.
    pub(crate) late_keys: Vec<Change>,
    /// The identity keys in the newest map that this server has read itself.
    pub(crate) own_keys: Option<AnchorSet>,
    /// The numbers of the keys that this server keeps beside its database.
    pub(crate) key_numbers: Pinned,
    /// What the leader of the metadata group knows. It can be more than this node does. When it catches up, it has that too.
    pub(crate) rights_of_the_leader: HashMap<MemberId, May>,
    /// What the leader says to a question for a new credential, and the questions that reached him.
    pub(crate) refreshed: Refreshed,
    pub(crate) asked: Vec<AskedRefresh>,
    /// What the leader says to a question for a paper, and how many of them reached him.
    pub(crate) paper: Paper,
    pub(crate) papers: usize,
    /// What the leader says to the visitor of a link, and the questions that reached him.
    pub(crate) visited: Visited,
    pub(crate) visits: Vec<AskedVisit>,
    /// Whether the off-site copy answers, and the accounts whose removed devices and people were written beside it.
    pub(crate) copy_answers: bool,
    pub(crate) told_who_is_out: Vec<AccountId>,
    /// The orders for the registry that reached the leader, and what he says to the next ones. The registry has its own
    /// tests; what the tests here look at is which order comes of a message, and which answer of what the registry says.
    pub(crate) orders: Vec<Command>,
    pub(crate) replies: VecDeque<Reply>,
    /// How far this server has read the team logs. `None`: the log has no entry.
    pub(crate) stand: Option<PlaceInLog>,
    /// How somebody lost his right, for whoever is told so. `None`: this server cannot show it.
    pub(crate) ended: Option<Ended>,
    /// What the servers say about the pieces of an object.
    pub(crate) pieces: Pieces,
    /// What they say when somebody asks whether an object is whole.
    pub(crate) health: ObjectHealth,
}

/// A node of its own.
pub(crate) struct Desk {
    stage: Stage0,
    pub(crate) group: Arc<MemMeta>,
    around: Mutex<World>,
    pub(crate) feed: Arc<Feed>,
    /// The shares of a server with 8 GiB.
    pub(crate) fair: Fair,
    /// The teams and the member lists that this node has in its memory, read from [`World::registry`].
    checker: Checker,
    /// What signs the heads and the time.
    pub(crate) signs: Servers,
    /// Something has met [`Fault::Silent`].
    silent: Notify,
    speaks: Notify,
}

/// An account that is paid for 1 GiB.
pub(crate) fn row(account: &AccountId) -> AccountRow {
    AccountRow {
        quota: ByteCount::gib(1),
        ..Fixture::new().account_row(*account, AccountKind::Personal)
    }
}

impl Desk {
    fn over(group: Arc<MemMeta>) -> Desk {
        let desk = Desk {
            stage: stage0(),
            feed: Feed::new(Arc::new(Memory(Arc::clone(&group))), Room::STANDARD),
            fair: {
                let memory = ByteSize::gib(8);
                let door = settings::Limits::for_memory(memory);
                Fair::new(Sizes::of(memory, &door), Rates::STANDARD)
            },
            checker: Checker::new(),
            signs: Servers::default(),
            group,
            around: Mutex::new(World {
                now: NOW,
                standing: Standing::Works,
                unread: HashSet::new(),
                map: Some(map_number(3)),
                fault: None,
                seats: Vec::new(),
                turns: 8,
                rights: HashMap::new(),
                strangers: None,
                out_of: HashSet::new(),
                registry: MemRegistry::new(),
                keys: MemRegistry::new(),
                late_keys: Vec::new(),
                own_keys: None,
                key_numbers: numbers_from(1),
                rights_of_the_leader: HashMap::new(),
                refreshed: Refreshed::NotNow,
                asked: Vec::new(),
                paper: Paper::NotNow,
                papers: 0,
                visited: Visited::NotNow,
                visits: Vec::new(),
                copy_answers: true,
                told_who_is_out: Vec::new(),
                orders: Vec::new(),
                replies: VecDeque::new(),
                stand: None,
                ended: None,
                pieces: Pieces::Home {
                    may_lose: MayLose::OneServer,
                },
                health: ObjectHealth::Lost,
            }),
            silent: Notify::new(),
            speaks: Notify::new(),
        };
        for account in [ALICE, BOB] {
            desk.has(row(&account));
        }
        desk
    }

    /// Waits as long as the group stays silent about `kind`.
    async fn silence(&self, kind: &'static str) {
        while self.around().fault == Some(Fault::Silent(kind)) {
            self.silent.notify_one();
            self.speaks.notified().await;
        }
    }

    /// Waits until something has met [`Fault::Silent`].
    pub(crate) async fn met_silence(&self) {
        self.silent.notified().await;
    }

    /// The group speaks again.
    pub(crate) fn speak(&self) {
        self.around().fault = None;
        self.speaks.notify_one();
    }

    /// Waits until the last entry of the group is of this kind.
    pub(crate) async fn last_entry(&self, kind: &'static str) {
        let come = async {
            while self.entries().last() != Some(&kind) {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        };
        let come = tokio::time::timeout(Duration::from_secs(60), come).await;
        come.unwrap_or_else(|_| panic!("no {kind}: {:?}", self.entries()));
    }

    pub(crate) fn around(&self) -> MutexGuard<'_, World> {
        self.around.lock().unwrap()
    }

    /// The metadata group has this account from now on.
    pub(crate) fn has(&self, row: AccountRow) {
        self.group.with_db(|db| {
            let mut rows = SqlRegistry::new(&db.conn);
            rows.commit(&[Change::PutAccount(row)]).unwrap();
        });
    }

    pub(crate) fn change(&self, account: &AccountId, change: impl FnOnce(&mut AccountRow)) {
        let read = |db: &MetaDb| SqlRegistry::new(&db.conn).account(account).unwrap();
        let mut row = self.group.with_db(read).unwrap();
        change(&mut row);
        self.has(row);
    }

    /// The account, as the group has it.
    fn account_now(&self, account: &AccountId) -> Option<Account> {
        let now = LeaderTime::from_secs(self.around().now);
        let read = self.group.with_db(|db| in_the_state(db, account, now));
        read.unwrap()
    }

    pub(crate) fn holds(&self, account: &AccountId) -> Used {
        self.account_now(account).unwrap().used()
    }

    /// The account is unpaid from now on, and its row says what it held at that moment.
    pub(crate) fn freeze(&self, account: &AccountId) {
        let stored = |db: &MetaDb| SqlRegistry::new(&db.conn).stored(account).unwrap();
        let stored = self.group.with_db(stored);
        self.change(account, |row| {
            row.state = AccountState::ReadOnly;
            row.holds = row.holds.with(ReadOnlyWhy::Unpaid).unwrap();
            *row = note(row.clone(), stored);
        });
    }

    /// What this node has read about an account.
    fn read_account<T>(&self, account: &AccountId, of: impl FnOnce(&Desk) -> Option<T>) -> Read<T> {
        {
            let around = self.around();
            if around.fault == Some(Fault::NoAccounts) {
                return Read::NotKnown(Why::Unreadable);
            }
            if around.unread.contains(account) {
                return Read::NotThere;
            }
        }
        of(self).map_or(Read::NotThere, Read::Known)
    }

    /// From now on every disk of the node fails when it is read.
    pub(crate) fn break_disks(&self) {
        for disk in 1..=12 {
            let fault = DiskFault {
                fail_reads: true,
                ..DiskFault::default()
            };
            self.stage.faults.set(&format!("azlin-data{disk}"), fault);
        }
    }

    /// From now on so many disks of the node take no new bytes.
    pub(crate) fn fill_disks(&self, count: u32) {
        for disk in 1..=count {
            let fault = DiskFault {
                fail_writes: true,
                ..DiskFault::default()
            };
            self.stage.faults.set(&format!("azlin-data{disk}"), fault);
        }
    }

    /// What the registry says to the next order about files and logs.
    pub(crate) fn will_say(&self, reply: SyncReply) {
        self.around().replies.push_back(Reply::Sync(reply));
    }

    /// The orders about files and logs that reached the leader.
    pub(crate) fn sync_orders(&self) -> Vec<SyncCmd> {
        let orders = self.around().orders.clone();
        let orders = orders.into_iter().filter_map(|order| match order {
            Command::Sync(order) => Some(order),
            _ => None,
        });
        orders.collect()
    }

    /// The entries that the metadata group got, by their kinds.
    pub(crate) fn entries(&self) -> Vec<&'static str> {
        let kinds = self.group.kinds().into_iter();
        let kinds = kinds.map(|kind| if kind == "PutIfAbsent" { COMMIT } else { kind });
        kinds.collect()
    }

    /// Whether the fault is this one; it happens once.
    fn fails(&self, fault: Fault) -> bool {
        let mut around = self.around();
        let now = around.fault == Some(fault);
        if now {
            around.fault = None;
        }
        now
    }

    fn unread(&self) -> Result<(), NodeError> {
        match self.around().fault {
            Some(Fault::NoRows) => Err(NodeError::Internal("the disk (test)".to_string())),
            Some(Fault::NoLeader) => Err(no_leader()),
            Some(
                Fault::LostBefore(_)
                | Fault::LostAfter(_)
                | Fault::NotDone(_)
                | Fault::NoLeaderFor(_)
                | Fault::LostAfterThenNoLeader(_)
                | Fault::NoKeyRows
                | Fault::NoAccounts
                | Fault::Silent(_),
            )
            | None => Ok(()),
        }
    }

    /// What the leader does with an entry before it is logged, and then the entry.
    fn propose_now(&self, mut request: RaftRequest) -> Result<RaftResponse, NodeError> {
        let kind = kind_of(&request);
        let lost = || Err(NodeError::MaybeApplied("no answer (test)".to_string()));
        let fault = self.around().fault;
        if fault == Some(Fault::NoLeader) || fault == Some(Fault::NoLeaderFor(kind)) {
            return Err(no_leader());
        }
        if self.fails(Fault::LostBefore(kind)) {
            return lost();
        }
        if self.fails(Fault::NotDone(kind)) {
            return Ok(RaftResponse::Error("a fault (test)".into()));
        }
        if let Some((bucket, chunks, proof)) = request.proof_mut() {
            let check = &self.stage.view.check;
            let checked = check.commit_shards(bucket_id(bucket), chunks, &proof.receipts);
            let (missing, shards) =
                checked.map_err(|why| NodeError::Unavailable(why.to_string()))?;
            proof.missing = missing;
            proof.shards = shards;
            proof.receipts = Vec::new();
            proof.checked = true;
        }
        let said = match self.said_to(&request)? {
            Some(said) => Ok(said),
            None => self.group.propose(self.sealed(request)?),
        };
        if self.fails(Fault::LostAfter(kind)) {
            return lost();
        }
        if fault == Some(Fault::LostAfterThenNoLeader(kind)) {
            self.around().fault = Some(Fault::NoLeader);
            return lost();
        }
        said
    }

    /// What the test wants the registry to say to an order. `None`: nothing, or it is no order.
    ///
    /// An order can bring a change of the objects with it, such as the file that somebody sends into a request. The real group makes that change
    /// after a yes of the registry, and when it cannot be made, neither of the two is done.
    fn said_to(&self, request: &RaftRequest) -> Result<Option<RaftResponse>, NodeError> {
        let RaftRequest::Registry { order, objects, .. } = request else {
            return Ok(None);
        };
        let reply = {
            let mut around = self.around();
            around.orders.push(from_slice(order).unwrap());
            around.replies.pop_front()
        };
        let Some(reply) = reply else {
            return Ok(None);
        };
        let objects = match objects {
            Some(change) if reply.refusal().is_none() => {
                let change = self.sealed(RaftRequest::clone(change))?;
                match self.group.propose(change)? {
                    written @ RaftResponse::Written { .. } => Some(Box::new(written)),
                    not_done => return Ok(Some(not_done)),
                }
            }
            Some(_) | None => None,
        };
        let answer = azlin_registry::canon::to_vec(&reply);
        Ok(Some(RaftResponse::Registry { answer, objects }))
    }

    /// The objects that the group has, as the registry of the test sees them.
    fn with_objects(&self) {
        let objects = self.group.with_db(|db| {
            let view = SqlRegistry::new(&db.conn);
            let mut rows = db.conn.prepare("select bucket, key from objects").unwrap();
            let rows = rows.query_map([], |row| Ok((row.get(0)?, row.get(1)?)));
            let rows = rows.unwrap().map(Result::unwrap);
            let rows = rows.filter_map(|(bucket, key): (String, String)| where_lies(&bucket, &key));
            let rows = rows.map(|lies| ObjectAt {
                account: lies.account,
                space: lies.space,
                name: lies.name,
            });
            let rows = rows.map(|at| (view.object(&at).unwrap(), at));
            rows.collect::<Vec<_>>()
        });
        let registry = &mut self.around().registry;
        for (fact, at) in objects {
            if let Some(fact) = fact {
                registry.put_object(at, fact);
            }
        }
    }

    /// The entry as the leader logs it, when another node of the group proposed it.
    fn sealed(&self, request: RaftRequest) -> Result<RaftRequest, NodeError> {
        // the control database has no row for an account of this protocol
        let (rows, frozen_bytes) = (ControlSnapshot::default(), HashMap::new());
        let now = self.around().now as i64;
        let sealed = self.group.with_db(|db| {
            let leader = LeaderView {
                db,
                snap: &rows,
                frozen_bytes: &frozen_bytes,
                now,
                sure: Sure::Agreed,
                me: 1,
                group_speaks_6: false,
            };
            seal_entry(&leader, request, 2, None)
        });
        sealed.map_err(|why| NodeError::Unavailable(format!("{why:?}")))
    }

    fn signed(&self, what: &'static [u8]) -> Read<Arc<Signed>> {
        match self.around().map {
            None => Read::NotThere,
            Some(mark) => Read::Known(Arc::new(Signed {
                mark,
                bytes: Bytes::from_static(what),
            })),
        }
    }
}

impl World {
    /// What this node says about somebody.
    fn may(&self, whether: &Whether) -> May {
        self.may_by(&self.rights, whether)
    }

    /// The storage was lost and comes back from a copy. Alice's space is there, and its files come one by one.
    pub(crate) fn comes_back(&mut self) {
        let time = LeaderTime::from_secs(self.now);
        let plan = Plan::read(&self.registry, RestoreEpoch::new(NOW), time).unwrap();
        let signed = RestoreSig {
            by: RestoreSigner::MapKey,
            key: Hash48::ZERO,
            sig: vec![1; 48],
        };
        plan.write(&mut self.registry, vec![signed]).unwrap();
        self.files_of_the_copy(FilesBack::OnTheWay);
    }

    /// How far the files of Alice's space are, after [`World::comes_back`].
    pub(crate) fn files_of_the_copy(&mut self, files: FilesBack) {
        let row = RestoreRow {
            number: RestoreEpoch::new(NOW),
            document: Vec::new(),
            head: None,
            files,
        };
        let fact = SyncFact::Restore(HERS, row);
        let account = ALICE;
        let row = Change::PutSyncRow(SyncRow { account, fact });
        self.registry.seed(&[row]);
    }

    fn leader_may(&self, whether: &Whether) -> May {
        self.may_by(&self.rights_of_the_leader, whether)
    }

    /// What a list of rights says about somebody. One that does not have him leaves it to his credential.
    fn may_by(&self, rights: &HashMap<MemberId, May>, whether: &Whether) -> May {
        let known = match (&whether.asker, whether.right) {
            (Asker::Known(known), _) => rights.get(&known.who.member),
            (Asker::Stranger, Right::Joining | Right::Drop) => self.strangers.as_ref(),
            (Asker::Stranger | Asker::OtherNode, _) => None,
        };
        known.cloned().unwrap_or_else(|| by_the_credential(whether))
    }
}

fn is_an_app(reach: &Reach) -> bool {
    let Reach::Only(scopes) = reach else {
        return false;
    };
    scopes.as_slice().iter().any(|scope| match scope {
        Scope::App(_) | Scope::AppItself => true,
        Scope::LinkRead { .. }
        | Scope::RequestUpload { .. }
        | Scope::LogAppend { .. }
        | Scope::Recovering => false,
    })
}

/// What an app may, by its credential alone. That is all that the node of the tests knows about somebody of whom a test has
/// said nothing.
fn by_the_credential(whether: &Whether) -> May {
    let yes = |owner| {
        May::Yes(Yes {
            owner,
            space: None,
            places: Places::default(),
        })
    };
    let known = match (&whether.asker, whether.right) {
        // a paper that somebody signed proves itself, whoever brings it
        (_, Right::Anybody | Right::Service) => return yes(None),
        (Asker::Known(known), _) => known,
        (Asker::Stranger | Asker::OtherNode, _) => return May::Smaller,
    };
    let owner = Some(known.who.account);
    let need = match whether.right {
        Right::Read | Right::Open => AppPerms::READ,
        // whoever makes a new state has to know the old one
        Right::Change | Right::Append => AppPerms::READ.union(AppPerms::WRITE),
        Right::Manage => AppPerms::MANAGE,
        // the list of the uploads says who began one
        Right::OwnUpload => return yes(owner),
        // a mail server watches the spaces that it was let into
        Right::Own if is_an_app(&known.reach) => return yes(owner),
        Right::Anybody
        | Right::Own
        | Right::Member
        | Right::Drop
        | Right::Signed
        | Right::OtherNode
        | Right::Service
        | Right::Joining
        | Right::Recovering => return May::Smaller,
    };
    let (Reach::Only(scopes), Some(space)) = (&known.reach, whether.about.space()) else {
        return May::Smaller;
    };
    let allows = |need| scopes.allows(&ScopedOp::App { space, need });
    let one_of_them = [AppPerms::READ, AppPerms::WRITE, AppPerms::MANAGE];
    if allows(need) {
        yes(owner)
    } else if is_an_app(&known.reach) && !one_of_them.into_iter().any(allows) {
        May::Never
    } else {
        May::Smaller
    }
}

/// Gives its place back.
pub(crate) struct Turn(Arc<Desk>);

impl Drop for Turn {
    fn drop(&mut self) {
        self.0.around().turns += 1;
    }
}

impl Store for Arc<Desk> {
    type Seat = ();
    type Turn = Turn;

    async fn account(&self, account: &AccountId) -> Read<Account> {
        self.read_account(account, |desk| desk.account_now(account))
    }

    async fn group_of(&self, account: &AccountId) -> Read<MetaGroupId> {
        let read = |db: &MetaDb| SqlRegistry::new(&db.conn).account(account).unwrap();
        self.read_account(account, |desk| Some(desk.group.with_db(read)?.meta_group))
    }

    fn standing(&self) -> Standing {
        Desk::around(self).standing
    }

    async fn may(&self, whether: &Whether) -> Read<May> {
        let around = Desk::around(self);
        if let (Asker::Known(known), About::Space(space)) = (&whether.asker, &whether.about) {
            if around.out_of.contains(&(known.who.member, *space)) {
                return Read::Known(May::Ended);
            }
        }
        Read::Known(around.may(whether))
    }

    async fn enters(&self, whether: &Whether) -> Read<(May, Option<Account>)> {
        let may = match self.may(whether).await {
            Read::Known(may) => may,
            Read::NotThere => return Read::NotThere,
            Read::NotKnown(why) => return Read::NotKnown(why),
        };
        let owner = match &may {
            May::Yes(yes) => yes.owner,
            May::Never
            | May::Smaller
            | May::Ended
            | May::Behind
            | May::Expired
            | May::Revoked(_) => None,
        };
        let account = match owner {
            None => None,
            Some(owner) => match self.account(&owner).await {
                Read::Known(account) => Some(account),
                Read::NotThere => None,
                Read::NotKnown(why) => return Read::NotKnown(why),
            },
        };
        Read::Known((may, account))
    }

    async fn identity_keys(&self) -> Read<AnchorSet> {
        let around = Desk::around(self);
        if around.fault == Some(Fault::NoKeyRows) {
            return Read::NotKnown(Why::Unreadable);
        }
        let keys = identity_keys_now(&around.keys, around.own_keys.as_ref());
        Read::Known(keys.unwrap())
    }

    async fn key_standing(&self, signed: SignedWith, key: SignerId) -> Read<KeyStanding> {
        let around = Desk::around(self);
        let SignedWith { group, epoch } = signed;
        let now = LeaderTime::from_secs(around.now);
        let numbers = &around.key_numbers;
        let standing = credential_key_standing(&around.keys, numbers, group, epoch, &key, now);
        Read::Known(standing.unwrap())
    }

    async fn look_with<T: Send + 'static>(
        &self,
        whether: &Whether,
        rows: impl FnOnce(&dyn RegistryRead, &Checks<'_>) -> Result<T, StoreError> + Send + 'static,
    ) -> Read<Seen<T>> {
        self.silence(ROW).await;
        match Desk::around(self).may(whether) {
            May::Yes(_) => {}
            may_not => return Read::Known(Seen::MayNot(may_not)),
        }
        if Desk::around(self).fault == Some(Fault::NoRows) {
            return Read::NotKnown(Why::Unreadable);
        }
        self.with_objects();
        let read = rows(&Desk::around(self).registry, &self.checker.checks());
        match read {
            Ok(answer) => Read::Known(Seen::Answer(answer)),
            Err(_) => Read::NotKnown(Why::Unreadable),
        }
    }

    async fn catch_up(&self) -> Result<(), NodeError> {
        self.silence(READS_ON).await;
        self.unread()?;
        let mut around = Desk::around(self);
        around.unread.clear();
        around.rights = around.rights_of_the_leader.clone();
        let late = std::mem::take(&mut around.late_keys);
        around.keys.seed(&late);
        Ok(())
    }

    async fn tell_who_is_out(&self, account: &AccountId) -> Result<(), NodeError> {
        let mut around = Desk::around(self);
        if !around.copy_answers {
            let why = "the off-site copy does not answer".to_string();
            return Err(NodeError::MaybeApplied(why));
        }
        around.told_who_is_out.push(*account);
        Ok(())
    }

    async fn refresh(&self, asked: AskedRefresh) -> Result<Refreshed, NodeError> {
        self.silence(REFRESH).await;
        self.unread()?;
        let mut around = Desk::around(self);
        around.asked.push(asked);
        Ok(around.refreshed.clone())
    }

    async fn assert_member(&self, _: AskedPaper) -> Result<Paper, NodeError> {
        self.unread()?;
        let mut around = Desk::around(self);
        around.papers += 1;
        Ok(around.paper.clone())
    }

    async fn visit(&self, asked: AskedVisit) -> Result<Visited, NodeError> {
        self.unread()?;
        let mut around = Desk::around(self);
        around.visits.push(asked);
        Ok(around.visited.clone())
    }

    async fn proof(&self, _whether: &Whether) -> Read<Ended> {
        let ended = Desk::around(self).ended.clone();
        ended.map_or(Read::NotKnown(Why::NoAnswer), Read::Known)
    }

    async fn stand(&self, _account: &AccountId) -> Read<PlaceInLog> {
        Desk::around(self).stand.map_or(Read::NotThere, Read::Known)
    }

    async fn time(&self, question: TimeQuestion) -> Read<TimeAnswer> {
        let questions = TimeQuestions::new([&question]).unwrap();
        let time = questions.time(MetaGroupId::FIRST, Store::now(self));
        let answers = questions.answers(&self.signs.sign(time));
        Read::Known(answers.unwrap().remove(0))
    }

    async fn space_head(&self, head: SpaceHead) -> Read<SignedPaper<SpaceHead>> {
        Read::Known(self.signs.sign(head))
    }

    async fn team_head(&self, head: TeamHead) -> Read<SignedPaper<TeamHead>> {
        Read::Known(self.signs.sign(head))
    }

    async fn log_ends(&self, table: SignedEnds) -> Read<SignedPaper<SignedEnds>> {
        Read::Known(self.signs.sign(table))
    }

    fn map_keys(&self) -> MapTrust {
        MapTrust::default()
    }

    fn desks(&self) -> Option<&Desks> {
        None
    }

    fn prices(&self) -> Read<Arc<Prices>> {
        Read::NotKnown(Why::NoAnswer)
    }

    async fn leader(&self) -> Leader {
        Leader::Electing
    }

    fn load(&self) -> Load {
        Load::Free
    }

    fn now(&self) -> LeaderTime {
        LeaderTime::from_secs(Desk::around(self).now)
    }

    fn feed(&self) -> &Arc<Feed> {
        &self.feed
    }

    fn fair(&self) -> &Fair {
        &self.fair
    }

    fn map(&self) -> Read<Arc<Signed>> {
        self.signed(b"the signed map")
    }

    fn seeds(&self) -> Read<Arc<Signed>> {
        self.signed(b"the signed seeds")
    }

    fn enter(&self, who: &Share, _moves: Moves) -> Result<(), TooFast> {
        Desk::around(self).seats.push(who.clone());
        Ok(())
    }

    fn charge(&self, _who: &Share, _bytes: ByteSize) {}

    async fn turn(&self, _who: &Share, _way: Way, _size: ByteSize) -> Option<Turn> {
        let mut around = Desk::around(self);
        around.turns = around.turns.checked_sub(1)?;
        Some(Turn(Arc::clone(self)))
    }

    async fn row_for(&self, whether: &Whether, place: &Place) -> Result<RowSays, NodeError> {
        let row = self.row(place).await?;
        let around = Desk::around(self);
        Ok(match (around.leader_may(whether), row) {
            (May::Yes(_), Some(row)) => RowSays::There(Box::new(row)),
            (May::Yes(_), None) => {
                let lies = where_lies(place.bucket().as_str(), place.key()).unwrap();
                match all_back(&around.registry, &lies.account, &lies.space).unwrap() {
                    ComesBack::Whole => RowSays::NotThere,
                    ComesBack::StillComing => RowSays::StillComing,
                }
            }
            (
                May::Never
                | May::Smaller
                | May::Ended
                | May::Behind
                | May::Expired
                | May::Revoked(_),
                _,
            ) => RowSays::RightGone,
        })
    }

    async fn row(&self, place: &Place) -> Result<Option<ObjectMeta>, NodeError> {
        self.silence(ROW).await;
        self.unread()?;
        let (bucket, key) = (place.bucket().as_str(), place.key());
        Ok(self
            .group
            .with_db(|db| db.object(bucket, key, false).unwrap()))
    }

    async fn page(
        &self,
        shelf: &Shelf,
        which: WhichObjects,
        after: Option<String>,
    ) -> Result<Vec<ListedRow>, NodeError> {
        self.unread()?;
        let page = self
            .group
            .with_db(|db| listed::page(db, shelf, which, after.as_deref()));
        page.map_err(|why| NodeError::Internal(why.to_string()))
    }

    async fn write<B>(
        &self,
        bucket: &Bucket,
        quota: QuotaCheck,
        length: u64,
        body: B,
    ) -> Result<OnDisks, NodeError>
    where
        B: Stream<Item = Result<Bytes, NodeError>> + Unpin + Send,
    {
        let written = write_session(
            Arc::clone(&self.stage.shards),
            Arc::clone(&self.stage.view),
            |request| async move {
                match self.propose(By::OwnWork, request).await? {
                    Said::Done(said) => Ok(said),
                    Said::RightGone => Err(NodeError::Internal("own work (test)".to_string())),
                }
            },
            |_| {},
            bucket.as_str(),
            None,
            Some(length),
            quota,
            body,
            ByteSize::new(length),
            None,
        );
        let written = OnDisks::of(written.await?);
        Ok(written.expect("a body on shard disks has a session"))
    }

    async fn propose(&self, by: By, request: RaftRequest) -> Result<Said, NodeError> {
        self.silence(kind_of(&request)).await;
        match &by {
            By::Asker(whether) => match Desk::around(self).leader_may(whether) {
                May::Yes(_) => {}
                May::Never
                | May::Smaller
                | May::Ended
                | May::Behind
                | May::Expired
                | May::Revoked(_) => return Ok(Said::RightGone),
            },
            By::OwnWork => {}
        }
        self.propose_now(request).map(Said::Done)
    }

    /// One server says that it has all parts. Whether a signature holds is a test of `s3d/stored.rs`.
    async fn stored(&self, object: &Wanted) -> Result<Stored, NodeError> {
        self.unread()?;
        let place = &object.place;
        let lies = where_lies(place.bucket().as_str(), place.key()).unwrap();
        let parts = (0..6).map(|part| ShardPlace::new(part).unwrap());
        let around = Desk::around(self);
        let text = ReceiptText {
            node: NodeId::from_bytes([1; 48]),
            space: lies.space,
            name: lies.name,
            hash: object.mark.hash,
            parts: List::new(parts.collect()).unwrap(),
            map: around.map.unwrap(),
            time: LeaderTime::from_secs(around.now),
        };
        let receipt = PackReceipt {
            text,
            signatures: Signatures::new(vec![1]).unwrap(),
            public: PublicKey::new(vec![1]).unwrap(),
        };
        Ok(Stored {
            pieces: around.pieces,
            receipts: vec![receipt],
        })
    }

    async fn health(&self, _object: &Wanted) -> Result<ObjectHealth, NodeError> {
        self.unread()?;
        Ok(Desk::around(self).health)
    }

    async fn forget(&self, written: &OnDisks) {
        let session = written.session();
        let _ = self
            .propose(By::OwnWork, RaftRequest::SessionAbort { session, at: 0 })
            .await;
    }

    fn bytes(
        &self,
        _place: &Place,
        object: &ObjectMeta,
        from: u64,
        to: u64,
    ) -> mpsc::Receiver<Result<Bytes, NodeError>> {
        let (send, receive) = mpsc::channel(2);
        let (desk, chunks) = (Arc::clone(self), object.chunks.clone());
        tokio::spawn(async move {
            let mut begins = 0;
            for chunk in chunks {
                let ends = begins + u64::from(chunk.len);
                let (first, last) = (from.max(begins), to.min(ends));
                if first < last {
                    let (skip, take) = ((first - begins) as usize, (last - first) as usize);
                    let (shards, view) = (&desk.stage.shards, &desk.stage.view);
                    let piece = ingest::read_part(shards, view, &chunk, skip, take).await;
                    if send.send(piece).await.is_err() {
                        return;
                    }
                }
                begins = ends;
            }
        });
        receive
    }
}

/// Randomness for the keys of the tests.
pub(crate) struct Random;

impl Entropy for Random {
    fn fill(&mut self, out: &mut [u8]) -> Result<(), EntropyError> {
        azlin_proto::random_bytes(out);
        Ok(())
    }
}

/// The one who signs credentials: the key of a metadata group, and the key that it certified.
pub(crate) struct Authority {
    identity: Arc<SeedSigner>,
    signer: SeedSigner,
    /// The number of `signer`.
    epoch: KeyEpoch,
}

impl Authority {
    pub(crate) fn new() -> Authority {
        Authority {
            identity: Arc::new(SeedSigner::generate(&mut Random).unwrap()),
            signer: SeedSigner::generate(&mut Random).unwrap(),
            epoch: KeyEpoch::new(1),
        }
    }

    /// Another key with this number, certified by the same identity key. The group makes one every few weeks, and whoever
    /// has the identity key can make one too.
    pub(crate) fn with_another_key(&self, number: u32) -> Authority {
        Authority {
            identity: Arc::clone(&self.identity),
            signer: SeedSigner::generate(&mut Random).unwrap(),
            epoch: KeyEpoch::new(number),
        }
    }

    /// The identity key, as the map with this number names it.
    pub(crate) fn anchors(&self, map: u64) -> AnchorSet {
        let window = KeyWindow {
            public: self.identity.public(),
            not_before: LeaderTime::from_secs(NOW - 100_000),
            not_after: None,
            revoked_from: None,
        };
        AnchorSet {
            identity: vec![(MetaGroupId::FIRST, window)],
            from: AnchorsFrom::Map(map_number(map)),
            ..AnchorSet::empty()
        }
    }

    /// The key that signs the credentials, as the registry has it.
    pub(crate) fn key(&self, state: KeyState) -> KeyEpochRow {
        KeyEpochRow {
            group: MetaGroupId::FIRST,
            kind: KeyKind::Credential,
            epoch: self.epoch,
            public: self.signer.public(),
            cert: None,
            not_before: LeaderTime::from_secs(NOW - 50_000),
            not_after: LeaderTime::from_secs(NOW + 1_000_000),
            state,
            failure: None,
            sealed: Vec::new(),
        }
    }

    pub(crate) fn sign(&self, claims: GrantClaims) -> Vec<u8> {
        let at = |seconds: u64| LeaderTime::from_secs(seconds);
        let certificate = certify(
            &*self.identity,
            MetaGroupId::FIRST,
            self.epoch,
            self.signer.public(),
            at(NOW - 50_000),
            at(NOW + 1_000_000),
            &mut Random,
        )
        .unwrap();
        let anchors = self.anchors(3);
        let now = claims.issued_at;
        let issuer =
            CredentialIssuer::new(&self.signer, certificate, &anchors, now, &mut Random).unwrap();
        let credential = issuer.issue(claims, &mut Random).unwrap();
        credential.encode().unwrap()
    }

    /// An app of an account that may do `perms` in each of these spaces.
    pub(crate) fn app(&self, account: AccountId, scopes: &[(SpaceId, AppPerms)]) -> Person {
        let person = Person::new(account);
        let scopes = scopes
            .iter()
            .map(|&(space, perms)| Scope::App(AppScope { space, perms }));
        let claims = GrantClaims {
            scopes: Some(Scopes::new(scopes.collect()).unwrap()),
            ..person.claims()
        };
        person.with(self.sign(claims))
    }

    /// A device of a member. Its credential says nothing about spaces.
    pub(crate) fn device(&self, account: AccountId) -> Person {
        let person = Person::new(account);
        let claims = GrantClaims {
            device: Some(LAPTOP),
            ..person.claims()
        };
        person.with(self.sign(claims))
    }
}

/// Somebody with a key and a credential.
pub(crate) struct Person {
    pub(crate) account: AccountId,
    pub(crate) member: MemberId,
    pub(crate) key: DocumentKey,
    pub(crate) credential: Vec<u8>,
}

impl Person {
    fn new(account: AccountId) -> Person {
        let mut member = [0; 16];
        azlin_proto::random_bytes(&mut member);
        Person {
            account,
            member: MemberId::from_bytes(member),
            key: DocumentKey::generate(&mut Random).unwrap(),
            credential: Vec::new(),
        }
    }

    pub(crate) fn with(self, credential: Vec<u8>) -> Person {
        Person { credential, ..self }
    }

    /// What a credential of this one says, without what only an app or only a device has.
    pub(crate) fn claims(&self) -> GrantClaims {
        GrantClaims {
            account: self.account,
            member: self.member,
            device: None,
            policy_epoch: PolicyEpoch::ZERO,
            scopes: None,
            issued_at: LeaderTime::from_secs(NOW),
            expires_at: LeaderTime::from_secs(NOW + HOUR),
            nonce: CredentialNonce::from_bytes([9; 16]),
            sso: None,
            holder: Holder::Key(self.key.public().id()),
            hardware: None,
            place: log_place(1),
        }
    }

    /// The body of `hello` of an app on the connection with this exporter.
    pub(crate) fn shows(&self, exporter: ExporterValue) -> HelloBody {
        self.shows_as(HelloFrom::App(self.member), exporter)
    }

    pub(crate) fn shows_as(&self, from: HelloFrom, exporter: ExporterValue) -> HelloBody {
        let exporter = Exporter::from_bytes(exporter);
        let proof =
            sign_hello_proof(&from, &self.account, &exporter, &self.key, &mut Random).unwrap();
        HelloBody {
            credential: CredentialBytes::new(self.credential.clone()).unwrap(),
            proof: Proof::Key {
                public: PublicKey::new(proof.public.to_bytes()).unwrap(),
                signatures: Signatures::new(proof.signature.as_bytes().to_vec()).unwrap(),
            },
        }
    }
}

/// The body of a question, as the door hands it on.
pub(crate) struct Given {
    rest: Bytes,
    /// How it ends when it does not end in the ordinary way.
    breaks: Option<Broke>,
}

impl Given {
    pub(crate) fn of(bytes: &[u8], breaks: Option<Broke>) -> Given {
        Given {
            rest: Bytes::copy_from_slice(bytes),
            breaks,
        }
    }
}

impl Body for Given {
    async fn next(&mut self, most: usize) -> Result<Option<Bytes>, Broke> {
        if self.rest.is_empty() {
            return self.breaks.take().map_or(Ok(None), Err);
        }
        let piece = self.rest.split_to(most.min(self.rest.len()));
        Ok(Some(piece))
    }
}

/// An answer, as it comes to the client.
#[derive(Debug, Default)]
pub(crate) struct Got {
    start: Option<Start>,
    pub(crate) body: Vec<u8>,
    /// The length of the longest piece in which the body came.
    pub(crate) longest: usize,
    /// Whether it came to its end. An answer that did not is no answer.
    pub(crate) whole: bool,
    /// Says when the client is gone. Without one he waits for his answer.
    leaves: Option<oneshot::Receiver<()>>,
}

impl Out for Got {
    async fn begin(&mut self, start: Start) -> Result<(), Gone> {
        assert!(self.start.is_none(), "an answer begins once");
        self.start = Some(start);
        Ok(())
    }

    async fn piece(&mut self, piece: Bytes) -> Result<(), Gone> {
        assert!(self.start.is_some() && !piece.is_empty());
        self.longest = self.longest.max(piece.len());
        self.body.extend_from_slice(&piece);
        Ok(())
    }

    async fn left(&mut self) {
        match &mut self.leaves {
            Some(leaves) => leaves.await.expect("the test says when he is gone"),
            None => std::future::pending().await,
        }
    }

    fn end(&mut self) -> Result<(), Gone> {
        assert!(self.start.is_some() && !self.whole);
        self.whole = true;
        Ok(())
    }
}

impl Got {
    /// The answer to a client who is gone as soon as the other end is told so.
    pub(crate) fn of_one_who_leaves() -> (Got, oneshot::Sender<()>) {
        let (gone, leaves) = oneshot::channel();
        let got = Got {
            leaves: Some(leaves),
            ..Got::default()
        };
        (got, gone)
    }

    /// Whether the client heard anything at all.
    pub(crate) fn began(&self) -> bool {
        self.start.is_some()
    }

    pub(crate) fn status(&self) -> Status {
        self.start.as_ref().expect("an answer").status
    }

    fn read<A: Answer>(&self) -> Answered<A> {
        let start = self.start.as_ref().expect("an answer");
        let header = &start.bytes[azlin_proto::contract4::native::RESPONSE_PREFIX_BYTES..];
        let answered = Answered::decode(start.status, header).expect("the header of an answer");
        let answered = answered.to_check();
        if self.whole {
            let length = self.body.len() as u64;
            match answered.body() {
                // no header promises the length of a row of documents: whoever reads them looks at each
                BodyLength::Frames { .. } => {}
                body @ (BodyLength::None | BodyLength::Exactly(_) | BodyLength::UpTo(_)) => {
                    assert_eq!(body.fits(length), Ok(()), "{length} bytes");
                }
            }
        }
        answered
    }

    /// The answer of a verb that was done.
    #[track_caller]
    pub(crate) fn done<A: Answer + std::fmt::Debug>(&self) -> A {
        match self.read::<A>() {
            Answered::Done(answer) => answer,
            Answered::Refused(refusal) => panic!("{refusal:?}"),
        }
    }

    /// Why the client has to ask again.
    #[track_caller]
    pub(crate) fn waits(&self) -> WhyWait {
        match self.refused() {
            Refusal::RetryAfter(told) => told.why,
            other => panic!("{other:?}"),
        }
    }

    #[track_caller]
    pub(crate) fn refused(&self) -> Refusal {
        match self.read::<azlin_wire::verbs::PingAnswer>() {
            Answered::Refused(refusal) => refusal,
            Answered::Done(_) => panic!("it was done"),
        }
    }
}

/// A node, its verbs, and somebody who signs credentials for it.
pub(crate) struct Bed {
    pub(crate) desk: Arc<Desk>,
    pub(crate) verbs: Verbs<Arc<Desk>>,
    pub(crate) authority: Authority,
}

impl Bed {
    pub(crate) fn new() -> Bed {
        Bed::with(Rules::STANDARD)
    }

    pub(crate) fn with(rules: Rules) -> Bed {
        Bed::over(rules, MemMeta::new())
    }

    /// The node starts again. It has its `meta.db`, and forgets whatever it had in memory.
    pub(crate) fn again(&self) -> Bed {
        Bed::over(Rules::STANDARD, Arc::clone(&self.desk.group))
    }

    fn over(rules: Rules, group: Arc<MemMeta>) -> Bed {
        let (desk, authority) = (Arc::new(Desk::over(group)), Authority::new());
        desk.around().keys.seed(&[
            Change::PutAnchors(authority.anchors(3)),
            Change::PutKeyEpoch(authority.key(KeyState::Active)),
        ]);
        Bed {
            verbs: Verbs::new(Arc::clone(&desk), Judge::new(), rules),
            desk,
            authority,
        }
    }

    /// Somebody new on a connection of his own.
    pub(crate) fn stranger(&self) -> (Guest, ExporterValue) {
        let mut exporter: ExporterValue = [0; 64];
        azlin_proto::random_bytes(&mut exporter);
        (
            self.verbs.enter(Link {
                exporter,
                from: HERE,
            }),
            exporter,
        )
    }

    /// A connection on which `person` has shown his credential.
    pub(crate) async fn guest(&self, person: &Person) -> Guest {
        let (guest, exporter) = self.stranger();
        let (got, after) = self.hello(&guest, &person.shows(exporter)).await;
        assert_eq!(got.status(), Status::Ok, "{got:?}");
        assert_eq!(after, After::Known);
        guest
    }

    /// Alice, who may do everything in her space.
    pub(crate) async fn alice(&self) -> Guest {
        let all = AppPerms::READ.union(AppPerms::WRITE);
        self.guest(&self.authority.app(ALICE, &[(HERS, all)])).await
    }

    /// Alice at her laptop. She may do everything in her space, and unlike an app she can put a new head there.
    pub(crate) async fn laptop(&self) -> Guest {
        let person = self.authority.device(ALICE);
        let yes = May::Yes(Yes {
            owner: Some(ALICE),
            space: Some(HERS),
            places: Places::default(),
        });
        {
            let mut around = self.desk.around();
            around.rights.insert(person.member, yes.clone());
            around.rights_of_the_leader.insert(person.member, yes);
        }
        let (guest, exporter) = self.stranger();
        let from = HelloFrom::Device(LAPTOP);
        let (got, after) = self.hello(&guest, &person.shows_as(from, exporter)).await;
        assert_eq!((got.status(), after), (Status::Ok, After::Known), "{got:?}");
        guest
    }

    pub(crate) async fn hello(&self, guest: &Guest, shown: &HelloBody) -> (Got, After) {
        let body = shown.encode().unwrap();
        self.ask_after(guest, hello(Caller::Known), &body, None)
            .await
    }

    pub(crate) async fn ask(
        &self,
        guest: &Guest,
        question: impl Into<Question>,
        body: &[u8],
    ) -> Got {
        self.ask_after(guest, question, body, None).await.0
    }

    /// Asks while the group is silent about something ([`Fault::Silent`]). As soon as the question has met that, the
    /// clock runs ahead to the next moment for which somebody waits: the end of the time that a client has.
    pub(crate) async fn ask_late(
        &self,
        guest: &Guest,
        question: impl Into<Question>,
        body: &[u8],
    ) -> Got {
        let ahead = async {
            self.desk.met_silence().await;
            tokio::time::pause();
        };
        let start = tokio::time::Instant::now();
        let (got, ()) = tokio::join!(self.ask(guest, question, body), ahead);
        assert!(start.elapsed() >= Rules::STANDARD.answer, "it did not wait");
        tokio::time::resume();
        got
    }

    /// Asks, with a body that may break off, and says what the door is to do with the connection.
    pub(crate) async fn ask_after(
        &self,
        guest: &Guest,
        question: impl Into<Question>,
        body: &[u8],
        breaks: Option<Broke>,
    ) -> (Got, After) {
        let question = question.into();
        let mut body = Given::of(body, breaks);
        let mut got = Got::default();
        let after = self
            .verbs
            .answer(guest, question, &mut body, &mut got)
            .await;
        (got, after)
    }

    /// The question that goes with these bytes, which are a piece of a file.
    pub(crate) fn put(&self, space: SpaceId, bytes: &[u8]) -> PackPut {
        let hash = pack_name(bytes);
        PackPut {
            space,
            pack: pack_id(&hash),
            length: ObjectLength::new(bytes.len() as u64).unwrap(),
            hash,
            map: self.desk.around().map.unwrap(),
            class: ObjectClass::Pack,
        }
    }

    /// The question that goes with these bytes, which are a part of the repository, such as an entry of its log.
    pub(crate) fn put_part(&self, space: SpaceId, bytes: &[u8]) -> PackPut {
        PackPut {
            class: ObjectClass::Repository,
            ..self.put(space, bytes)
        }
    }

    /// Sends a part of the repository of Alice, and gives it this name.
    pub(crate) async fn part(&self, guest: &Guest, name: &str, bytes: &[u8]) -> Got {
        let got = self.ask(guest, self.put_part(HERS, bytes), bytes).await;
        if got.status() != Status::Ok {
            return got;
        }
        let ask = commit(HERS, got.done::<PackPutAnswer>().upload, part(name));
        self.ask(guest, ask, b"").await
    }

    /// Sends a pack that has no name yet.
    pub(crate) async fn upload(&self, guest: &Guest, space: SpaceId, bytes: &[u8]) -> UploadId {
        let got = self.ask(guest, self.put(space, bytes), bytes).await;
        got.done::<PackPutAnswer>().upload
    }

    /// Sends a pack and gives it its own name.
    pub(crate) async fn store(
        &self,
        guest: &Guest,
        space: SpaceId,
        bytes: &[u8],
    ) -> (ObjectName, PackCommitAnswer) {
        let upload = self.upload(guest, space, bytes).await;
        let name = name_of(bytes);
        let ask = commit(space, upload, name.clone());
        let got = self.ask(guest, ask, b"").await;
        (name, got.done())
    }

    /// Deletes an object of Alice as the leader does it. Nobody looks at locks or at the head here.
    pub(crate) fn hide(&self, name: &ObjectName) {
        let place = Place::object(&ALICE, &HERS, name);
        let delete = RaftRequest::Delete {
            bucket: place.bucket().as_str().to_string(),
            key: place.key().to_string(),
            at: NOW as i64,
            if_match: None,
        };
        let said = self.desk.group.apply(&delete);
        assert!(matches!(said, RaftResponse::Deleted { .. }), "{said:?}");
    }

    /// Reads an object of Alice from its beginning to its end.
    pub(crate) async fn read(&self, guest: &Guest, name: &ObjectName) -> Got {
        self.ask(guest, get(name, 0, HowMuch::ToTheEnd), b"").await
    }
}

/// Asks for a part of an object of Alice.
pub(crate) fn get(name: &ObjectName, from: u64, much: HowMuch) -> ObjectGet {
    ObjectGet {
        space: HERS,
        object: name.clone().into(),
        from: ReadBytes::new(from).unwrap(),
        much,
    }
}

/// The name of a pack is made of its bytes.
pub(crate) fn name_of(bytes: &[u8]) -> ObjectName {
    let id = pack_id(&pack_name(bytes));
    ObjectName::Pack { id }
}

/// The name of a part of the repository.
pub(crate) fn part(name: &str) -> ObjectName {
    let name = RepositoryName::parse(name).unwrap();
    ObjectName::Repository { name }
}

/// The body of `head_set`: a head, the file of the repository that it names, and nothing that is free now. The node
/// cannot read any of it.
pub(crate) fn new_head(entry: &[u8], file: &ObjectName, bytes: &[u8]) -> NewHead {
    let needs = Named {
        name: file.clone(),
        hash: pack_name(bytes),
    };
    NewHead {
        entry: HeadBytes::new(entry.to_vec()).unwrap(),
        needs: List::new(vec![needs]).unwrap(),
        freed: List::new(vec![]).unwrap(),
    }
}

/// The body of an order such as `object_delete`. Whether it is signed and what it says is looked at by the registry, which
/// has its own tests.
pub(crate) fn record() -> Record {
    Record {
        text: RecordBytes::new(b"what somebody orders".to_vec()).unwrap(),
        signatures: Signatures::new(vec![1]).unwrap(),
        passkeys: List::new(vec![]).unwrap(),
    }
}

/// Asks for a name.
pub(crate) fn commit(space: SpaceId, upload: UploadId, name: ObjectName) -> PackCommit {
    PackCommit {
        space,
        upload,
        name,
    }
}

/// A pack as a device makes it, as far as somebody without its key can tell: a header that is right, and
/// `body` random bytes with a trailer behind them.
pub(crate) fn pack(body: u32) -> Vec<u8> {
    [
        &header(body)[..],
        &azlin_proto::random_vec(body as usize + TRAILER),
    ]
    .concat()
}

/// The length that the trailer of a pack with one piece can have.
pub(crate) const TRAILER: usize = 103;

pub(crate) fn header(body: u32) -> [u8; PackHeader::LEN] {
    let header = PackHeader {
        class: PackClass::Content,
        key_epoch: Epoch::new(1).unwrap(),
        chunk_count: 1,
        body_len: PackLen::new(body),
        pad_len: PackLen::ZERO,
    };
    header.to_bytes()
}

pub(crate) fn hello(caller: Caller) -> Hello {
    Hello {
        client: ClientVersion::new(1, 0, 0),
        platform: Platform::Linux,
        features: Features::empty(),
        map: HasMap::Never,
        caller,
    }
}
