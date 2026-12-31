//! The orders of the operator to one server, over the same connection that the apps use (azlin/1).
//!
//! ```text
//!   azctl                                             the server
//!     "who are you?"            ── connection 1 ──►
//!                               ◄──                   the salt of its desk
//!     an order, signed for      ── connection 2 ──►   is it signed by the map key, for me, and new?
//!     this server alone         ◄──                   what became of it
//!     "yes, I still get in"     ── connection 3 ──►   only after a change of the network
//! ```
//!
//! The map key of this computer signs. The server has no password for it: it believes the map keys that the root key of the cluster vouches for. Each
//! order counts once and for one server.
//!
//! When an answer gets lost, nobody knows whether the order was carried out. azctl says that and does not give it again by itself. *Example:* an order
//! began to empty a disk. The operator looks at the server first, and then decides.
//!
//! A server has two desks. [`OrderDesk::Store`] is the storage: its state, its disks, its accounts. [`OrderDesk::Machine`] is a small program beside
//! it, for the firewall and the private network ([`net`]).

use std::fmt::Display;
use std::path::PathBuf;
use std::sync::Arc;

use azinit::contract::orders::{
    desk_number, ItsAccount, ItsPaper, MachineDone, MachineOrder, NetChange, PublicLinkId,
    StoreDone, StoreNo, StoreOrder,
};
use azlin_client::first::Way as WayIn;
use azlin_client::{
    Anchors, Client, ClientSettings, ClientVersion, Limits, NodeAt, NodeId, NotDone, OrderDesk,
    Platform,
};
use azlin_orders::{
    frame,
    send::{Behind, Command, Door, Input, Known, Login, Reached, Sender, Sent, Way},
    Ended, Left, Number, OrderSet, OsRng, Part, Refusal, StatePart, Zeroizing,
};
use azlin_proto::admin_doc::NetStatus;
use azlin_proto::placement::map::{ClusterMap, Server};
use azlin_proto::placement::sign::MapKey;
use azlin_regbase::AccountId;
use tokio::runtime::Handle;

use super::control::Ctl;
use super::{map, out};

pub(crate) mod net;
pub(crate) mod papers;
pub(crate) mod storage;

/// A client of the storage that is nobody there: it has no account and shows no credential. `folder` belongs to it alone.
///
/// # Errors
/// The folder cannot be used, or this computer makes no encrypted connection.
pub(crate) async fn stranger(way: WayIn, folder: PathBuf) -> anyhow::Result<Client> {
    let WayIn { anchors, nodes } = way;
    let settings = ClientSettings {
        folder,
        anchors,
        nodes,
        version: ClientVersion::new(0, 1, 0),
        platform: Platform::Server,
        uploads: None,
        limits: Limits::STANDARD,
        provider: Arc::new(azinit::s3d::cluster::tls::hybrid_provider()),
    };
    Client::start(settings)
        .await
        .map_err(|why| out::err(out::FAILED, format!("the storage client: {why}")))
}

/// The orders that one command gives.
pub(crate) struct Orders {
    by: Arc<By>,
    map: ClusterMap,
    /// The client keeps its notes here. The folder goes when the command is done.
    _folder: tempfile::TempDir,
}

/// Who gives them, and over which client.
struct By {
    client: Client,
    key: MapKey,
    /// The orders are written for a thread that may wait. It asks the client on this runtime.
    runtime: Handle,
}

