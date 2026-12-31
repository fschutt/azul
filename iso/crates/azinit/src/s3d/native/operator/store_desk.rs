//! The desk of the storage: what the operator tells this program itself.
//!
//! The order is carried out on a thread of its own, because `azlin_orders` reads and writes files and waits for them.

use std::fs::DirBuilder;
use std::io::{self, Cursor};
use std::os::unix::fs::DirBuilderExt as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

use azlin_known::Read;
use azlin_links::PublicLinkId;
use azlin_mesh::Id;
use azlin_orders::server::{
    kernel, Again, Carried, CarriedBy, Desk as AtDesk, FileOf, NotAgain, Place, Right, Work,
};
use azlin_orders::{Does, HexBytes, Left, OrderSet as _, Zeroizing};
use azlin_proto::admin_doc::KeyRequest;
use azlin_regbase::AccountId;
use azlin_registry::dispatch::links::look::find;
use azlin_registry::RegistryRead;
use azlin_wire::ids::DeskSalt;
use azlin_wire::limits::{NODE_ANSWER_MOST, NODE_ORDER_FILE_MOST};
use azlin_wire::verbs::{AskedLink, OrderDesk};
use futures::future::BoxFuture;
use futures::FutureExt as _;
use tokio::runtime::Handle;

use super::super::answer::Refused;
use super::super::between::Body;
use super::later::{broke_off, End, Later, Stands};
use super::pieces::pieces;
use super::{Asks, Signed};
use crate::contract::orders::desk::{Desk, NoDesk, ThisNode, Timer};
use crate::contract::orders::{
    BurnIn, ItsAccount, ItsPaper, ListCame, MapCame, NewDisk, PapersCame, Retained, StoreDone,
    StoreNo, StoreOrder,
};
use crate::s3d::admin::AdminError;
use crate::s3d::map::Offered;
use crate::s3d::meta::registry::look;
use crate::s3d::papers::{Bundle, TakenList};
use crate::s3d::raft::stops_door;
use crate::s3d::{disklife, disks, offsite, pg, repair, status, Node};

/// What this program does when the operator says so. The node stands behind it, and in the tests a list of what was asked.
pub trait Works: Send + Sync + 'static {
    /// `file` is empty when the order has none.
    fn carry_out(
        &self,
        order: StoreOrder,
        file: Zeroizing<Vec<u8>>,
    ) -> BoxFuture<'_, Result<StoreDone, StoreNo>>;
}

pub(super) struct StoreDesk {
    folder: PathBuf,
    server: Id,
    works: Arc<dyn Works>,
    /// After this time an order goes on without its answer.
    waits: Duration,
    later: Arc<Later>,
}

fn open(folder: &Path, server: Id) -> Result<Desk, NoDesk> {
    match DirBuilder::new().mode(0o700).create(folder) {
        Ok(()) => {}
        Err(why) if why.kind() == io::ErrorKind::AlreadyExists => {}
        Err(_) => return Err(NoDesk::Folder),
    }
    Desk::open::<StoreOrder>(folder, kernel::user(), server, OrderDesk::Store)
}

impl StoreDesk {
    pub(super) fn new(
        folder: PathBuf,
        server: Id,
        works: Arc<dyn Works>,
        waits: Duration,
    ) -> StoreDesk {
        StoreDesk {
            folder,
            server,
            works,
            waits,
            later: Arc::default(),
        }
    }

    pub(super) async fn salt(&self) -> Result<DeskSalt, Refused> {
        let (folder, server) = (self.folder.clone(), self.server);
        let read = tokio::task::spawn_blocking(move || open(&folder, server)?.salt()).await;
        Ok(read.map_err(|_| Refused::NotReadable)??)
    }

    /// Carries the order out, and gives its answer. The file of the order is `file` bytes long, and is taken from `body` when the order was found
    /// good.
    pub(super) async fn order(
        &self,
        order: Signed,
        asks: Asks,
        body: &mut impl Body,
        file: u64,
    ) -> Result<String, Refused> {
        let (folder, server) = (self.folder.clone(), self.server);
        let mut work = StoreWork {
            works: Arc::clone(&self.works),
            runtime: Handle::current(),
            waits: self.waits,
            later: Arc::clone(&self.later),
        };
        let (rest, client) = pieces();
        let job = tokio::task::spawn_blocking(move || {
            let desk = open(&folder, server)?;
            let machine = ThisNode {
                connected: asks.began,
                // it is asked only when a change has to go back
                boot: Read::NotThere,
                timer: Timer::Nobody,
            };
            let mut input = io::Read::chain(Cursor::new(order.0), rest);
            let answer = desk.order(&mut work, &machine, &asks.trust, asks.now, &mut input);
            Ok(answer.line())
        });
        let line: Result<Option<String>, NoDesk> = client.serve(body, file, job).await?;
        line?.ok_or(Refused::NotReadable)
    }
}

