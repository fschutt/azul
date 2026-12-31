//! The orders of the operator to one server, and what the server answers.
//!
//! AzCtl signs an order with the map key and brings it to the server with `node_order` of azlin/1. `azlin_orders` reads it, looks whether it is
//! signed, for this server and new, and carries it out at most once. This file has the lists of what can be ordered. AzCtl and the server use the
//! same types.
//!
//! A server has two desks, and each keeps its own numbers:
//!
//! ```text
//!  AzCtl ── node_order ──► s3d ─┬─ the desk of the storage    StoreOrder     state, disks, taking the server out
//!                               └─ the bytes, unread ──► init ──► azinit order
//!                                  the desk of the machine    MachineOrder   firewall, private network
//! ```
//!
//! The storage talks to strangers all day. Whoever takes it over gets its files and cannot open a port, because only the desk of the machine changes
//! the network, and it checks the signature itself.
//!
//! Example: the operator turns the private network on with a wrong number, and the server cannot be reached any more. Nobody says yes over a new
//! connection, and ten minutes later the old settings are back.

/// For AzCtl, which asks whom a link belongs to.
pub use azlin_links::PublicLinkId;
use azlin_mesh::Id;
use azlin_orders::{
    Attached, Digest, Does, Entry, HexBytes, Keys, NoKeys, OrderSet, PublicKey, Release, Role,
    ServerId, Shown,
};
use azlin_proto::admin_doc::{
    AllowDowngradeRequest, BurnInAborting, BurnInAnswer, DiskLifeDoc, DiskRescan, DisksDoc,
    FirewallState, KeyRequest, LogEntryName, MetaRetryAnswer, MetaSkipAnswer, MetaSkipRequest,
    NetStatus, NodeAdminStatus, OffsiteLocate, OffsiteStatus, VlanState,
};
use azlin_proto::node_toml::{remove_key, set_key, NodeToml, Vswitch};
use azlin_proto::placement::sign::{MapTrust, PublicKeys};
use azlin_regbase::AccountId;
use azlin_wire::ids::DeskSalt;
use azlin_wire::verbs::OrderDesk;
use serde::{Deserialize, Serialize};

pub mod desk;
pub mod passed_on;
pub mod pieces;

use self::pieces::{PiecesDone, PiecesOrder};

// ---- for which desk, and by whom ------------------------------------------------------------------------------------------------

/// The version of this program, which both desks name.
const RELEASE: Release = match Release::read(env!("CARGO_PKG_VERSION")) {
    Some(release) => release,
    None => panic!("the version of this crate is three numbers"),
};

const fn word(desk: OrderDesk) -> &'static str {
    match desk {
        OrderDesk::Store => "store",
        OrderDesk::Machine => "machine",
    }
}

/// The number of a desk, which an order has to name.
///
/// AzCtl works it out from the key of the server in the signed map and from the salt that the server says. So a server that somebody took over cannot
/// make the operator sign an order for another server: whatever salt it says, its own key is in the number.
#[must_use]
pub fn desk_number(server: &Id, desk: OrderDesk, salt: &DeskSalt) -> ServerId {
    let parts = [
        b"azlin-desk/1\0".as_slice(),
        word(desk).as_bytes(),
        b"\0",
        server.bytes(),
        salt.as_bytes(),
    ];
    let Digest(whole) = Digest::of(&parts.concat());
    ServerId(std::array::from_fn(|at| {
        whole.get(at).copied().unwrap_or(0)
    }))
}

/// Why a server takes no order from anybody.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum NoSigners {
    #[error("this server believes no map key yet")]
    NoMap,
    #[error("the map keys make no list: {0}")]
    List(NoKeys),
}

impl From<NoKeys> for NoSigners {
    fn from(why: NoKeys) -> NoSigners {
        NoSigners::List(why)
    }
}