impl Orders {
    /// Reads the signed map of `cluster`, which says where its servers are, and takes the map key out of the keychain.
    ///
    /// # Errors
    /// There is no signed map, or this computer has no map key that may give orders.
    pub(crate) async fn open(ctl: &Ctl, env: &str, cluster: &str) -> anyhow::Result<Orders> {
        let not_set_up = |why: String| out::err(out::NOT_CONFIGURED, why);
        let Some((_, map)) = map::published(ctl, env, cluster).await? else {
            return Err(not_set_up(format!(
                "cluster {cluster} has no signed map yet, and only the map says which key a server proves itself with: `azctl map apply` publishes the first one"
            )));
        };
        let key = map::signing_key(ctl, env).await?;
        let trust = map::own_trust(ctl, env).await?;
        let signers = trust.order_signers(azinit::util::now());
        if !signers.iter().any(|(gen, _)| *gen == key.gen) {
            return Err(not_set_up(
                "no server takes an order of the map key on this computer: `azctl map key rotate --root-file FILE` makes one that may give orders".to_string(),
            ));
        }
        let issuer = map::own_issuer(env)?;
        let way = WayIn {
            anchors: Anchors {
                root: issuer.root,
                cluster: Some(issuer.cluster.to_string()),
            },
            nodes: map.servers.iter().flat_map(places_of).collect(),
        };
        let folder = tempfile::tempdir()?;
        let client = stranger(way, folder.path().to_path_buf()).await?;
        Ok(Orders {
            by: Arc::new(By {
                client,
                key,
                runtime: Handle::current(),
            }),
            map,
            _folder: folder,
        })
    }

    /// Says goodbye to the servers.
    pub(crate) async fn stop(self) {
        self.by.client.stop().await;
    }

    /// The server that a person names by its number or its name.
    ///
    /// # Errors
    /// The map has none like that.
    pub(crate) fn server(&self, which: &str) -> anyhow::Result<&Server> {
        let is_it = |server: &&Server| server.name == which || server.id.to_string() == which;
        self.map.servers.iter().find(is_it).ok_or_else(|| {
            out::err(
                out::NOT_FOUND,
                format!("the signed map has no server {which}"),
            )
        })
    }

    /// A desk of this server.
    ///
    /// # Errors
    /// The server does not answer, or it takes no orders of this kind.
    pub(crate) async fn desk(
        &self,
        server: &Server,
        desk: OrderDesk,
    ) -> anyhow::Result<AtDesk<OverTheNet>> {
        let name = server.name.clone();
        let id = NodeId::parse(&server.link.to_string()).ok_or_else(|| {
            out::err(
                out::FAILED,
                format!("{name}: the map names no key of this server"),
            )
        })?;
        let salt = self.by.client.desk_salt(id, desk).await;
        let salt = salt.map_err(|why| unreachable_(&name, &why))?;
        // the key comes out of the signed map, so whatever salt a server says, the number is never that of another one
        let number = desk_number(&id, desk, &salt.to_check());
        Ok(AtDesk {
            way: OverTheNet {
                by: Arc::clone(&self.by),
                server: id,
                desk,
            },
            key: self.by.key.clone(),
            known: Known {
                server: number,
                // the desk says which number was the last one when an order comes with an old one
                last: Number::NONE,
                changed: Number::NONE,
            },
            name,
        })
    }

    /// Gives the storage on a server one order.
    ///
    /// # Errors
    /// It was not carried out, or nobody knows. The text says which of the two.
    pub(crate) async fn store(
        &self,
        server: &Server,
        order: StoreOrder,
        file: Vec<u8>,
    ) -> anyhow::Result<StoreDone> {
        let mut desk = self.desk(server, OrderDesk::Store).await?;
        storage::carry_out(&mut desk, order, file, storage::Patience::STANDARD).await
    }

    /// Changes the network of the server with this number, gets in again and says yes ([`net::set`]).
    ///
    /// # Errors
    /// The map has no such server, or the change does not stay.
    pub(crate) async fn change_net(
        &self,
        server: i64,
        change: &NetChange,
    ) -> anyhow::Result<net::Changed> {
        let server = self.numbered(server)?;
        let mut desk = self.desk(server, OrderDesk::Machine).await?;
        net::set(&mut desk, change, net::Patience::STANDARD).await
    }

    /// How the network of the server with this number is, by its own word. `None`: it has not said it yet since its start.
    ///
    /// # Errors
    /// The map has no such server, or it does not answer.
    pub(crate) async fn net(&self, server: i64) -> anyhow::Result<Option<Box<NetStatus>>> {
        let server = self.numbered(server)?;
        let mut desk = self.desk(server, OrderDesk::Machine).await?;
        let ended = desk.order(MachineOrder::LookAtNet, Vec::new()).await?;
        match done(&server.name, ended)? {
            MachineDone::Net(net) => Ok(net),
            _ => Err(odd(&server.name)),
        }
    }