/// The program of this desk, as `azlin_orders` wants it.
struct StoreWork {
    works: Arc<dyn Works>,
    runtime: Handle,
    waits: Duration,
    later: Arc<Later>,
}

/// No order of this desk makes a change that goes back by itself.
#[derive(serde::Serialize, serde::Deserialize)]
enum Never {}

impl Again for StoreWork {
    type Again = Never;

    fn again(&mut self, what: &Never, _: &Place) -> Result<(), NotAgain> {
        match *what {}
    }
}

/// The room for what an order answers. Some words of the frame stand around it.
const DONE_MOST: usize = (NODE_ANSWER_MOST as usize) - 4096;

/// The lines of the log are the only answer that is cut to its room.
const LOG_MOST: usize = DONE_MOST - 1024;

impl Work for StoreWork {
    type Orders = StoreOrder;

    const FILE_MOST: u64 = NODE_ORDER_FILE_MOST;

    /// This program runs without any right.
    fn rights(_: &StoreOrder) -> &'static [Right] {
        &[]
    }

    fn carry_out(&mut self, order: StoreOrder, desk: &mut AtDesk<'_, Self>) -> CarriedBy<Self> {
        if let StoreOrder::HowItEnded(ticket) = order {
            return match self.later.look(ticket) {
                Stands::Goes => Carried::Done(StoreDone::GoesOn(ticket)),
                Stands::Ended(does, end) => carried(does, end),
                Stands::NotHere => Carried::No(StoreNo::NotThere {
                    why: "this server does not know the order any more. It has perhaps started again since, so look how it is".into(),
                }),
            };
        }
        let does = order.does();
        let file = match desk.file() {
            FileOf::Nothing => Zeroizing::new(Vec::new()),
            FileOf::Here(file) => match file.whole() {
                Ok(whole) => whole,
                Err(why) => return Carried::No(failed(format!("the file of the order: {why}"))),
            },
        };
        let works = Arc::clone(&self.works);
        let job = async move { works.carry_out(order, file).await };
        let mut job = self.runtime.spawn(job);
        let waits = self.waits;
        let soon = async { tokio::time::timeout(waits, &mut job).await };
        match self.runtime.block_on(soon) {
            Ok(end) => carried(does, end.unwrap_or_else(|_| Err(broke_off()))),
            Err(_) => match self.later.keep(does, job) {
                Some(ticket) => Carried::Done(StoreDone::GoesOn(ticket)),
                None => Carried::NotSeen,
            },
        }
    }
}

/// What the operator hears about the end of an order.
fn carried(does: Does, end: End) -> Carried<StoreDone, StoreNo> {
    let done = match end {
        Ok(done) => done,
        Err(why @ StoreNo::Failed { .. }) if does == Does::Changes => {
            let left = Left::NotKnown;
            return Carried::Stopped { why, left };
        }
        Err(why) => return Carried::No(why),
    };
    let length = serde_json::to_vec(&done).map_or(usize::MAX, |line| line.len());
    if length <= DONE_MOST {
        return Carried::Done(done);
    }
    match does {
        Does::Looks => Carried::No(failed(format!("an answer of {length} bytes"))),
        Does::Changes => Carried::NotSeen,
    }
}

fn failed(why: impl Into<String>) -> StoreNo {
    StoreNo::Failed { why: why.into() }
}

fn not_now(why: impl ToString) -> StoreNo {
    StoreNo::NotNow {
        why: why.to_string(),
    }
}

/// The reason of a function that also answers over HTTP.
fn by_number((number, why): (u16, String)) -> StoreNo {
    match number {
        400 => StoreNo::Wrong { why },
        404 => StoreNo::NotThere { why },
        409 | 503 => StoreNo::NotNow { why },
        _ => StoreNo::Failed { why },
    }
}

/// The newest lines of `log` that fit into `most` bytes of an answer.
pub(super) fn newest(log: &str, most: usize) -> String {
    let mut room = most;
    let mut from = log.len();
    for line in log.split_inclusive('\n').rev() {
        // as it stands in the answer: a line can be longer there
        let long = serde_json::to_string(line).map_or(usize::MAX, |line| line.len());
        let Some(left) = room.checked_sub(long) else {
            break;
        };
        room = left;
        from = from.saturating_sub(line.len());
    }
    log.get(from..).unwrap_or_default().to_string()
}

