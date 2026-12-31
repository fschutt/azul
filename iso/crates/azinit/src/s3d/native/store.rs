//! What the verbs need of the node, in one trait: the rows of the registry, the metadata group, the
//! disks, and the part of all of it that one account may use at a time. [`NodeStore`] is the node. The tests
//! have a second one, whose metadata group and disks they can take away.

use std::borrow::Cow;
use std::future::Future;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

use azlin_chain::{
    Signed as SignedPaper, SignedEnds, SpaceHead, TeamHead, TimeAnswer, TimeQuestion,
};
use azlin_known::{Read, Why};
use azlin_mesh::Id;
use azlin_proto::placement::sign::MapTrust;
use azlin_proto::raft::{ObjectMeta, QuotaCheck, RaftRequest, RaftResponse};
use azlin_proto::units::ByteSize;
use azlin_regbase::{AccountId, AnchorSet, LeaderTime, MetaGroupId, Place as PlaceInLog, SignerId};
use azlin_registry::check::SignedWith;
use azlin_registry::dispatch::team_log::{team_now, NoTeam};
use azlin_registry::dispatch::Checks;
use azlin_registry::keys::KeyStanding;
use azlin_registry::{RegistryRead, StoreError};
use azlin_wire::ids::NodeId;
use azlin_wire::refuse::Leader;
use azlin_wire::verbs::{Load, ObjectHealth, WhichObjects};
use bytes::Bytes;
use futures::Stream;
use tokio::sync::mpsc;

use super::account::Account;
use super::allowed::{By, May, Said, Seen, Whether};
use super::answer::Ended;
use super::limits::{Fair, Share};
use super::listed::{self, Row};
use super::names::{Bucket, Place, Shelf};
use super::on_disks::OnDisks;
use super::operator::Desks;
use super::pay::Prices;
use super::proofs::Proofs;
use crate::s3d::feed::Feed;
use crate::s3d::group_signs::GroupSigns;
use crate::s3d::map::Signed;
use crate::s3d::memory::cache::Reader;
use crate::s3d::memory::pressure::{Begin, Body};
use crate::s3d::meta::db::MetaError;
use crate::s3d::meta::registry::account;
use crate::s3d::meta::registry::issue::{AskedRefresh, Refreshed};
use crate::s3d::meta::registry::look::{self, Looked as LookedAt};
use crate::s3d::meta::registry::member::{AskedPaper, Paper};
use crate::s3d::meta::registry::right;
use crate::s3d::meta::registry::row::{AskedRow, RowSays};
use crate::s3d::meta::registry::visitors::{AskedVisit, Visited};
use crate::s3d::offsite::journal;
use crate::s3d::placed;
use crate::s3d::s3::limits::{
    mono_now, BucketRates, KeyLimits, KeySlot, Rates, WriteSlot, WriteSlots,
};
use crate::s3d::stored::{self, Stored, Wanted};
use crate::s3d::{datapath, Node, NodeError};

/// How long a question waits for a free place among the bodies that move at the same time. After that the
/// client goes to another node.
const TURN: Duration = Duration::from_secs(5);

/// Which way the bytes of a question go.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Way {
    In,
    Out,
}

/// Whether a question moves more than its header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Moves {
    /// An answer out of the database.
    Little,
    /// An object.
    Bytes,
}

/// What this node can do now, whoever asks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Standing {
    Works,
    /// It is about to stop: what is here is still read.
    Draining,
    /// The operator took it out of the cluster.
    Left,
}

/// An account asks faster than its share, for so many seconds more.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TooFast {
    pub seconds: u64,
}