/// Whose orders count at `now`: those of the map keys that the root key lets give orders.
///
/// The root key stands in the list as its owner, and lies in a safe. An owner could bring another program or another list, and here both come from
/// somewhere else: the program with the release, and the list out of the signed map. So for every order the list is made anew.
///
/// # Errors
/// [`NoSigners`].
pub fn signers(trust: &MapTrust, now: i64) -> Result<Keys, NoSigners> {
    let root = trust.root_key().ok_or(NoSigners::NoMap)?;
    let entry = |name: String, role, key: &PublicKeys| Entry {
        name: Shown::from(name),
        role,
        key: public_key(key),
    };
    let owner = entry(
        "the root key of the cluster".to_string(),
        Role::Owner,
        &root,
    );
    let mapped = trust.order_signers(now).into_iter();
    let admins = mapped.map(|(gen, key)| entry(format!("map key {gen}"), Role::Admin, &key));
    Ok(Keys::try_from(
        std::iter::once(owner).chain(admins).collect::<Vec<_>>(),
    )?)
}

/// The number of the suite of map keys, `SUITE_STRONG_1024`.
const MAP_KEY_SUITE: u16 = 3;

fn public_key(key: &PublicKeys) -> PublicKey {
    PublicKey {
        suite: MAP_KEY_SUITE,
        key: HexBytes(key.to_bytes()),
    }
}

// ---- the storage ----------------------------------------------------------------------------------------------------------------

/// What the operator asks of the storage on one server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub enum StoreOrder {
    /// How the server is.
    Status,
    /// The newest lines of its log.
    Logs,
    /// The entitlement that this account has, as it was signed.
    ShowAccount {
        #[serde(with = "as_text")]
        account: AccountId,
    },
    /// Which account a public link belongs to. Somebody reported the link, and the order that blocks it names the account. The id that the link had
    /// before its owner gave it a new key works too.
    WhoseLink {
        #[serde(with = "as_text")]
        link: PublicLinkId,
    },
    /// The map and the lists of the databases, for a cluster whose control database is gone. The file is a [`crate::s3d::papers::Bundle`]. Each paper
    /// in it has a signature of its own, so this order brings papers and decides about none of them.
    TakePapers {
        sha384: Digest,
        bytes: u64,
    },
    /// The server may go back to an older release, with a permission that a release key signed.
    AllowDowngrade(AllowDowngradeRequest),
    /// It takes no new writes, and what is there is read. It is what comes before a restart.
    Drain,
    Undrain,
    /// The disks that hold data.
    Disks,
    /// Moves the pieces of a disk to the other disks of this server.
    EvacuateDisk {
        label: String,
    },
    RebalanceDisks,
    /// How the disks do, and every test of a new disk.
    DiskLives,
    /// Writes a new disk full and reads it back. What was on it is gone.
    BurnIn(BurnIn),
    StopBurnIn {
        disk: String,
    },
    /// Looks for disks that were put in while the server ran.
    LookForDisks,
    /// Takes away now what nobody needs any more, and does not wait for the hour in which it is done.
    GcNow,
    RepairNow,
    /// Reads every piece that this server has to have.
    Audit,
    /// Ends uploads and old versions whose time is over.
    Retention,
    /// The metadata group writes its state down and shortens its log.
    Snapshot,
    /// How the copy in another place does.
    Offsite,
    OffsiteRepair(KeyRequest),
    OffsiteLocate(KeyRequest),
    /// Brings all files back out of the copy in the other place.
    OffsiteRestore,
    /// The metadata group stops at an entry that no server can carry out, and passes it over from now on.
    SkipEntry(MetaSkipRequest),
    RetryEntry(LogEntryName),
    /// Something about the pieces on its disks.
    Pieces(PiecesOrder),
    /// What came of an order that was answered with [`StoreDone::GoesOn`]. The answer is the one that the order itself would have had.
    HowItEnded(Ticket),
}

/// The name of an order that goes on after its first answer. The server makes it up, and forgets it when it starts again.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Ticket(u64);

impl Ticket {
    #[must_use]
    pub const fn new(number: u64) -> Ticket {
        Ticket(number)
    }
}

