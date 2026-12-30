//! What the verbs need of the node, in one trait: the rows of the control database, the metadata group, the
//! disks, and the part of all of it that one account may use at a time. [`NodeStore`] is the node. The tests
//! have a second one, whose metadata group and disks they can take away.

use std::future::Future;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

use azlin_known::{Read, Why};
use azlin_proto::raft::{ListPage, ObjectMeta, QuotaCheck, RaftRequest, RaftResponse};
use azlin_proto::units::ByteSize;
use azlin_regbase::LeaderTime;
use azlin_wire::verbs::Load;
use bytes::Bytes;
use futures::Stream;
use tokio::sync::mpsc;

use super::account::{Account, Around, Home, Move};
use super::names::{Bucket, Place, Shelf};
use super::room::Used;
use crate::s3d::control::Looked;
use crate::s3d::map::Signed;
use crate::s3d::memory::cache::Reader;
use crate::s3d::placed::{self, BodyWritten};
use crate::s3d::s3::limits::{
    mono_now, BucketRates, KeyLimits, KeySlot, Rates, WriteSlot, WriteSlots,
};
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
    /// It has not heard from the control database for so long that an account may have been closed
    /// meanwhile. It reads and does not write.
    RowsTooOld,
}

/// An account asks faster than its share, for so many seconds more.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TooFast {
    pub seconds: u64,
}

/// The node, as the verbs see it.
///
/// What it reads of objects comes from the leader of the metadata group, whichever node was asked. So "there is
/// no such object" is the word of the group and not of a server that lags behind.
pub trait Store: Send + Sync + 'static {
    /// One question of an account. It counts until this is dropped.
    type Seat: Send + Sync + 'static;
    /// One body that moves. Its place is free again when this is dropped.
    type Turn: Send + Sync + 'static;

    /// The account that has this bucket. One that was deleted is there, and closed ([`Account::of`]). `NotThere`: this
    /// node has no row for it. It can be an account of another cluster, or one that was made a second ago, so that says
    /// nothing against whoever asks.
    fn account(&self, bucket: &Bucket) -> Read<Account>;

    /// Asks the control database once more, for example for an account that was made a second ago. The answer says
    /// whether it could be asked.
    fn look_again(&self) -> impl Future<Output = Looked> + Send;

    fn standing(&self) -> Standing;

    fn load(&self) -> Load;

    fn now(&self) -> LeaderTime;

    /// The signed map of the cluster.
    fn map(&self) -> Read<Arc<Signed>>;

    /// The signed list of the servers that somebody without a credential can ask.
    fn seeds(&self) -> Read<Arc<Signed>>;

    /// Counts one more question of an account.
    ///
    /// # Errors
    /// It has too many at the same time, or asked too many in the last seconds.
    fn enter(&self, bucket: &Bucket, moves: Moves) -> Result<Self::Seat, TooFast>;

    /// Counts bytes that came in or went out for an account.
    fn charge(&self, bucket: &Bucket, bytes: ByteSize);

    /// Waits for a place among the bodies that move at the same time. `None`: there is none now.
    fn turn(&self, bucket: &Bucket, way: Way) -> impl Future<Output = Option<Self::Turn>> + Send;

    fn used(&self, bucket: &Bucket) -> impl Future<Output = Result<Used, NodeError>> + Send;

    fn row(
        &self,
        place: &Place,
    ) -> impl Future<Output = Result<Option<ObjectMeta>, NodeError>> + Send;

    /// The next objects of a shelf, after the key `after`.
    fn page(
        &self,
        shelf: &Shelf,
        after: Option<&str>,
        most: u32,
    ) -> impl Future<Output = Result<ListPage, NodeError>> + Send;

    /// Writes `length` bytes to the disks. Nobody sees them before the entry of [`BodyWritten::put_request`]
    /// counts.
    fn write<B>(
        &self,
        bucket: &Bucket,
        quota: QuotaCheck,
        length: u64,
        body: B,
    ) -> impl Future<Output = Result<BodyWritten, NodeError>> + Send
    where
        B: Stream<Item = Result<Bytes, NodeError>> + Unpin + Send;

    fn propose(
        &self,
        request: RaftRequest,
    ) -> impl Future<Output = Result<RaftResponse, NodeError>> + Send;

    /// Gives up what was written and not committed.
    fn forget(&self, written: &BodyWritten) -> impl Future<Output = ()> + Send;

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