/// The node, as the verbs see it.
///
/// The row of an object comes from the leader of the metadata group, whichever node was asked. So "there is no such object"
/// is the word of the group and not of a server that lags behind. For a list, and for rows of the registry, a handler asks
/// for [`Store::catch_up`] first.
pub trait Store: Send + Sync + 'static {
    /// One question. It counts for whom [`Store::enter`] is told until this is dropped.
    type Seat: Send + Sync + 'static;
    /// One body that moves. Its place is free again when this is dropped.
    type Turn: Send + Sync + 'static;

    /// The account, as this server has read it now. One that is closed is there and says so. `NotThere`: this server has
    /// read of none with this number. It can be one of another storage, or one that was made a second ago, so that says
    /// nothing against whoever asks.
    fn account(&self, account: &AccountId) -> impl Future<Output = Read<Account>> + Send;

    /// The metadata group that has the account. `NotThere`: see [`Store::account`].
    fn group_of(&self, account: &AccountId) -> impl Future<Output = Read<MetaGroupId>> + Send;

    fn standing(&self) -> Standing;

    /// Whether somebody may do something, by the rows that this server has read. That it cannot read them is
    /// `NotKnown`, and never a yes or a no.
    fn may(&self, whether: &Whether) -> impl Future<Output = Read<May>> + Send;

    /// The same, with the account that has what the question is about, from the same state. It is the one that the
    /// registry names: when Bob asks for a file of Anna, it is hers. `None`: he may not, it is about no account, or this
    /// server has not read of it.
    fn enters(
        &self,
        whether: &Whether,
    ) -> impl Future<Output = Read<(May, Option<Account>)>> + Send;

    /// The identity keys that vouch for credentials now: those of the newest signed map that this server or its registry has. As long as there
    /// is no map at all, [`AnchorSet::from`] says so.
    fn identity_keys(&self) -> impl Future<Output = Read<AnchorSet>> + Send;

    /// How the key `key` stands that has signed a credential, by the rows of this server and by the numbers that it keeps beside them.
    fn key_standing(
        &self,
        signed: SignedWith,
        key: SignerId,
    ) -> impl Future<Output = Read<KeyStanding>> + Send;

    /// Reads rows of the registry when somebody may see them. `whether` is looked up in the same state, so no answer is
    /// newer than the right to see it.
    fn look<T: Send + 'static>(
        &self,
        whether: &Whether,
        rows: impl FnOnce(&dyn RegistryRead) -> Result<T, StoreError> + Send + 'static,
    ) -> impl Future<Output = Read<Seen<T>>> + Send {
        self.look_with(whether, |view, _| rows(view))
    }

    /// The same, with the teams and the member lists that this server has in its memory. Without them each question about a
    /// list would read all of its entries again.
    fn look_with<T: Send + 'static>(
        &self,
        whether: &Whether,
        rows: impl FnOnce(&dyn RegistryRead, &Checks<'_>) -> Result<T, StoreError> + Send + 'static,
    ) -> impl Future<Output = Read<Seen<T>>> + Send;

    /// Reads as far as the leader of the metadata group has read now.
    fn catch_up(&self) -> impl Future<Output = Result<(), NodeError>> + Send;

    /// Writes beside the off-site copies who is out of an account, as far as it does not lie there yet. This server reads on first. When the
    /// storage comes back from an older copy, these people and devices stay out. A server without an off-site copy has nothing to write.
    fn tell_who_is_out(
        &self,
        account: &AccountId,
    ) -> impl Future<Output = Result<(), NodeError>> + Send;

    /// Has the leader of the metadata group answer a question for a new credential.
    fn refresh(
        &self,
        asked: AskedRefresh,
    ) -> impl Future<Output = Result<Refreshed, NodeError>> + Send;

    /// Has the leader of the metadata group sign a paper that says who somebody is in his account.
    fn assert_member(
        &self,
        asked: AskedPaper,
    ) -> impl Future<Output = Result<Paper, NodeError>> + Send;

    /// Has the leader of the metadata group answer somebody who has the address of a link.
    fn visit(&self, asked: AskedVisit) -> impl Future<Output = Result<Visited, NodeError>> + Send;

    /// The signed entries with which somebody lost a right or his account. `NotKnown`: this server cannot show them now. `NotThere`: nobody
    /// signed any, or there are more than a message holds.
    fn proof(&self, whether: &Whether) -> impl Future<Output = Read<Ended>> + Send;

    /// How far this server has read the team log of an account. `NotThere`: the log has no entry yet.
    fn stand(&self, account: &AccountId) -> impl Future<Output = Read<PlaceInLog>> + Send;

    /// The time, signed by the metadata group for this question.
    fn time(&self, question: TimeQuestion) -> impl Future<Output = Read<TimeAnswer>> + Send;

    /// The end of the member list of a space and of its files, signed by the metadata group. Whoever asks has read `head` from
    /// the same state as the rest of his answer. `NotKnown`: nobody can sign it now.
    fn space_head(
        &self,
        head: SpaceHead,
    ) -> impl Future<Output = Read<SignedPaper<SpaceHead>>> + Send;

    /// The same for the team log of an account.
    fn team_head(&self, head: TeamHead)
        -> impl Future<Output = Read<SignedPaper<TeamHead>>> + Send;

    /// The same for the ends of the logs of a space.
    fn log_ends(
        &self,
        table: SignedEnds,
    ) -> impl Future<Output = Read<SignedPaper<SignedEnds>>> + Send;

    /// The keys whose signature this server believes when it is about the map.
    fn map_keys(&self) -> MapTrust;

    /// The desks for the orders of the operator. `None`: this store has none.
    fn desks(&self) -> Option<&Desks>;

    /// What an account costs here, as this server has read it.
    fn prices(&self) -> Read<Arc<Prices>>;

    /// Tells the connections that `watch` what changes in the metadata group.
    fn feed(&self) -> &Arc<Feed>;

    /// The shares of the customers in the streams of news. Questions and bodies count in [`Shares`], as long as there is
    /// another door that takes from them too.
    fn fair(&self) -> &Fair;

    /// Who leads the metadata group, as far as this server knows.
    fn leader(&self) -> impl Future<Output = Leader> + Send;

    fn load(&self) -> Load;

    fn now(&self) -> LeaderTime;

    /// The signed map of the cluster.
    fn map(&self) -> Read<Arc<Signed>>;

    /// The signed list of the servers that somebody without a credential can ask.
    fn seeds(&self) -> Read<Arc<Signed>>;

    /// Counts one more question.
    ///
    /// # Errors
    /// Whoever it counts for has too many at the same time, or asked too many in the last seconds.
    fn enter(&self, who: &Share, moves: Moves) -> Result<Self::Seat, TooFast>;

    /// Counts bytes that came in or went out for somebody.
    fn charge(&self, who: &Share, bytes: ByteSize);

    /// Waits for a place among the bodies that move at the same time. `None`: there is none now, or the body of
    /// `size` is large and the node cannot read how much memory it has.
    fn turn(
        &self,
        who: &Share,
        way: Way,
        size: ByteSize,
    ) -> impl Future<Output = Option<Self::Turn>> + Send;

    /// The row of an object for somebody. The leader looks up whether he may see it in the state that the row comes from: this server can be
    /// behind him, and would show Bob a file that is newer than the entry that took him out.
    fn row_for(
        &self,
        whether: &Whether,
        place: &Place,
    ) -> impl Future<Output = Result<RowSays, NodeError>> + Send;

    /// The row of an object for the work of this server: whether an upload counted. It is not for telling anybody what lies there.
    fn row(
        &self,
        place: &Place,
    ) -> impl Future<Output = Result<Option<ObjectMeta>, NodeError>> + Send;

    /// The next objects of a shelf behind the key `after`, as this server has them ([`listed::page`]).
    fn page(
        &self,
        shelf: &Shelf,
        which: WhichObjects,
        after: Option<String>,
    ) -> impl Future<Output = Result<Vec<Row>, NodeError>> + Send;

    /// Writes `length` bytes to the disks. Nobody sees them before the entry of [`BodyWritten::put_request`][put]
    /// counts.
    ///
    /// [put]: crate::s3d::placed::BodyWritten::put_request
    fn write<B>(
        &self,
        bucket: &Bucket,
        quota: QuotaCheck,
        length: u64,
        body: B,
    ) -> impl Future<Output = Result<OnDisks, NodeError>> + Send
    where
        B: Stream<Item = Result<Bytes, NodeError>> + Unpin + Send;

    /// Asks the metadata group for a change that `by` wants.
    fn propose(
        &self,
        by: By,
        request: RaftRequest,
    ) -> impl Future<Output = Result<Said, NodeError>> + Send;

    /// Asks the servers which pieces of an object they have.
    fn stored(&self, object: &Wanted) -> impl Future<Output = Result<Stored, NodeError>> + Send;

    /// Asks the servers whether an object is whole. None of them signs for what it says.
    fn health(
        &self,
        object: &Wanted,
    ) -> impl Future<Output = Result<ObjectHealth, NodeError>> + Send;

    /// Gives up what was written and not committed.
    fn forget(&self, written: &OnDisks) -> impl Future<Output = ()> + Send;

    /// The bytes of an object from `from` up to and without `to`. Each piece was checked against its shards.
    /// When it ends before all of them came, the rest could not be read.
    fn bytes(
        &self,
        place: &Place,
        object: &ObjectMeta,
        from: u64,
        to: u64,
    ) -> mpsc::Receiver<Result<Bytes, NodeError>>;
}

