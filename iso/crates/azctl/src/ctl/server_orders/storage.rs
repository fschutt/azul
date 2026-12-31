//! What azctl asks of the storage on one server, with the answer that belongs to each question.
//!
//! *Example:* `ops.disks_of(&server)` gives [`StoreOrder::Disks`] and gets a [`DisksDoc`]. An answer that belongs to another order is an error, and never
//! an empty list.

use std::sync::Arc;
use std::time::{Duration, Instant};

use azinit::contract::orders::pieces::{Chunks, Groups, PiecesDone, PiecesOrder};
use azinit::contract::orders::{BurnIn, StoreDone, StoreOrder, Ticket};
use azlin_client::NotDone;
use azlin_orders::send::Way;
use azlin_orders::{Ended, Refusal};
use azlin_proto::admin_doc::{
    AllowDowngradeRequest, BurnInAborting, BurnInAnswer, DiskLifeDoc, DiskRescan, DisksDoc,
    KeyRequest, NodeAdminStatus, OffsiteLocate, OffsiteStatus, PgDiskList, PgDiskRequest,
    PgObjectDoc,
};
use azlin_proto::control::Node;
use azlin_proto::pghealth::{NodeCheck, PgHealth};
use azlin_proto::placement::locate::ChunkWhere;
use serde_json::Value;
use tokio::sync::Mutex;

use super::{done, not_known, odd, words, AtDesk, Orders};
use crate::ctl::ops::Ops;
use crate::ctl::signed::Signed;
use crate::ctl::{map, out};

/// The way to the servers that one command uses for all its orders. The first one opens it.
#[derive(Default)]
pub(crate) struct Open(Mutex<Option<Arc<Orders>>>);

impl Ops {
    /// The way to the servers, with `server` among them.
    ///
    /// # Errors
    /// As [`Orders::open`], or the signed map has no such server.
    async fn orders_with(&self, server: i64) -> anyhow::Result<Arc<Orders>> {
        let mut open = self.orders.0.lock().await;
        if let Some(orders) = open
            .as_ref()
            .filter(|orders| orders.numbered(server).is_ok())
        {
            return Ok(Arc::clone(orders));
        }
        // the server can have come into the map since the last order
        let cluster = map::own_issuer(&self.env)?.cluster.to_string();
        let orders = Arc::new(Orders::open(&self.ctl, &self.env, &cluster).await?);
        orders.numbered(server)?;
        Ok(Arc::clone(open.insert(orders)))
    }

    /// Gives the storage on `n` an order and waits for its end.
    ///
    /// # Errors
    /// It was not carried out, or nobody knows. The text says which of the two.
    pub(crate) async fn store(
        &self,
        n: &Signed<Node>,
        order: StoreOrder,
    ) -> anyhow::Result<StoreDone> {
        let orders = self.orders_with(n.id).await?;
        let server = orders.numbered(n.id)?;
        orders.store(server, order, Vec::new()).await
    }

    /// Gives an order and takes out of its answer what belongs to it. `its` says `None` to the answer of another order.
    async fn asked<T>(
        &self,
        n: &Signed<Node>,
        order: StoreOrder,
        its: impl FnOnce(StoreDone) -> Option<T>,
    ) -> anyhow::Result<T> {
        its(self.store(n, order).await?).ok_or_else(|| odd(&n.name))
    }

    /// The same for an order about the pieces on its disks.
    async fn pieces<T>(
        &self,
        n: &Signed<Node>,
        order: PiecesOrder,
        its: impl FnOnce(PiecesDone) -> Option<T>,
    ) -> anyhow::Result<T> {
        let its = |done| match done {
            StoreDone::Pieces(done) => its(done),
            _ => None,
        };
        self.asked(n, StoreOrder::Pieces(order), its).await
    }
}

// What each of these gives back when it fails is what `Ops::store` gives back.
impl Ops {
    /// How the server is.
    ///
    /// # Errors
    /// It does not answer, or it takes no order of this computer.
    pub async fn node_status(&self, n: &Signed<Node>) -> anyhow::Result<NodeAdminStatus> {
        let its = |done| match done {
            StoreDone::Status(status) => Some(*status),
            _ => None,
        };
        self.asked(n, StoreOrder::Status, its).await
    }

    /// The newest lines of its log.
    pub(crate) async fn newest_log(&self, n: &Signed<Node>) -> anyhow::Result<String> {
        let its = |done| match done {
            StoreDone::Logs { lines } => Some(lines),
            _ => None,
        };
        self.asked(n, StoreOrder::Logs, its).await
    }

    /// The server takes no new writes from now on. What is there is still read.
    pub(crate) async fn drain(&self, n: &Signed<Node>) -> anyhow::Result<()> {
        let its = |done| matches!(done, StoreDone::Drains).then_some(());
        self.asked(n, StoreOrder::Drain, its).await
    }

    /// It takes writes again.
    pub(crate) async fn undrain(&self, n: &Signed<Node>) -> anyhow::Result<()> {
        let its = |done| matches!(done, StoreDone::Serves).then_some(());
        self.asked(n, StoreOrder::Undrain, its).await
    }