/// Which disk is written full. `confirm` is its serial number or its short name, typed once more by a person, because all that is on it goes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BurnIn {
    pub disk: String,
    pub confirm: String,
    pub is: NewDisk,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum NewDisk {
    /// It has a file system of this server already.
    HasALabel,
    /// It is blank, and becomes the next data disk first.
    Blank,
}

/// What an order to the storage answers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum StoreDone {
    Status(Box<NodeAdminStatus>),
    Logs {
        lines: String,
    },
    Account(ItsPaper),
    LinkOf(ItsAccount),
    Papers(PapersCame),
    DowngradeAllowed {
        version: String,
    },
    Drains,
    Serves,
    Disks(DisksDoc),
    /// It goes on after this answer. How far it is stands in [`StoreOrder::Disks`].
    Evacuates,
    Rebalances,
    DiskLives(DiskLifeDoc),
    BurnsIn(BurnInAnswer),
    BurnInStops(BurnInAborting),
    Found(DiskRescan),
    /// The pass runs now, after this answer.
    Collects {
        retention: Retained,
    },
    Repairs,
    Audits,
    Retained(Retained),
    SnapshotMade,
    Offsite(Box<OffsiteStatus>),
    OffsiteRepaired {
        object: serde_json::Value,
    },
    OffsiteHas(OffsiteLocate),
    /// It takes hours. How far it is stands in [`StoreOrder::Offsite`].
    Restores,
    Skips(MetaSkipAnswer),
    Tries(MetaRetryAnswer),
    Pieces(PiecesDone),
    /// It takes longer than an answer may wait. [`StoreOrder::HowItEnded`] with this ticket asks for the end, as often as it takes.
    /// *Example:* a server compares the pieces of two hundred chunks, which takes some minutes.
    GoesOn(Ticket),
    /// The server has no order with this ticket any more. It has started again since, or eight newer ones took the place.
    NoSuchTicket,
}

/// What the server knows about the entitlement of an account. That it could not read its rows is none of these ([`StoreNo::NotNow`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ItsPaper {
    /// The bytes as the payments service signed them.
    Signed { entitlement: HexBytes },
    /// The account is there and never had one.
    None,
    /// The storage has no such account.
    NoAccount,
}

/// Whom a link belongs to. That the server could not read its rows is none of these ([`StoreNo::NotNow`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ItsAccount {
    Is {
        #[serde(with = "as_text")]
        account: AccountId,
    },
    /// There is no link with this id, and there was none.
    NoLink,
}

/// What became of the papers in the file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PapersCame {
    pub map: MapCame,
    /// In the order of the file.
    pub lists: Vec<ListCame>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MapCame {
    /// There was no map in the file.
    WasNotThere,
    Took,
    Same,
    /// This server has a newer one.
    Older,
    Refused {
        why: String,
    },
    /// It counts, and the disk did not take it.
    NotWritten,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ListCame {
    Took,
    Known,
    /// There is another list with the same number here, and it stays.
    TwoOfOneNumber,
    /// The server that it is for was removed from the cluster.
    ServerIsGone,
    Refused {
        why: String,
    },
}

/// What became of the old uploads and versions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Retained {
    /// In the words of the metadata group.
    Done {
        said: String,
    },
    /// Another server leads the metadata group, and does it.
    ElsewhereSoon,
    Failed {
        why: String,
    },
}

/// Why the storage did not carry an order out.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
#[serde(rename_all = "kebab-case")]
pub enum StoreNo {
    /// The same order never works, for example a permission that no release key signed.
    #[error("{why}")]
    Wrong { why: String },
    #[error("{why}")]
    NotThere { why: String },
    /// Something else runs, or the server cannot read its rows. Later it can work.
    #[error("{why}")]
    NotNow { why: String },
    #[error("{why}")]
    Failed { why: String },
}