    /// The server with this number. A server can have the name `7`, and it is not the one with the number 7.
    fn numbered(&self, number: i64) -> anyhow::Result<&Server> {
        let mut servers = self.map.servers.iter();
        let it = servers.find(|server| i64::from(server.id) == number);
        it.ok_or_else(|| {
            out::err(
                out::NOT_FOUND,
                format!("the signed map has no server with the number {number}"),
            )
        })
    }

    /// Asks the servers, one after the other, until one knows it. Each has the whole registry.
    async fn anybody(&self, order: StoreOrder) -> anyhow::Result<StoreDone> {
        let mut last = out::err(out::NOT_CONFIGURED, "the signed map has no server");
        for server in self.map.members() {
            let mut desk = match self.desk(server, OrderDesk::Store).await {
                Ok(desk) => desk,
                Err(why) => {
                    last = why;
                    continue;
                }
            };
            match desk.order(order.clone(), Vec::new()).await {
                // this one cannot read its rows now, and the next one can
                Ok(Ended::No(StoreNo::NotNow { why })) => {
                    last = out::err(out::UNREACHABLE, format!("{}: {why}", server.name));
                }
                Ok(ended @ (Ended::NotKnown(_) | Ended::Stopped { .. })) => {
                    let Err(why) = done(&server.name, ended) else {
                        return Err(odd(&server.name));
                    };
                    last = why;
                }
                Ok(ended) => return done(&server.name, ended),
                Err(why) => last = why,
            }
        }
        Err(last)
    }
}

/// Every address of a server.
fn places_of(server: &Server) -> Vec<NodeAt> {
    let id = NodeId::parse(&server.link.to_string());
    let at = |id: NodeId| {
        server
            .udp
            .iter()
            .map(move |&address| NodeAt { id, address })
    };
    id.into_iter().flat_map(at).collect()
}

// ---- the orders that look something up ------------------------------------------------------------------------------------------

/// The entitlement that an account has now, as it was signed. Whoever calls this checks the signature: the server only shows what it has.
///
/// # Errors
/// No server answered, or none can read its rows now. That an account does not exist is an answer.
pub(crate) async fn show_account(orders: &Orders, account: AccountId) -> anyhow::Result<ItsPaper> {
    match orders.anybody(StoreOrder::ShowAccount { account }).await? {
        StoreDone::Account(paper) => Ok(paper),
        _ => Err(odd("a server")),
    }
}

/// Whom a public link belongs to.
///
/// # Errors
/// As [`show_account`]. That there is no such link is an answer.
pub(crate) async fn whose_link(orders: &Orders, link: PublicLinkId) -> anyhow::Result<ItsAccount> {
    match orders.anybody(StoreOrder::WhoseLink { link }).await? {
        StoreDone::LinkOf(account) => Ok(account),
        _ => Err(odd("a server")),
    }
}

// ---- one desk -------------------------------------------------------------------------------------------------------------------

/// A desk of one server, and the number of the last order that it got from here.
pub(crate) struct AtDesk<W> {
    way: W,
    key: MapKey,
    known: Known,
    /// How the operator calls the server.
    name: String,
}