/// What an account may use of the node at a time. The old door takes its part from the same ones, so a client
/// that uses both gets one share and not two.
#[derive(Clone, Copy)]
pub struct Shares {
    pub writes: &'static WriteSlots,
    pub reads: &'static WriteSlots,
    pub questions: &'static KeyLimits,
    pub rates: &'static BucketRates,
}

/// Under which name the counters of [`Shares`] know somebody. No bucket has a space in its name, so nobody is taken for a customer.
fn counted_as(who: &Share) -> Cow<'_, str> {
    match who {
        Share::Of(bucket) => Cow::Borrowed(bucket.as_str()),
        Share::VisitorsOf(bucket) => Cow::Owned(format!("visitors of {}", bucket.as_str())),
        Share::Network(from) => {
            let network = u128::from_be_bytes(from.to_bytes());
            Cow::Owned(format!("from {network:032x}"))
        }
    }
}

/// What a look into this server's copy of the registry says. "It could not be read" never becomes "it is not there".
fn read_of<T>(what: &str, read: Result<Option<T>, MetaError>) -> Read<T> {
    match read {
        Ok(Some(rows)) => Read::Known(rows),
        Ok(None) => Read::NotThere,
        Err(why) => {
            log::warn!(target: "azlin::native", "azlin/1: {what} cannot be read now: {why}");
            Read::NotKnown(Why::Unreadable)
        }
    }
}