    /// It may go back to an older release, with a permission that a release key signed.
    pub(crate) async fn allow_downgrade(
        &self,
        n: &Signed<Node>,
        with: AllowDowngradeRequest,
    ) -> anyhow::Result<()> {
        let its = |done| matches!(done, StoreDone::DowngradeAllowed { .. }).then_some(());
        self.asked(n, StoreOrder::AllowDowngrade(with), its).await
    }

    // ---- its disks ----

    /// The disks that hold data.
    pub(crate) async fn disks_of(&self, n: &Signed<Node>) -> anyhow::Result<DisksDoc> {
        let its = |done| match done {
            StoreDone::Disks(disks) => Some(disks),
            _ => None,
        };
        self.asked(n, StoreOrder::Disks, its).await
    }

    /// It begins to move the pieces of a disk to its other disks.
    pub(crate) async fn evacuate(&self, n: &Signed<Node>, label: &str) -> anyhow::Result<()> {
        let its = |done| matches!(done, StoreDone::Evacuates).then_some(());
        let label = label.to_string();
        self.asked(n, StoreOrder::EvacuateDisk { label }, its).await
    }

    /// It begins to spread its pieces over its disks evenly.
    pub(crate) async fn rebalance(&self, n: &Signed<Node>) -> anyhow::Result<()> {
        let its = |done| matches!(done, StoreDone::Rebalances).then_some(());
        self.asked(n, StoreOrder::RebalanceDisks, its).await
    }

    /// It looks for disks that were put in while it ran.
    pub(crate) async fn look_for_disks(&self, n: &Signed<Node>) -> anyhow::Result<DiskRescan> {
        let its = |done| match done {
            StoreDone::Found(found) => Some(found),
            _ => None,
        };
        self.asked(n, StoreOrder::LookForDisks, its).await
    }

    /// How its disks do, and every test of a new one.
    pub(crate) async fn disk_lives(&self, n: &Signed<Node>) -> anyhow::Result<DiskLifeDoc> {
        let its = |done| match done {
            StoreDone::DiskLives(lives) => Some(lives),
            _ => None,
        };
        self.asked(n, StoreOrder::DiskLives, its).await
    }

    /// It begins to test a new disk. What was on the disk is gone.
    pub(crate) async fn burn_in(
        &self,
        n: &Signed<Node>,
        disk: BurnIn,
    ) -> anyhow::Result<BurnInAnswer> {
        let its = |done| match done {
            StoreDone::BurnsIn(answer) => Some(answer),
            _ => None,
        };
        self.asked(n, StoreOrder::BurnIn(disk), its).await
    }

    pub(crate) async fn stop_burn_in(
        &self,
        n: &Signed<Node>,
        disk: &str,
    ) -> anyhow::Result<BurnInAborting> {
        let its = |done| match done {
            StoreDone::BurnInStops(answer) => Some(answer),
            _ => None,
        };
        let disk = disk.to_string();
        self.asked(n, StoreOrder::StopBurnIn { disk }, its).await
    }

    // ---- the copy in another place ----

    /// How the copy does.
    pub(crate) async fn offsite_of(&self, n: &Signed<Node>) -> anyhow::Result<OffsiteStatus> {
        let its = |done| match done {
            StoreDone::Offsite(status) => Some(*status),
            _ => None,
        };
        self.asked(n, StoreOrder::Offsite, its).await
    }

    /// Whether the copy has the newest version of an object.
    pub(crate) async fn offsite_has(
        &self,
        n: &Signed<Node>,
        object: KeyRequest,
    ) -> anyhow::Result<OffsiteLocate> {
        let its = |done| match done {
            StoreDone::OffsiteHas(answer) => Some(answer),
            _ => None,
        };
        self.asked(n, StoreOrder::OffsiteLocate(object), its).await
    }

    /// Chunks of an object that no longer read come back out of the copy.
    pub(crate) async fn offsite_repair(
        &self,
        n: &Signed<Node>,
        object: KeyRequest,
    ) -> anyhow::Result<Value> {
        let its = |done| match done {
            StoreDone::OffsiteRepaired { object } => Some(object),
            _ => None,
        };
        self.asked(n, StoreOrder::OffsiteRepair(object), its).await
    }

    /// All files begin to come back out of the copy.
    pub(crate) async fn offsite_restore(&self, n: &Signed<Node>) -> anyhow::Result<()> {
        let its = |done| matches!(done, StoreDone::Restores).then_some(());
        self.asked(n, StoreOrder::OffsiteRestore, its).await
    }

    // ---- the pieces on its disks ----

    /// How many groups of pieces are whole, and what is being copied.
    pub(crate) async fn pieces_health(&self, n: &Signed<Node>) -> anyhow::Result<PgHealth> {
        let its = |done| match done {
            PiecesDone::Health(health) => Some(*health),
            _ => None,
        };
        self.pieces(n, PiecesOrder::Health, its).await
    }