// ---- the node -------------------------------------------------------------------------------------------------------------------

/// [`Works`] of the node that runs.
pub(super) struct OfNode(pub(super) Arc<Node>);

impl Works for OfNode {
    fn carry_out(
        &self,
        order: StoreOrder,
        file: Zeroizing<Vec<u8>>,
    ) -> BoxFuture<'_, Result<StoreDone, StoreNo>> {
        does(&self.0, order, file).boxed()
    }
}

async fn does(
    node: &Arc<Node>,
    order: StoreOrder,
    file: Zeroizing<Vec<u8>>,
) -> Result<StoreDone, StoreNo> {
    Ok(match order {
        StoreOrder::Status => {
            if let Some(placed) = node.placed.get() {
                // each disk says how many pieces it has
                placed.shards.store.count_shards().await;
            }
            StoreDone::Status(Box::new(status::admin_status(node).await))
        }
        StoreOrder::Logs => StoreDone::Logs {
            lines: newest(&crate::util::logging::ring(), LOG_MOST),
        },
        StoreOrder::ShowAccount { account } => {
            let row = rows(node, move |rows| rows.account(&account)).await?;
            StoreDone::Account(match row.map(|row| row.entitlement) {
                None => ItsPaper::NoAccount,
                Some(None) => ItsPaper::None,
                Some(Some(signed)) => ItsPaper::Signed {
                    entitlement: HexBytes(signed.as_bytes().to_vec()),
                },
            })
        }
        StoreOrder::WhoseLink { link } => StoreDone::LinkOf(whose(node, link).await?),
        StoreOrder::TakePapers { .. } => StoreDone::Papers(take_papers(node, &file)?),
        StoreOrder::AllowDowngrade(asked) => {
            let allowed = status::allow_downgrade(node, &body(&asked)?);
            let version = allowed.map_err(|why| match why {
                AdminError::BadRequest(why) => StoreNo::Wrong { why },
                AdminError::CannotPersist(why) => StoreNo::Failed { why },
            })?;
            StoreDone::DowngradeAllowed { version }
        }
        StoreOrder::Drain => {
            node.draining.store(true, Ordering::Relaxed);
            StoreDone::Drains
        }
        StoreOrder::Undrain => {
            node.draining.store(false, Ordering::Relaxed);
            StoreDone::Serves
        }
        StoreOrder::Disks => StoreDone::Disks(node.disks.snapshot(node)),
        StoreOrder::EvacuateDisk { label } => {
            disks::evacuate(Arc::clone(node), label).map_err(not_now)?;
            StoreDone::Evacuates
        }
        StoreOrder::RebalanceDisks => {
            disks::rebalance(Arc::clone(node)).map_err(not_now)?;
            StoreDone::Rebalances
        }
        StoreOrder::DiskLives => StoreDone::DiskLives(disklife::status(node)),
        StoreOrder::BurnIn(BurnIn { disk, confirm, is }) => {
            let format = match is {
                NewDisk::HasALabel => false,
                NewDisk::Blank => true,
            };
            // the operator signed this very order, with the name of the disk typed twice
            let wipe = true;
            let asked = serde_json::json!({ "disk": disk, "confirm": confirm, "wipe": wipe, "format": format });
            let asked = body(&asked)?;
            let runs = disklife::start_burnin(node, &asked).await;
            StoreDone::BurnsIn(runs.map_err(by_number)?)
        }
        StoreOrder::StopBurnIn { disk } => {
            let asked = body(&serde_json::json!({ "disk": disk }))?;
            let stops = disklife::abort_burnin(node, &asked).await;
            StoreDone::BurnInStops(stops.map_err(by_number)?)
        }
        // another search runs, and did not end in time
        StoreOrder::LookForDisks => StoreDone::Found(disks::rescan(node).await.map_err(not_now)?),
        StoreOrder::GcNow => {
            // what is over ends first, and the pass then takes its pieces away too
            let retention = if node.raft.is_leader().await {
                retained(node).await
            } else {
                Retained::ElsewhereSoon
            };
            node.gc.wake.notify_one();
            StoreDone::Collects { retention }
        }
        StoreOrder::RepairNow => {
            node.repair.kick.notify_one();
            StoreDone::Repairs
        }
        StoreOrder::Audit => {
            node.repair.audit.requested.store(true, Ordering::Relaxed);
            node.repair.audit.kick.notify_one();
            StoreDone::Audits
        }
        StoreOrder::Retention => StoreDone::Retained(retained(node).await),
        StoreOrder::Snapshot => {
            node.raft.trigger_snapshot().await.map_err(not_now)?;
            StoreDone::SnapshotMade
        }
        StoreOrder::Offsite => StoreDone::Offsite(Box::new(offsite::status(node).await)),
        StoreOrder::OffsiteRepair(KeyRequest { bucket, key }) => StoreDone::OffsiteRepaired {
            object: offsite::repair_object(node, &bucket, &key)
                .await
                .map_err(failed)?,
        },
        StoreOrder::OffsiteLocate(KeyRequest { bucket, key }) => {
            let found = offsite::locate_object(node, &bucket, &key).await;
            StoreDone::OffsiteHas(found.map_err(|why| StoreNo::NotThere { why })?)
        }
        StoreOrder::OffsiteRestore => {
            if !offsite::start_restore(node) {
                return Err(not_now("the files are being brought back already"));
            }
            StoreDone::Restores
        }
        StoreOrder::SkipEntry(asked) => {
            let map = node.control.map().map(AsRef::as_ref);
            let now = crate::util::now();
            let skips = stops_door::skip(&node.raft, map, now, &body(&asked)?).await;
            StoreDone::Skips(skips.map_err(by_number)?)
        }
        StoreOrder::RetryEntry(entry) => {
            let tries = stops_door::retry(&node.raft, &body(&entry)?).await;
            StoreDone::Tries(tries.map_err(by_number)?)
        }
        StoreOrder::Pieces(order) => StoreDone::Pieces(pg::orders::carry_out(node, order).await?),
        // the desk knows it, and the node does not
        StoreOrder::HowItEnded(_) => return Err(failed("this order did not reach the desk")),
    })
}