impl OrderSet for StoreOrder {
    const NAME: &'static str = "azlin-store";
    const VERSION: u32 = 1;
    const RELEASE: Release = RELEASE;
    type Done = StoreDone;
    type No = StoreNo;

    fn word(&self) -> &'static str {
        match self {
            StoreOrder::Status => "status",
            StoreOrder::Logs => "logs",
            StoreOrder::ShowAccount { .. } => "show-account",
            StoreOrder::WhoseLink { .. } => "whose-link",
            StoreOrder::TakePapers { .. } => "take-papers",
            StoreOrder::AllowDowngrade(_) => "allow-downgrade",
            StoreOrder::Drain => "drain",
            StoreOrder::Undrain => "undrain",
            StoreOrder::Disks => "disks",
            StoreOrder::EvacuateDisk { .. } => "evacuate-disk",
            StoreOrder::RebalanceDisks => "rebalance-disks",
            StoreOrder::DiskLives => "disk-lives",
            StoreOrder::BurnIn(_) => "burn-in",
            StoreOrder::StopBurnIn { .. } => "stop-burn-in",
            StoreOrder::LookForDisks => "look-for-disks",
            StoreOrder::GcNow => "gc-now",
            StoreOrder::RepairNow => "repair-now",
            StoreOrder::Audit => "audit",
            StoreOrder::Retention => "retention",
            StoreOrder::Snapshot => "snapshot",
            StoreOrder::Offsite => "offsite",
            StoreOrder::OffsiteRepair(_) => "offsite-repair",
            StoreOrder::OffsiteLocate(_) => "offsite-locate",
            StoreOrder::OffsiteRestore => "offsite-restore",
            StoreOrder::SkipEntry(_) => "skip-entry",
            StoreOrder::RetryEntry(_) => "retry-entry",
            StoreOrder::Pieces(order) => order.word(),
            StoreOrder::HowItEnded(_) => "how-it-ended",
        }
    }

    /// Only the operator has a map key, and nobody else gives orders to a server of the storage. The word of the second person for an account
    /// ([`StoreOrder::ShowAccount`] comes before it) is asked in AzCtl.
    fn least(&self) -> Role {
        Role::Admin
    }

    fn does(&self) -> Does {
        match self {
            StoreOrder::Status
            | StoreOrder::Logs
            | StoreOrder::ShowAccount { .. }
            | StoreOrder::WhoseLink { .. }
            | StoreOrder::Disks
            | StoreOrder::DiskLives
            | StoreOrder::Offsite
            | StoreOrder::OffsiteLocate(_)
            | StoreOrder::HowItEnded(_) => Does::Looks,
            StoreOrder::Pieces(order) if order.looks() => Does::Looks,
            StoreOrder::TakePapers { .. }
            | StoreOrder::AllowDowngrade(_)
            | StoreOrder::Drain
            | StoreOrder::Undrain
            | StoreOrder::EvacuateDisk { .. }
            | StoreOrder::RebalanceDisks
            | StoreOrder::BurnIn(_)
            | StoreOrder::StopBurnIn { .. }
            | StoreOrder::LookForDisks
            | StoreOrder::GcNow
            | StoreOrder::RepairNow
            | StoreOrder::Audit
            | StoreOrder::Retention
            | StoreOrder::Snapshot
            | StoreOrder::OffsiteRepair(_)
            | StoreOrder::OffsiteRestore
            | StoreOrder::SkipEntry(_)
            | StoreOrder::RetryEntry(_)
            | StoreOrder::Pieces(_) => Does::Changes,
        }
    }

    fn attached(&self) -> Attached {
        match self {
            StoreOrder::TakePapers { sha384, bytes } => Attached::File {
                sha384: *sha384,
                bytes: *bytes,
            },
            StoreOrder::Status
            | StoreOrder::Logs
            | StoreOrder::ShowAccount { .. }
            | StoreOrder::WhoseLink { .. }
            | StoreOrder::AllowDowngrade(_)
            | StoreOrder::Drain
            | StoreOrder::Undrain
            | StoreOrder::Disks
            | StoreOrder::EvacuateDisk { .. }
            | StoreOrder::RebalanceDisks
            | StoreOrder::DiskLives
            | StoreOrder::BurnIn(_)
            | StoreOrder::StopBurnIn { .. }
            | StoreOrder::LookForDisks
            | StoreOrder::GcNow
            | StoreOrder::RepairNow
            | StoreOrder::Audit
            | StoreOrder::Retention
            | StoreOrder::Snapshot
            | StoreOrder::Offsite
            | StoreOrder::OffsiteRepair(_)
            | StoreOrder::OffsiteLocate(_)
            | StoreOrder::OffsiteRestore
            | StoreOrder::SkipEntry(_)
            | StoreOrder::RetryEntry(_)
            | StoreOrder::Pieces(_)
            | StoreOrder::HowItEnded(_) => Attached::Nothing,
        }
    }
}