    /// It reads the pieces of some chunks and compares them.
    pub(crate) async fn check_pieces(
        &self,
        n: &Signed<Node>,
        groups: Groups,
        chunks: Chunks,
    ) -> anyhow::Result<NodeCheck> {
        let its = |done| match done {
            PiecesDone::Checked(check) => Some(*check),
            _ => None,
        };
        let order = PiecesOrder::Check { groups, chunks };
        self.pieces(n, order, its).await
    }

    /// Where the pieces of a chunk are, by the server that looks after them.
    pub(crate) async fn where_is(
        &self,
        n: &Signed<Node>,
        chunk: String,
    ) -> anyhow::Result<ChunkWhere> {
        let its = |done| match done {
            PiecesDone::At(places) => Some(places),
            _ => None,
        };
        self.pieces(n, PiecesOrder::Where { chunk }, its).await
    }

    /// The chunks of an object.
    pub(crate) async fn chunks_of(
        &self,
        n: &Signed<Node>,
        object: KeyRequest,
    ) -> anyhow::Result<PgObjectDoc> {
        let its = |done| match done {
            PiecesDone::OfObject(object) => Some(object),
            _ => None,
        };
        self.pieces(n, PiecesOrder::OfObject(object), its).await
    }

    /// The pieces on a disk, a page of them.
    pub(crate) async fn pieces_on(
        &self,
        n: &Signed<Node>,
        page: PgDiskRequest,
    ) -> anyhow::Result<PgDiskList> {
        let its = |done| match done {
            PiecesDone::OnDisk(list) => Some(list),
            _ => None,
        };
        self.pieces(n, PiecesOrder::OnDisk(page), its).await
    }

    /// Gives an order about the pieces, for somebody who shows the answer and does not look into it.
    pub(crate) async fn tell(
        &self,
        n: &Signed<Node>,
        order: PiecesOrder,
    ) -> anyhow::Result<PiecesDone> {
        self.pieces(n, order, Some).await
    }
}

/// How long azctl asks for the end of an order that goes on.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Patience {
    pub most: Duration,
    /// Between two questions.
    pub pause: Duration,
}

impl Patience {
    /// A check of all pieces in many groups takes some minutes.
    pub(crate) const STANDARD: Patience = Patience {
        most: Duration::from_secs(15 * 60),
        pause: Duration::from_secs(2),
    };
}

/// Gives this desk of the storage an order. When the order goes on after its first answer, azctl asks until it has ended.
///
/// # Errors
/// As [`Ops::store`].
pub(crate) async fn carry_out<W>(
    desk: &mut AtDesk<W>,
    order: StoreOrder,
    file: Vec<u8>,
    patience: Patience,
) -> anyhow::Result<StoreDone>
where
    W: Way<Error = NotDone> + Clone + Send + 'static,
{
    match desk.order(order, file).await? {
        Ended::Done(StoreDone::GoesOn(ticket)) => end_of(desk, ticket, patience).await,
        ended => done(desk.name(), ended),
    }
}

async fn end_of<W>(
    desk: &mut AtDesk<W>,
    ticket: Ticket,
    patience: Patience,
) -> anyhow::Result<StoreDone>
where
    W: Way<Error = NotDone> + Clone + Send + 'static,
{
    let until = Instant::now() + patience.most;
    loop {
        tokio::time::sleep(patience.pause).await;
        let asked = desk.order(StoreOrder::HowItEnded(ticket), Vec::new()).await;
        let last = match asked {
            Ok(Ended::Done(StoreDone::GoesOn(_))) => "it goes on".to_string(),
            // the question got lost or has to wait, and the order goes on all the same
            Ok(Ended::NotKnown(_)) => "no answer came".to_string(),
            Ok(Ended::Refused(Refusal::Busy)) => "it is busy".to_string(),
            // another computer gives it orders at the same time and was faster twice
            Ok(Ended::Refused(Refusal::Used { .. })) => "it listens to somebody else".to_string(),
            Err(why) => why.to_string(),
            // the server started again, and with it went what the order was doing
            Ok(Ended::Done(StoreDone::NoSuchTicket)) => return Err(not_known(desk.name())),
            // the server refuses the question, and that says nothing about the order. *Example:* the disk with the numbers of its orders fails while
            // the order runs
            Ok(Ended::Refused(why)) => {
                return Err(out::err(
                    out::UNREACHABLE,
                    format!(
                        "{}: the order began, and nobody knows how it ended, because the server does not answer the question any more: {}. Look at the server before you give the order again",
                        desk.name(),
                        words(&why)
                    ),
                ));
            }
            Ok(ended) => return done(desk.name(), ended),
        };
        if Instant::now() >= until {
            return Err(out::err(
                out::UNREACHABLE,
                format!(
                    "{}: the order had not ended after {} minutes ({last}). It goes on by itself. Look at the server before you give it again",
                    desk.name(),
                    patience.most.as_secs() / 60
                ),
            ));
        }
    }
}

#[cfg(test)]
#[path = "storage_tests.rs"]
mod tests;