/// The node itself.
pub struct NodeStore {
    node: Arc<Node>,
    shares: Shares,
    fair: Fair,
    feed: Arc<Feed>,
    signs: GroupSigns,
    proofs: Arc<Proofs>,
    desks: Desks,
}

impl NodeStore {
    #[must_use]
    pub fn new(node: Arc<Node>, shares: Shares, fair: Fair, feed: Arc<Feed>) -> NodeStore {
        let signs = GroupSigns::new(node.keys.clone());
        let desks = Desks::of(&node);
        NodeStore {
            node,
            shares,
            fair,
            feed,
            signs,
            proofs: Arc::new(Proofs::new()),
            desks,
        }
    }
}

impl Store for NodeStore {
    type Seat = KeySlot;
    type Turn = WriteSlot;

    async fn account(&self, account: &AccountId) -> Read<Account> {
        let read = account::account(&self.node.sm, *account, self.now()).await;
        read_of("an account", read)
    }

    async fn group_of(&self, account: &AccountId) -> Read<MetaGroupId> {
        let read = account::group_of(&self.node.sm, *account).await;
        read_of("which group has an account", read)
    }

    fn standing(&self) -> Standing {
        if self.node.control.removed() {
            Standing::Left
        } else if self.node.draining.load(Ordering::Relaxed) {
            Standing::Draining
        } else {
            Standing::Works
        }
    }