/// The number of an account or of a link, as a person sees it. There is one way to write it, and another one is refused.
mod as_text {
    use std::fmt::Display;
    use std::str::FromStr;

    use serde::{de::Error as _, Deserialize as _, Deserializer, Serializer};

    pub(super) fn serialize<T: Display, S: Serializer>(it: &T, to: S) -> Result<S::Ok, S::Error> {
        to.collect_str(it)
    }

    pub(super) fn deserialize<'de, T, D>(from: D) -> Result<T, D::Error>
    where
        T: FromStr,
        T::Err: Display,
        D: Deserializer<'de>,
    {
        T::from_str(&String::deserialize(from)?).map_err(D::Error::custom)
    }
}

// ---- the machine ----------------------------------------------------------------------------------------------------------------

/// What the operator asks of the machine under the storage.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub enum MachineOrder {
    /// The firewall and the private network as they are now.
    LookAtNet,
    /// Changes one of them. Without a yes over a new connection it goes back.
    SetNet(NetChange),
}

/// A change of the network of a server. It is a section of its `node.toml`, and init makes the network so.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub enum NetChange {
    Firewall(Filter),
    /// The private network that a provider lays between the servers.
    Vswitch(PrivateNet),
}

/// Whether the server filters what comes in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Filter {
    On,
    /// Only a server for development takes this.
    Off,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PrivateNet {
    None,
    Is(Vswitch),
}

/// The two sections of a `node.toml` that an order can change, as they are.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NetSettings {
    pub filter: Filter,
    pub private: PrivateNet,
}

impl NetSettings {
    #[must_use]
    pub fn of(node: &NodeToml) -> NetSettings {
        NetSettings {
            filter: if node.firewall.enabled {
                Filter::On
            } else {
                Filter::Off
            },
            private: node
                .vswitch
                .clone()
                .map_or(PrivateNet::None, PrivateNet::Is),
        }
    }
}

impl NetSettings {
    /// These settings after `change`.
    #[must_use]
    pub fn with(self, change: &NetChange) -> NetSettings {
        match change {
            NetChange::Firewall(filter) => NetSettings {
                filter: *filter,
                ..self
            },
            NetChange::Vswitch(private) => NetSettings {
                private: private.clone(),
                ..self
            },
        }
    }
}

/// Why a change does not get into a `node.toml`.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct NoSuchNet(String);

impl NetChange {
    /// The change after which the server is as it was with the settings `now`.
    #[must_use]
    pub fn back(&self, now: &NetSettings) -> NetChange {
        match self {
            NetChange::Firewall(_) => NetChange::Firewall(now.filter),
            NetChange::Vswitch(_) => NetChange::Vswitch(now.private.clone()),
        }
    }