impl<W: Way<Error = NotDone> + Clone + Send + 'static> AtDesk<W> {
    pub(crate) fn name(&self) -> &str {
        &self.name
    }

    /// The number of the order that went out last.
    pub(crate) const fn last(&self) -> Number {
        self.known.last
    }

    /// Gives one order. `file` belongs to it when the order names one.
    ///
    /// # Errors
    /// It did not go out, so nothing was done.
    pub(crate) async fn order<S>(
        &mut self,
        order: S,
        file: Vec<u8>,
    ) -> anyhow::Result<Ended<S::Done, S::No>>
    where
        S: OrderSet + Send + 'static,
        S::Done: Send + 'static,
        S::No: Send + 'static,
    {
        self.send(move |sender, known| sender.own(known, order, &file, &mut OsRng))
            .await
    }

    /// The same for an order that every desk understands, for example the yes to a change.
    ///
    /// # Errors
    /// As [`AtDesk::order`].
    pub(crate) async fn frame<S: OrderSet + 'static>(
        &mut self,
        order: frame::Order,
    ) -> anyhow::Result<Ended<frame::Done, frame::No>> {
        self.send(move |sender, known| sender.frame::<S>(known, order, &[], &mut OsRng))
            .await
    }

    async fn send<D: Send + 'static, N: Send + 'static>(
        &mut self,
        sends: impl FnOnce(&Sender<'_, W>, &mut Known) -> Sent<D, N, NotDone> + Send + 'static,
    ) -> anyhow::Result<Ended<D, N>> {
        let (way, key, mut known) = (self.way.clone(), self.key.clone(), self.known);
        // to sign takes a while, and `Way` waits for the answer
        let sent = tokio::task::spawn_blocking(move || {
            let sender = Sender {
                way: &way,
                login: Login::Root,
                keys: key.order_keys(),
                name: "azctl",
            };
            let sent = sends(&sender, &mut known);
            (sent, known)
        });
        let name = &self.name;
        let (sent, known) = sent.await.map_err(|why| {
            out::err(
                out::FAILED,
                format!("{name}: azctl broke off while it gave the order ({why}). Look at the server before you give it again"),
            )
        })?;
        self.known = known;
        match sent {
            Sent::Ended(ended) => Ok(ended),
            Sent::NotStarted(why) => Err(unreachable_(name, &why)),
            Sent::NotSealed(why) => Err(out::err(
                out::FAILED,
                format!("{name}: the order could not be signed: {why:?}"),
            )),
            Sent::NoProgram | Sent::NoNumber => Err(odd(name)),
        }
    }
}

/// The way to a desk over azlin/1: a connection for each order. So the yes to a change always comes over a new one.
#[derive(Clone)]
pub(crate) struct OverTheNet {
    by: Arc<By>,
    server: NodeId,
    desk: OrderDesk,
}

impl Way for OverTheNet {
    type Error = NotDone;

    fn start(&self, command: Command, input: Input<'_>) -> Reached<NotDone> {
        match command.door() {
            Door::Order => {}
            // there is no shell here: what a shell says to a command that it does not have
            Door::Machine
            | Door::Place
            | Door::Claim
            | Door::IsThere
            | Door::LetKeyIn(_)
            | Door::TakeKeyOut
            | Door::Fixed(_) => {
                return Reached::Ran {
                    code: 127,
                    printed: Vec::new(),
                }
            }
        }
        let order = input.first.to_vec();
        let file = match input.file {
            Behind::Nothing => Vec::new(),
            Behind::Bytes(bytes) => bytes.to_vec(),
            // no order to a server has a file that is too large for the memory
            Behind::File(_) => return Reached::NotStarted(NotDone::Stopped),
        };
        let (client, desk) = (&self.by.client, self.desk);
        let asked = client.node_order(self.server, desk, order, &file);
        match self.by.runtime.block_on(asked) {
            Ok(printed) => Reached::Ran { code: 0, printed },
            Err(
                why @ (NotDone::NoNode(_)
                | NotDone::NoMapYet
                | NotDone::Map(_)
                | NotDone::Refused(_)
                | NotDone::NoRightAnyMore
                | NotDone::Later { .. }),
            ) => Reached::NotStarted(why),
            // the order may have arrived
            Err(
                why @ (NotDone::NoAnswer(_)
                | NotDone::Unknown(_)
                | NotDone::NoWord(_)
                | NotDone::Stopped
                | NotDone::Disk(_)),
            ) => Reached::Broke(why),
        }
    }
}

// ---- what a person reads ---------------------------------------------------------------------------------------------------------