    async fn may(&self, whether: &Whether) -> Read<May> {
        match look::look_as(&self.node.sm, whether.clone(), self.now(), |_| Ok(())).await {
            Ok(LookedAt::Rows(yes, ())) => Read::Known(May::Yes(yes)),
            Ok(LookedAt::MayNot(may)) => Read::Known(may),
            Err(why) => {
                log::warn!(target: "azlin::native", "azlin/1: the registry cannot be read now: {why}");
                Read::NotKnown(Why::Unreadable)
            }
        }
    }

    async fn enters(&self, whether: &Whether) -> Read<(May, Option<Account>)> {
        let read = account::enters(&self.node.sm, whether.clone(), self.now()).await;
        read_of("a right", read.map(Some))
    }

    async fn identity_keys(&self) -> Read<AnchorSet> {
        match self.node.keys.identity_keys_now().await {
            Ok(keys) => Read::Known(keys),
            Err(why) => {
                log::warn!(target: "azlin::native", "azlin/1: which identity keys count cannot be read now: {why}");
                Read::NotKnown(Why::NoAnswer)
            }
        }
    }

    async fn key_standing(&self, signed: SignedWith, key: SignerId) -> Read<KeyStanding> {
        match self.node.keys.standing(signed, key, self.now()).await {
            Ok(standing) => Read::Known(standing),
            Err(why) => {
                log::warn!(target: "azlin::native", "azlin/1: how the key of a credential stands cannot be read now: {why}");
                Read::NotKnown(Why::NoAnswer)
            }
        }
    }

    async fn look_with<T: Send + 'static>(
        &self,
        whether: &Whether,
        rows: impl FnOnce(&dyn RegistryRead, &Checks<'_>) -> Result<T, StoreError> + Send + 'static,
    ) -> Read<Seen<T>> {
        match look::look_as_with(&self.node.sm, whether.clone(), self.now(), rows).await {
            Ok(LookedAt::Rows(_, rows)) => Read::Known(Seen::Answer(rows)),
            Ok(LookedAt::MayNot(may_not)) => Read::Known(Seen::MayNot(may_not)),
            Err(why) => {
                log::warn!(target: "azlin::native", "azlin/1: the registry cannot be read now: {why}");
                Read::NotKnown(Why::Unreadable)
            }
        }
    }

    async fn catch_up(&self) -> Result<(), NodeError> {
        look::catch_up(&self.node).await
    }

    async fn tell_who_is_out(&self, account: &AccountId) -> Result<(), NodeError> {
        look::catch_up(&self.node).await?;
        journal::tell(&self.node, *account).await
    }

    async fn refresh(&self, asked: AskedRefresh) -> Result<Refreshed, NodeError> {
        self.node.refresh(&asked).await
    }

    async fn assert_member(&self, asked: AskedPaper) -> Result<Paper, NodeError> {
        self.node.assert_member(&asked).await
    }

    async fn visit(&self, asked: AskedVisit) -> Result<Visited, NodeError> {
        self.node.visit(&asked).await
    }

    async fn proof(&self, whether: &Whether) -> Read<Ended> {
        self.proofs.of_an_end(self, &self.node.sm, whether).await
    }