    /// Whether the network of a server is as this change wants it, by what init says about it.
    #[must_use]
    pub fn is_seen_in(&self, net: &NetStatus) -> bool {
        match self {
            NetChange::Firewall(Filter::On) => net.firewall.state == FirewallState::On,
            NetChange::Firewall(Filter::Off) => net.firewall.state == FirewallState::Off,
            NetChange::Vswitch(PrivateNet::None) => net.vswitch.state == VlanState::Off,
            NetChange::Vswitch(PrivateNet::Is(wanted)) => {
                let is = &net.vswitch;
                is.state == VlanState::Up && is.made_from.as_ref() == Some(wanted)
            }
        }
    }

    /// Whether a server can have it at all.
    ///
    /// # Errors
    /// It is no private network: the number or the address does not fit.
    pub fn check(&self) -> Result<(), NoSuchNet> {
        match self {
            NetChange::Vswitch(PrivateNet::Is(section)) => {
                let checked = azlin_proto::netops::validate_vswitch(section);
                checked.map(drop).map_err(NoSuchNet)
            }
            NetChange::Vswitch(PrivateNet::None) | NetChange::Firewall(_) => Ok(()),
        }
    }

    /// `text`, a `node.toml`, with this change. Everything else in it stays.
    ///
    /// # Errors
    /// The text is no `node.toml`, or the private network is none that a server can have.
    pub fn apply(&self, text: &str) -> Result<String, NoSuchNet> {
        let no = |why: &dyn std::fmt::Display| NoSuchNet(why.to_string());
        let as_toml = |section: Result<toml::Value, toml::ser::Error>| section.map_err(|e| no(&e));
        self.check()?;
        match self {
            NetChange::Firewall(filter) => {
                let mut section = NodeToml::parse(text).map_err(|e| no(&e))?.firewall;
                section.enabled = match filter {
                    Filter::On => true,
                    Filter::Off => false,
                };
                let section = as_toml(toml::Value::try_from(&section))?;
                set_key(text, "firewall", section).map_err(|e| no(&e))
            }
            NetChange::Vswitch(PrivateNet::Is(section)) => {
                let section = as_toml(toml::Value::try_from(section))?;
                set_key(text, "vswitch", section).map_err(|e| no(&e))
            }
            NetChange::Vswitch(PrivateNet::None) => remove_key(text, "vswitch").map_err(|e| no(&e)),
        }
    }
}

/// What an order to the machine answers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MachineDone {
    /// `None`: init has not written yet how the network is.
    Net(Option<Box<NetStatus>>),
    /// It was so already, and no yes is needed.
    WasSo,
    /// The network works with the change. It waits for the yes.
    Set(Box<NetStatus>),
}

/// Why the machine did not carry an order out.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
#[serde(rename_all = "kebab-case")]
pub enum MachineNo {
    #[error("a server that is not for development keeps its firewall on")]
    KeepsItsFirewall,
    /// The settings that the order brings are none that a server can have.
    #[error("{why}")]
    Wrong { why: String },
    #[error("node.toml was not changed: {why}")]
    NotWritten { why: String },
    /// The settings were written, and the network did not come up with them.
    #[error("the network does not work with it: {why}")]
    DoesNotWork { why: String },
    /// The settings from before could not be written down, or nobody would have looked at the time. Without that no change begins.
    #[error("the change could not go back by itself, so it was not made")]
    CouldNotGoBack,
}

impl OrderSet for MachineOrder {
    const NAME: &'static str = "azlin-machine";
    const VERSION: u32 = 1;
    const RELEASE: Release = RELEASE;
    type Done = MachineDone;
    type No = MachineNo;

    fn word(&self) -> &'static str {
        match self {
            MachineOrder::LookAtNet => "look-at-net",
            MachineOrder::SetNet(NetChange::Firewall(_)) => "set-firewall",
            MachineOrder::SetNet(NetChange::Vswitch(_)) => "set-vswitch",
        }
    }

    fn least(&self) -> Role {
        Role::Admin
    }

    fn does(&self) -> Does {
        match self {
            MachineOrder::LookAtNet => Does::Looks,
            MachineOrder::SetNet(_) => Does::Changes,
        }
    }
}

#[cfg(test)]
#[path = "orders_test.rs"]
mod orders_test;