/// What an order that was carried out answers.
///
/// # Errors
/// What became of it otherwise, in a sentence that also says what is there now.
pub(crate) fn done<D, N: Display>(server: &str, ended: Ended<D, N>) -> anyhow::Result<D> {
    let refused = |why: String| out::err(out::REFUSED, why);
    match ended {
        Ended::Done(done) => Ok(done),
        Ended::Refused(why) => Err(refused(format!(
            "{server}: {}. Nothing was changed",
            words(&why)
        ))),
        Ended::No(why) => Err(refused(format!("{server}: {why}. Nothing was changed"))),
        Ended::Stopped { why, left } => {
            let left = match left {
                Left::AsBefore => "Everything is as it was before",
                Left::Changed => "A part of the change is there",
                Left::NotKnown => {
                    "Nobody knows how much of it is there: look at the server before you go on"
                }
            };
            Err(out::err(out::FAILED, format!("{server}: {why}. {left}")))
        }
        Ended::NotKnown(_) => Err(not_known(server)),
    }
}

fn not_known(server: &str) -> anyhow::Error {
    out::err(
        out::UNREACHABLE,
        format!("{server}: no answer came, so nobody knows whether the order was carried out. Look at the server before you give it again"),
    )
}

/// Nothing was done: the order never got there, or the server did not let it in.
fn unreachable_(server: &str, why: &NotDone) -> anyhow::Error {
    out::err(
        out::UNREACHABLE,
        format!("{server}: {why}. Nothing was changed there"),
    )
}

/// It answered something that belongs to another order.
fn odd(server: &str) -> anyhow::Error {
    out::err(
        out::FAILED,
        format!("{server} gave an answer that belongs to no order of this release. Does it run the same release as this computer?"),
    )
}

/// Why a desk does not begin an order.
fn words(why: &Refusal) -> String {
    match why {
        Refusal::NotClaimed => "it knows no map key yet, so nobody can give it an order".into(),
        Refusal::NotSigned => {
            "it does not believe the map key of this computer. Was the key replaced? `azctl map key show` says it".into()
        }
        Refusal::OtherServer => {
            "the order names another server. Its disk was perhaps replaced since: give the order again".into()
        }
        Refusal::Waiting { of } => format!(
            "the change of order {of} still waits for its yes, or goes back in a few minutes. Until then it changes nothing else"
        ),
        Refusal::Busy => "it is still busy with another order. Try again in a minute".into(),
        Refusal::Used { last } => {
            format!("it had an order with this number already (the last one was {last})")
        }
        Refusal::TooFar { last } => {
            format!("the number of the order is too far from the last one, {last}")
        }
        Refusal::OtherVersion { have } => format!(
            "it speaks version {have} of the orders and this computer another one: both have to run the same release"
        ),
        Refusal::OtherProgram { have } => format!("another program answers there: {have}"),
        Refusal::OtherFile { .. } => "the file arrived with other bytes".into(),
        Refusal::NoRoom => "it has no room for the file of this order".into(),
        Refusal::ReadOnly | Refusal::DiskFailed => {
            "its system disk takes no writes. `azctl server status` says more".into()
        }
        Refusal::Unreadable(part) => format!("it could not read {}", part_of(*part)),
        Refusal::State(part) => format!(
            "{} cannot be read, and then it takes no order at all",
            state_of(*part)
        ),
        Refusal::NotRoot | Refusal::RightsStay | Refusal::NotAllowed { .. } => {
            format!("it may not carry this order out ({why:?})")
        }
    }
}

const fn part_of(part: Part) -> &'static str {
    match part {
        Part::Envelope | Part::Address | Part::Order => "the order",
        Part::File => "the file of the order",
        Part::Cut => "the order to its end",
    }
}

const fn state_of(part: StatePart) -> &'static str {
    match part {
        StatePart::Folder => "the folder in which it remembers its orders",
        StatePart::Keys => "its list of map keys",
        StatePart::LastOrder => "the number of its last order",
        StatePart::Undo => "what it wrote down to take the last change back",
        StatePart::Lock => "the lock on its orders",
    }
}

#[cfg(test)]
#[path = "server_orders/bed_test.rs"]
mod bed;

#[cfg(test)]
#[path = "server_orders_tests.rs"]
mod tests;