    async fn stand(&self, account: &AccountId) -> Read<PlaceInLog> {
        let (account, now) = (*account, self.now());
        let read = look::look_with(&self.node.sm, move |rows, checks| {
            match team_now(rows, checks.teams, &account, now) {
                Ok(team) => Ok(team.head().map(|head| PlaceInLog {
                    seq: head.seq,
                    hash: head.hash,
                    restores: team.tip().epoch(),
                })),
                Err(NoTeam::NotBegun) => Ok(None),
                Err(NoTeam::Unreadable(why)) => Err(why),
            }
        });
        match read.await {
            Ok(Some(place)) => Read::Known(place),
            Ok(None) => Read::NotThere,
            Err(why) => {
                log::warn!(target: "azlin::native", "azlin/1: a team log cannot be read now: {why}");
                Read::NotKnown(Why::Unreadable)
            }
        }
    }

    async fn time(&self, question: TimeQuestion) -> Read<TimeAnswer> {
        let now = || async {
            match self.node.group_time().await {
                Ok(now) => Read::Known(now),
                Err(why) => {
                    log::info!(target: "azlin::native", "azlin/1: the leader of the metadata group does not say the time: {why}");
                    Read::NotKnown(Why::NoAnswer)
                }
            }
        };
        self.signs.time(question, now).await
    }

    async fn space_head(&self, head: SpaceHead) -> Read<SignedPaper<SpaceHead>> {
        self.signs.space_head(head).await
    }

    async fn team_head(&self, head: TeamHead) -> Read<SignedPaper<TeamHead>> {
        self.signs.team_head(head).await
    }

    async fn log_ends(&self, table: SignedEnds) -> Read<SignedPaper<SignedEnds>> {
        self.signs.log_ends(table).await
    }

    fn map_keys(&self) -> MapTrust {
        let map = self.node.control.map();
        // without a map no key counts
        map.map_or_else(MapTrust::default, |map| map.trust(&[]))
    }

    fn desks(&self) -> Option<&Desks> {
        Some(&self.desks)
    }

    fn prices(&self) -> Read<Arc<Prices>> {
        // nobody hands the signed list to this server yet
        Read::NotKnown(Why::NoAnswer)
    }

    fn feed(&self) -> &Arc<Feed> {
        &self.feed
    }

    fn fair(&self) -> &Fair {
        &self.fair
    }

    async fn leader(&self) -> Leader {
        let leader = self.node.raft.leader().await;
        let rows = self.node.control.get();
        let id = leader.and_then(|number| {
            let row = rows.snap.nodes.iter();
            let mut row = row.filter(|row| u64::try_from(row.id) == Ok(number));
            Id::parse(&row.next()?.mesh_id)
        });
        match id {
            Some(id) => Leader::Node {
                node: NodeId::from_bytes(*id.bytes()),
            },
            None => Leader::Electing,
        }
    }

    fn load(&self) -> Load {
        match self.node.pressure.begin(Body::NotSaid) {
            Begin::Yes => {}
            // it sends uploads away, whatever is free
            Begin::NotNow => return Load::Full,
        }
        match self.standing() {
            Standing::Left | Standing::Draining => Load::Full,
            Standing::Works => {
                let (free, all) = (self.shares.writes.free(), self.shares.writes.total());
                match free {
                    0 => Load::Full,
                    free if free.saturating_mul(2) < all => Load::Busy,
                    _ => Load::Free,
                }
            }
        }
    }

    fn now(&self) -> LeaderTime {
        LeaderTime::from_secs(u64::try_from(crate::util::now()).unwrap_or(0))
    }

    fn map(&self) -> Read<Arc<Signed>> {
        match self.node.control.map() {
            Some(map) => map.signed(),
            None => Read::NotThere,
        }
    }

    fn seeds(&self) -> Read<Arc<Signed>> {
        match self.node.control.map() {
            Some(map) => map.seeds(),
            None => Read::NotThere,
        }
    }