/// The node itself.
pub struct NodeStore {
    node: Arc<Node>,
    shares: Shares,
}

impl NodeStore {
    #[must_use]
    pub fn new(node: Arc<Node>, shares: Shares) -> NodeStore {
        NodeStore { node, shares }
    }
}

impl Store for NodeStore {
    type Seat = KeySlot;
    type Turn = WriteSlot;

    fn account(&self, bucket: &Bucket) -> Read<Account> {
        let state = self.node.control.get();
        if state.snap.block.is_none() {
            // it has not heard from the control database since its start
            return Read::NotKnown(Why::NoAnswer);
        }
        let name = bucket.as_str();
        match state.bucket(name) {
            None => Read::NotThere,
            Some(row) => {
                let around = Around {
                    home: if state.snap.moved_away(name) {
                        Home::Elsewhere
                    } else {
                        Home::Here
                    },
                    moves: if state.snap.move_frozen(name, row.block_id) {
                        Move::Runs
                    } else {
                        Move::No
                    },
                    frozen_at: state.frozen_bytes(name).map(ByteSize::new),
                };
                Read::Known(Account::of(row, around, self.now()))
            }
        }
    }

    async fn look_again(&self) -> Looked {
        self.node.control.refresh_now().await
    }

    fn standing(&self) -> Standing {
        if self.node.control.removed() {
            Standing::Left
        } else if self.node.draining.load(Ordering::Relaxed) {
            Standing::Draining
        } else if self.node.control.is_fresh() {
            Standing::Works
        } else {
            Standing::RowsTooOld
        }
    }

    fn load(&self) -> Load {
        match self.standing() {
            Standing::Left | Standing::Draining => Load::Full,
            Standing::Works | Standing::RowsTooOld => {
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

    fn enter(&self, bucket: &Bucket, moves: Moves) -> Result<KeySlot, TooFast> {
        let name = bucket.as_str();
        let seat = self.shares.questions.try_enter(name);
        let seat = seat.ok_or(TooFast { seconds: 1 })?;
        let state = self.node.control.get();
        let rates = Rates::parse(
            state.config("bucket_requests_per_sec"),
            state.config("bucket_bytes_per_sec"),
        );
        let bytes = matches!(moves, Moves::Bytes);
        match self.shares.rates.admit(name, rates, mono_now(), bytes) {
            Ok(()) => Ok(seat),
            Err(seconds) => Err(TooFast { seconds }),
        }
    }

    fn charge(&self, bucket: &Bucket, bytes: ByteSize) {
        self.shares.rates.charge(bucket.as_str(), bytes.get());
    }

    async fn turn(&self, bucket: &Bucket, way: Way) -> Option<WriteSlot> {
        let places = match way {
            Way::In => self.shares.writes,
            Way::Out => self.shares.reads,
        };
        let place = tokio::time::timeout(TURN, places.acquire(bucket.as_str()));
        // policy: no place within the time is "none now", and the client is sent to another node
        place.await.ok().flatten()
    }

    async fn used(&self, bucket: &Bucket) -> Result<Used, NodeError> {
        let used = self.node.quota_used(bucket.as_str()).await;
        used.map_err(|why| NodeError::Internal(why.to_string()))
    }

    async fn row(&self, place: &Place) -> Result<Option<ObjectMeta>, NodeError> {
        let bucket = place.bucket().as_str();
        self.node.meta_get(bucket, place.key(), false).await
    }

    async fn page(
        &self,
        shelf: &Shelf,
        after: Option<&str>,
        most: u32,
    ) -> Result<ListPage, NodeError> {
        let bucket = shelf.bucket().as_str();
        let page = self
            .node
            .meta_list(bucket, shelf.prefix(), None, after, most);
        page.await
    }

    async fn write<B>(
        &self,
        bucket: &Bucket,
        quota: QuotaCheck,
        length: u64,
        body: B,
    ) -> Result<BodyWritten, NodeError>
    where
        B: Stream<Item = Result<Bytes, NodeError>> + Unpin + Send,
    {
        let (name, most) = (bucket.as_str(), ByteSize::new(length));
        placed::write_body(
            &self.node,
            name,
            None,
            Some(length),
            quota,
            body,
            most,
            None,
        )
        .await
    }

    async fn propose(&self, request: RaftRequest) -> Result<RaftResponse, NodeError> {
        self.node.propose(request).await
    }

    async fn forget(&self, written: &BodyWritten) {
        written.abort(&self.node).await;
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