/// The order for a function that reads it as JSON.
fn body(asked: &impl serde::Serialize) -> Result<Vec<u8>, StoreNo> {
    serde_json::to_vec(asked).map_err(|why| failed(why.to_string()))
}

/// Reads rows of the registry, no older than those of the leader. When that does not work, nobody hears "it is not there".
async fn rows<T: Send + 'static>(
    node: &Node,
    read: impl FnOnce(&dyn RegistryRead) -> Result<T, azlin_registry::StoreError> + Send + 'static,
) -> Result<T, StoreNo> {
    look::catch_up(node).await.map_err(not_now)?;
    look::look(&node.sm, read).await.map_err(not_now)
}

async fn whose(node: &Node, link: PublicLinkId) -> Result<ItsAccount, StoreNo> {
    let owner = rows(node, move |rows| find(rows, &AskedLink::Id { link })).await?;
    Ok(owner.map_or(
        ItsAccount::NoLink,
        |(account, _): (AccountId, PublicLinkId)| ItsAccount::Is { account },
    ))
}

async fn retained(node: &Node) -> Retained {
    match repair::retention_tick(node).await {
        Ok(said) => Retained::Done {
            said: format!("{said:?}"),
        },
        Err(why) => Retained::Failed {
            why: why.to_string(),
        },
    }
}

fn take_papers(node: &Node, file: &[u8]) -> Result<PapersCame, StoreNo> {
    let bundle: Bundle = serde_json::from_slice(file).map_err(|why| StoreNo::Wrong {
        why: format!("the file has no papers: {why}"),
    })?;
    let (Some(papers), Some(map)) = (&node.papers, node.control.map()) else {
        return Err(not_now("this server works without a signed map"));
    };
    let taken = papers.take(map, &bundle, crate::util::now());
    Ok(PapersCame {
        map: match taken.map {
            None => MapCame::WasNotThere,
            Some(Offered::Took(_)) => MapCame::Took,
            Some(Offered::Same) => MapCame::Same,
            Some(Offered::Older) => MapCame::Older,
            Some(Offered::NotWritten) => MapCame::NotWritten,
            Some(Offered::Refused(why)) => MapCame::Refused {
                why: why.to_string(),
            },
        },
        lists: taken.lists.iter().map(list_came).collect(),
    })
}

fn list_came(list: &TakenList) -> ListCame {
    match list {
        TakenList::New | TakenList::SignedAgain => ListCame::Took,
        TakenList::Known => ListCame::Known,
        TakenList::TwoOfOneNumber => ListCame::TwoOfOneNumber,
        TakenList::ServerIsGone => ListCame::ServerIsGone,
        TakenList::Refused(why) => ListCame::Refused {
            why: why.to_string(),
        },
    }
}