    fn enter(&self, who: &Share, moves: Moves) -> Result<KeySlot, TooFast> {
        let name = counted_as(who);
        let seat = self.shares.questions.try_enter(&name);
        let seat = seat.ok_or(TooFast { seconds: 1 })?;
        let state = self.node.control.get();
        let rates = Rates::parse(
            state.config("bucket_requests_per_sec"),
            state.config("bucket_bytes_per_sec"),
        );
        let bytes = matches!(moves, Moves::Bytes);
        match self.shares.rates.admit(&name, rates, mono_now(), bytes) {
            Ok(()) => Ok(seat),
            Err(seconds) => Err(TooFast { seconds }),
        }
    }

    fn charge(&self, who: &Share, bytes: ByteSize) {
        self.shares.rates.charge(&counted_as(who), bytes.get());
    }

    async fn turn(&self, who: &Share, way: Way, size: ByteSize) -> Option<WriteSlot> {
        let places = match (way, self.node.placed.get()) {
            (Way::In, Some(_)) => self.shares.writes,
            // This server has no shard disks, or they are not open yet. The client hears it before it sends its file, and goes to another one.
            (Way::In, None) => return None,
            (Way::Out, _) => self.shares.reads,
        };
        let name = counted_as(who);
        let place = tokio::time::timeout(TURN, places.acquire(&name));
        // policy: no place within the time is "none now", and the client is sent to another node
        let place = place.await.ok().flatten();
        match self.node.pressure.begin(Body::Of(size)) {
            Begin::Yes => place,
            Begin::NotNow => None,
        }
    }

    async fn row_for(&self, whether: &Whether, place: &Place) -> Result<RowSays, NodeError> {
        self.node.row_for(&AskedRow::of(whether, place)).await
    }

    async fn row(&self, place: &Place) -> Result<Option<ObjectMeta>, NodeError> {
        let bucket = place.bucket().as_str();
        self.node.meta_get(bucket, place.key(), false).await
    }

    async fn page(
        &self,
        shelf: &Shelf,
        which: WhichObjects,
        after: Option<String>,
    ) -> Result<Vec<Row>, NodeError> {
        let shelf = shelf.clone();
        let page = self
            .node
            .sm
            .read(move |db| listed::page(db, &shelf, which, after.as_deref()));
        page.await
            .map_err(|why| NodeError::Internal(why.to_string()))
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
        let (name, most) = (bucket.as_str(), ByteSize::new(length));
        let written = placed::write_body(
            &self.node,
            name,
            None,
            Some(length),
            quota,
            body,
            most,
            None,
        );
        match OnDisks::of(written.await?) {
            Ok(written) => Ok(written),
            Err(without_a_session) => {
                without_a_session.abort(&self.node).await;
                Err(NodeError::Unavailable(
                    "this server has no shard disks".to_string(),
                ))
            }
        }
    }

    async fn propose(&self, by: By, request: RaftRequest) -> Result<Said, NodeError> {
        let request = match by {
            By::Asker(whether) => right::asked(&whether, request),
            By::OwnWork => request,
        };
        Ok(match self.node.propose(request).await? {
            RaftResponse::RightGone => Said::RightGone,
            said => Said::Done(said),
        })
    }

    async fn stored(&self, object: &Wanted) -> Result<Stored, NodeError> {
        stored::ask(&self.node, object).await
    }

    async fn health(&self, object: &Wanted) -> Result<ObjectHealth, NodeError> {
        stored::health(&self.node, object).await
    }

    async fn forget(&self, written: &OnDisks) {
        written.body().abort(&self.node).await;
    }

    fn bytes(
        &self,
        place: &Place,
        object: &ObjectMeta,
        from: u64,
        to: u64,
    ) -> mpsc::Receiver<Result<Bytes, NodeError>> {
        let reader = Reader::Client {
            bucket: place.bucket().as_str().to_string(),
            key: place.key().to_string(),
        };
        datapath::read_stream(
            Arc::clone(&self.node),
            object.chunks.clone(),
            from,
            to,
            reader,
        )
    }
}
