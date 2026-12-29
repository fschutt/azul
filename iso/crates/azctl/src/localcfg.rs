//! The local test environment's settings: which programs it runs, where it keeps its state,
//! which of its services it starts on which ports, how its VMs are sized, and the shape each
//! preset starts from. The AzCtl GUI keeps one in its settings and hands it to every run
//! (`Io::with_local`); the CLI builds one from its variables ([`LocalConfig::from_vars`]).
//!
//! Nothing here has a fixed path. What is not set is found: [`discover`] lists where a program or
//! folder could be, each with where it was looked for and whether it is there, and [`resolve`]
//! takes the setting, else the first one found. A GUI shows the list, so a person sees what was
//! found and can choose another.
//!
//! The ports of the stack live here too: every port keeps its distance to the port base (sqld's
//! port), so a second environment runs beside the first on another base, and a service may get
//! a port of its own instead.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use azlin_proto::placement::{Rule, DATA_SHARDS, PARITY_SHARDS, SHARDS};
use azlin_proto::profile::{image_line, Arch};
use serde::{Deserialize, Serialize};

// ---- the ports of the stack ---------------------------------------------------------------------

/// sqld's port on the default base: the base every other port keeps its distance to.
pub const SQLD_PORT: u16 = 8080;
/// The port base of the default environment.
pub const DEFAULT_PORT_BASE: u16 = SQLD_PORT;
/// The token server.
pub const TOKEN_PORT: u16 = 8081;
/// The load balancer: the environment's S3 endpoint.
pub const LB_PORT: u16 = 9000;
/// The load balancer's admin port (its pool and health).
pub const LB_ADMIN_PORT: u16 = 9090;
/// The fault proxy's admin port.
pub const PROXY_ADMIN_PORT: u16 = 9095;
/// The fault proxy's first listener (one per node above it).
pub const PROXY_BASE_PORT: u16 = 18001;
/// The local CA (the mock ACME CA and its DNS API).
pub const ACME_PORT: u16 = 8785;
/// The payment sandbox.
pub const SANDBOX_PORT: u16 = azul_pay_sandbox::DEFAULT_PORT;
/// The local iroh relay (its metrics on the next port).
pub const RELAY_PORT: u16 = 3340;
/// The off-site stand-in (WebDAV) and its fault admin.
pub const DAV_PORT: u16 = 8797;
pub const DAV_ADMIN_PORT: u16 = 8798;
/// The first node's S3, admin and cluster ports; node `i` adds `i`.
pub const NODE_S3_PORT: u16 = 9001;
pub const NODE_ADMIN_PORT: u16 = 9101;
pub const NODE_CLUSTER_PORT: u16 = 17001;
/// The first node's UDP port for `azlin/1`; node `i` adds `i`. The other ports of the stack are TCP, so
/// none of them can be in its way ([`LocalConfig::check`] does not keep it free).
pub const NODE_NATIVE_PORT: u16 = azlin_proto::node_toml::NATIVE_PORT;
/// How many ports above each node port the environment keeps for its nodes (the S3 ports end
/// before the load balancer's admin port).
pub const NODE_PORT_ROOM: u16 = 64;
/// The fault proxy's listeners: room for a thousand nodes.
pub const PROXY_PORT_ROOM: u16 = 1000;
/// The apps' own database (AzMeet's rooms and chat), apart from the control plane's as two Turso
/// databases are.
pub const APPS_DB_PORT: u16 = 8082;
/// The watcher Worker (its status page).
pub const WATCHER_PORT: u16 = 8783;
/// AzMeet's rendezvous Worker.
pub const MEET_PORT: u16 = 8790;
/// The test webhook the watcher pages: Discord, the second channel and the healthchecks ping
/// land there instead of on the internet.
pub const HOOK_PORT: u16 = 8799;

/// How far the stack's ports reach below and above the base: the relay is the lowest, the fault
/// proxy's listeners the highest.
const PORTS_BELOW_BASE: u16 = DEFAULT_PORT_BASE - RELAY_PORT;
const PORTS_ABOVE_BASE: u16 = PROXY_BASE_PORT + PROXY_PORT_ROOM - DEFAULT_PORT_BASE;

/// `base` as a port base: one that leaves every port of the stack between 1024 and 65535.
///
/// # Errors
/// One that does not, with the range that does.
pub fn port_base_ok(base: u16) -> Result<u16, String> {
    let lowest = 1024 + PORTS_BELOW_BASE;
    let highest = u16::MAX - PORTS_ABOVE_BASE;
    if (lowest..=highest).contains(&base) {
        Ok(base)
    } else {
        Err(format!(
            "a port base is a number from {lowest} to {highest}, so every port of the stack keeps its distance to it: not {base}"
        ))
    }
}

/// `default`, a port of the environment on the default base, on `base`.
pub fn on_base(base: u16, default: u16) -> u16 {
    let moved = i32::from(default) + i32::from(base) - i32::from(DEFAULT_PORT_BASE);
    // a base that [`port_base_ok`] took keeps every port of the stack in range
    u16::try_from(moved).unwrap_or(default)
}

// ---- the presets ----------------------------------------------------------------------------------

/// The most servers a local environment starts with.
pub const MAX_SERVERS: u32 = 12;
/// The most data disks a local server gets.
pub const MAX_DISKS_PER_SERVER: u32 = 24;

/// The shapes `dev up --preset` starts. Each is only a starting map: its numbers are
/// [`Preset::default_shape`], and a setting changes them ([`LocalConfig::shapes`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Preset {
    /// One server on the block store: the least that runs.
    Single,
    /// One server whose disks the cluster map places every chunk across.
    Stage0,
    /// Several servers on the cluster map: a server joins it while it runs.
    Cluster,
}

/// Which store an environment runs. It decides how a new disk or a new server is taken in, and
/// where the progress of the moves comes from.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StoreKind {
    /// The block store: a block's k+m slots are its nodes, and a node spreads its pieces over its
    /// own disks. A node never joins a block. Only Single runs it, and a start that asks for a layout
    /// that the map does not have (`--layout 2+1`).
    Block,
    /// The v1 store: a signed cluster map places every chunk's pieces over the disks of its
    /// servers; a disk or a server joins with the next map epoch, and the servers move the
    /// pieces to where the new epoch puts them. What a start without a preset runs.
    #[default]
    V1,
}

impl StoreKind {
    /// The word dev.json and the documents use.
    pub fn name(self) -> &'static str {
        match self {
            StoreKind::Block => "block",
            StoreKind::V1 => "v1",
        }
    }
}

impl Preset {
    /// Every preset, smallest first: the order the GUI offers them in.
    pub const ALL: [Preset; 3] = [Preset::Single, Preset::Stage0, Preset::Cluster];

    /// Its word (`--preset <word>`, the settings' key).
    pub fn name(self) -> &'static str {
        match self {
            Preset::Single => "single",
            Preset::Stage0 => "stage0",
            Preset::Cluster => "cluster",
        }
    }

    /// The preset `word` names (case and spaces aside).
    pub fn parse(word: &str) -> Option<Preset> {
        let w = word.trim().to_ascii_lowercase();
        Preset::ALL.into_iter().find(|p| p.name() == w)
    }

    /// The store it runs.
    pub fn store(self) -> StoreKind {
        match self {
            Preset::Single => StoreKind::Block,
            Preset::Stage0 | Preset::Cluster => StoreKind::V1,
        }
    }

    /// The starting shapes: the one table of the presets' numbers. The cluster map's layout is
    /// the store's own (k data and m spare pieces of every chunk).
    pub fn default_shape(self) -> Shape {
        let (k, m) = v1_layout();
        match self {
            Preset::Single => Shape {
                servers: 1,
                disks_per_server: 3,
                k: 1,
                m: 0,
            },
            Preset::Stage0 => Shape {
                servers: 1,
                disks_per_server: 12,
                k,
                m,
            },
            Preset::Cluster => Shape {
                servers: 6,
                disks_per_server: 2,
                k,
                m,
            },
        }
    }
}

/// The layout the cluster map stores every chunk in: k data and m spare pieces.
pub fn v1_layout() -> (u32, u32) {
    (as_u32(DATA_SHARDS), as_u32(PARITY_SHARDS))
}

fn as_u32(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// How many pieces of a chunk each of `servers` holds at most on the cluster map: the pieces
/// spread over as many servers as there are, each on a disk of its own.
fn pieces_per_server(servers: u32) -> u32 {
    as_u32(SHARDS).div_ceil(servers.max(1))
}

/// The servers a start without a preset has when it names no number: with three, one may fail and
/// the others go on.
pub const SERVERS: u32 = 3;

/// The disks each of `servers` gets on the cluster map when a start names no number. From three servers
/// on they are enough for writes to go on while one server is down: the others then take all six pieces
/// of a chunk, each on a disk of its own (3 servers: 3 disks each, 4 and more: 2). One server needs a
/// disk for each piece, and of two servers neither can do without the other.
#[must_use]
pub fn disks_for(servers: u32) -> u32 {
    match servers {
        0..=2 => pieces_per_server(servers),
        _ => pieces_per_server(servers - 1).max(2),
    }
}

/// What a preset starts: its servers, their disks, the layout of a chunk.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Shape {
    pub servers: u32,
    /// Data disks per server.
    pub disks_per_server: u32,
    /// Data pieces of a chunk: any k of them read it.
    pub k: u32,
    /// Spare pieces of a chunk: how many may be lost.
    pub m: u32,
}

impl Shape {
    /// `k+m`.
    pub fn layout(&self) -> String {
        format!("{}+{}", self.k, self.m)
    }

    /// Every server's disks together.
    pub fn disks(&self) -> u32 {
        self.servers.saturating_mul(self.disks_per_server)
    }

    /// Whether `store` runs this shape.
    ///
    /// # Errors
    /// Why not, in a sentence.
    pub fn check(&self, store: StoreKind) -> Result<(), String> {
        if !(1..=MAX_SERVERS).contains(&self.servers) {
            return Err(format!(
                "from 1 to {MAX_SERVERS} servers, not {}",
                self.servers
            ));
        }
        if !(1..=MAX_DISKS_PER_SERVER).contains(&self.disks_per_server) {
            return Err(format!(
                "from 1 to {MAX_DISKS_PER_SERVER} disks per server, not {}",
                self.disks_per_server
            ));
        }
        if self.k == 0 {
            return Err("a chunk needs at least one data piece".to_string());
        }
        match store {
            StoreKind::Block => {
                if self.k + self.m != self.servers {
                    return Err(format!(
                        "this store keeps one piece of every chunk on each server: {} needs {} servers, not {}",
                        self.layout(),
                        self.k + self.m,
                        self.servers
                    ));
                }
            }
            StoreKind::V1 => {
                let (k, m) = v1_layout();
                if (self.k, self.m) != (k, m) {
                    return Err(format!(
                        "the cluster map stores every chunk as {k} data and {m} spare pieces ({k}+{m}); other layouts are not supported yet"
                    ));
                }
                let per = pieces_per_server(self.servers);
                if self.disks_per_server < per {
                    return Err(format!(
                        "with {} servers each holds up to {per} pieces of a chunk, each on a disk of its own: give every server at least {per} disks",
                        self.servers
                    ));
                }
            }
        }
        Ok(())
    }

    /// The rule the cluster map places by: one datacenter, and every server holds at most its
    /// share of a chunk's pieces, so with as many servers as pieces each holds one and m servers
    /// may fail. One server is the one-server rule.
    pub fn rule(&self) -> Rule {
        Rule {
            max_per_dc: u8::try_from(SHARDS).unwrap_or(u8::MAX),
            max_per_server: u8::try_from(pieces_per_server(self.servers)).unwrap_or(u8::MAX),
            whole_dc: false,
            whole_server: false,
        }
    }
}

// ---- the cluster map's plan -----------------------------------------------------------------------

/// The cluster map a start places by, as plain data: its servers with their disks, the layout and
/// the rule. What an editor of the map shows and changes ([`MapChange`]); `dev up` makes the
/// first epoch from it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MapPlan {
    /// Data and spare pieces of a chunk.
    pub k: u32,
    pub m: u32,
    pub rule: Rule,
    /// In the order they join.
    pub servers: Vec<PlannedServer>,
}

/// A server of a [`MapPlan`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlannedServer {
    /// Its data disks.
    pub disks: u32,
}

/// A change to a [`MapPlan`]: what a running environment's next epoch does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "change")]
pub enum MapChange {
    /// One more server with this many disks. The rule stays.
    AddServer { disks: u32 },
    /// One more disk for the server at this index.
    AddDisk { server: usize },
}

impl MapPlan {
    /// The starting map of `shape`.
    pub fn of(shape: &Shape) -> MapPlan {
        MapPlan {
            k: shape.k,
            m: shape.m,
            rule: shape.rule(),
            servers: (0..shape.servers)
                .map(|_| PlannedServer {
                    disks: shape.disks_per_server,
                })
                .collect(),
        }
    }

    /// Every server's disks together.
    pub fn disks(&self) -> u32 {
        self.servers.iter().map(|s| s.disks).sum()
    }

    /// The plan after `change`.
    ///
    /// # Errors
    /// A server that is not there, a server with no disks, more than the environment takes.
    pub fn apply(&self, change: &MapChange) -> Result<MapPlan, String> {
        let mut next = self.clone();
        match *change {
            MapChange::AddServer { disks } => {
                if !(1..=MAX_DISKS_PER_SERVER).contains(&disks) {
                    return Err(format!(
                        "from 1 to {MAX_DISKS_PER_SERVER} disks, not {disks}"
                    ));
                }
                next.servers.push(PlannedServer { disks });
            }
            MapChange::AddDisk { server } => {
                let s = next
                    .servers
                    .get_mut(server)
                    .ok_or_else(|| format!("there is no server {server}"))?;
                if s.disks >= MAX_DISKS_PER_SERVER {
                    return Err(format!(
                        "a server takes at most {MAX_DISKS_PER_SERVER} disks"
                    ));
                }
                s.disks += 1;
            }
        }
        Ok(next)
    }
}

// ---- the settings ---------------------------------------------------------------------------------

/// The local environment's settings. Every field may be left open: a path is then found, a
/// service takes its default, a preset its default shape.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LocalConfig {
    /// The programs and folders it uses.
    pub paths: LocalPaths,
    /// The local services: on or off, and their ports.
    pub services: LocalServices,
    /// The VMs' size and kind.
    pub vms: VmSettings,
    /// The presets whose starting shape differs from [`Preset::default_shape`].
    pub shapes: BTreeMap<Preset, Shape>,
    /// Which program serves the stack's databases, and where it keeps them.
    pub db: DbSettings,
    /// The parts of the stack beside the storage and its services.
    pub stack: StackSettings,
}

/// The program that serves the stack's databases (the control plane's and the apps').
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DbEngine {
    /// AzCtl's own stand-in for Turso: the same requests over HTTP, SQLite underneath. A
    /// shipped AzCtl needs nothing else.
    #[default]
    Builtin,
    /// The external `sqld` (libSQL's server, what Turso runs): closest to Turso.
    Sqld,
}

impl DbEngine {
    /// Its word (the settings' value, `AZLIN_DEV_DB`).
    pub fn name(self) -> &'static str {
        match self {
            DbEngine::Builtin => "builtin",
            DbEngine::Sqld => "sqld",
        }
    }

    /// The engine `word` names (case and spaces aside).
    pub fn parse(word: &str) -> Option<DbEngine> {
        let w = word.trim().to_ascii_lowercase();
        [DbEngine::Builtin, DbEngine::Sqld]
            .into_iter()
            .find(|e| e.name() == w)
    }
}

/// Where the built-in database keeps its data.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DbStorage {
    /// A file in the state folder: the data survives a restart of the database or the stack.
    #[default]
    Disk,
    /// Memory only: fast, and gone when the database stops.
    Memory,
}

/// The stack's databases: none set, the built-in one on disk.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DbSettings {
    pub engine: Option<DbEngine>,
    /// Only the built-in engine reads it: sqld always keeps its data on disk.
    pub storage: Option<DbStorage>,
}

impl DbSettings {
    pub fn engine(&self) -> DbEngine {
        self.engine.unwrap_or_default()
    }

    pub fn storage(&self) -> DbStorage {
        self.storage.unwrap_or_default()
    }
}

/// The parts of the local stack that are not services of the storage ([`Role`]): on or off,
/// none meaning the default. They keep their ports on the base ([`APPS_DB_PORT`] and the next).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct StackSettings {
    /// The apps' own database (AzMeet's rooms and chat); none: on.
    pub apps_db: Option<bool>,
    /// The watcher Worker with its test webhook and its scheduled run; none: on.
    pub watcher: Option<bool>,
    /// AzMeet's rendezvous Worker; none: on.
    pub meet: Option<bool>,
    /// The token server runs as the Worker build (in workerd, through wrangler) instead of
    /// azctl's own, which starts at once; none: azctl's own.
    pub token_worker: Option<bool>,
}

impl StackSettings {
    pub fn apps_db_on(&self) -> bool {
        self.apps_db.unwrap_or(true)
    }

    pub fn watcher_on(&self) -> bool {
        self.watcher.unwrap_or(true)
    }

    pub fn meet_on(&self) -> bool {
        self.meet.unwrap_or(true)
    }

    pub fn token_worker(&self) -> bool {
        self.token_worker.unwrap_or(false)
    }
}

/// The programs and folders of the local environment; none: found by [`discover`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LocalPaths {
    /// The node program process mode runs (`azinit`, built with its dev feature).
    pub azinit: Option<PathBuf>,
    /// The image a VM boots: a built image's folder (holding `kernel`) or the kernel file.
    pub vm_image: Option<PathBuf>,
    /// The folder of the blank data disks a VM's disks are made from (`data-blank*.img.zst`).
    pub vm_disks: Option<PathBuf>,
    /// QEMU for x86 VMs.
    pub qemu_x86: Option<PathBuf>,
    /// QEMU for Arm VMs.
    pub qemu_arm: Option<PathBuf>,
    /// The database server standing in for Turso.
    pub sqld: Option<PathBuf>,
    /// The local iroh relay's program (when the relay is on).
    pub iroh_relay: Option<PathBuf>,
    /// AzDrive, which "Open AzDrive" starts on the local environment.
    pub azdrive: Option<PathBuf>,
    /// Where the environment keeps its state: its database, node folders and logs.
    pub state_dir: Option<PathBuf>,
}

/// Something of [`LocalPaths`] that discovery finds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Tool {
    Azinit,
    VmImage,
    VmDisks,
    QemuX86,
    QemuArm,
    Sqld,
    IrohRelay,
    AzDrive,
    StateDir,
}

impl Tool {
    /// Every one, in the order a settings page shows them.
    pub const ALL: [Tool; 9] = [
        Tool::Azinit,
        Tool::VmImage,
        Tool::VmDisks,
        Tool::QemuX86,
        Tool::QemuArm,
        Tool::Sqld,
        Tool::IrohRelay,
        Tool::AzDrive,
        Tool::StateDir,
    ];

    /// Its key in the settings (`paths.<key>`).
    pub fn key(self) -> &'static str {
        match self {
            Tool::Azinit => "azinit",
            Tool::VmImage => "vm_image",
            Tool::VmDisks => "vm_disks",
            Tool::QemuX86 => "qemu_x86",
            Tool::QemuArm => "qemu_arm",
            Tool::Sqld => "sqld",
            Tool::IrohRelay => "iroh_relay",
            Tool::AzDrive => "azdrive",
            Tool::StateDir => "state_dir",
        }
    }

    /// The program's file name; none for the folders and the image.
    pub fn program(self) -> Option<&'static str> {
        match self {
            Tool::Azinit => Some("azinit"),
            Tool::QemuX86 => Some("qemu-system-x86_64"),
            Tool::QemuArm => Some("qemu-system-aarch64"),
            Tool::Sqld => Some("sqld"),
            Tool::IrohRelay => Some("iroh-relay"),
            Tool::AzDrive => Some(if cfg!(windows) {
                "AzDrive.exe"
            } else {
                "AzDrive"
            }),
            Tool::VmImage | Tool::VmDisks | Tool::StateDir => None,
        }
    }
}

impl LocalPaths {
    /// The setting of `tool`.
    pub fn get(&self, tool: Tool) -> Option<&PathBuf> {
        match tool {
            Tool::Azinit => self.azinit.as_ref(),
            Tool::VmImage => self.vm_image.as_ref(),
            Tool::VmDisks => self.vm_disks.as_ref(),
            Tool::QemuX86 => self.qemu_x86.as_ref(),
            Tool::QemuArm => self.qemu_arm.as_ref(),
            Tool::Sqld => self.sqld.as_ref(),
            Tool::IrohRelay => self.iroh_relay.as_ref(),
            Tool::AzDrive => self.azdrive.as_ref(),
            Tool::StateDir => self.state_dir.as_ref(),
        }
    }

    /// Sets (or clears) the setting of `tool`.
    pub fn set(&mut self, tool: Tool, value: Option<PathBuf>) {
        let slot = match tool {
            Tool::Azinit => &mut self.azinit,
            Tool::VmImage => &mut self.vm_image,
            Tool::VmDisks => &mut self.vm_disks,
            Tool::QemuX86 => &mut self.qemu_x86,
            Tool::QemuArm => &mut self.qemu_arm,
            Tool::Sqld => &mut self.sqld,
            Tool::IrohRelay => &mut self.iroh_relay,
            Tool::AzDrive => &mut self.azdrive,
            Tool::StateDir => &mut self.state_dir,
        };
        *slot = value;
    }
}

/// A local service a start may run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    /// Sells test drives and hands out their keys.
    TokenServer,
    /// The S3 endpoint in front of the servers. Off: the first server's address is the endpoint.
    LoadBalancer,
    /// Breaks connections between the servers on purpose (partitions, latency) for chaos tests.
    FaultProxy,
    /// Issues the servers' certificates, as Let's Encrypt does in production.
    LocalCa,
    /// Stands in for the payment providers with test cards and accounts.
    PaymentSandbox,
    /// An iroh relay on this computer instead of the public ones.
    Relay,
}

impl Role {
    /// Every one, in the order a settings page shows them (and the checks name a clash by).
    pub const ALL: [Role; 6] = [
        Role::TokenServer,
        Role::LoadBalancer,
        Role::FaultProxy,
        Role::LocalCa,
        Role::PaymentSandbox,
        Role::Relay,
    ];

    /// Its key in the settings (`services.<key>`).
    pub fn key(self) -> &'static str {
        match self {
            Role::TokenServer => "token_server",
            Role::LoadBalancer => "load_balancer",
            Role::FaultProxy => "fault_proxy",
            Role::LocalCa => "local_ca",
            Role::PaymentSandbox => "payment_sandbox",
            Role::Relay => "relay",
        }
    }

    /// Its port on the default base.
    pub fn default_port(self) -> u16 {
        match self {
            Role::TokenServer => TOKEN_PORT,
            Role::LoadBalancer => LB_PORT,
            Role::FaultProxy => PROXY_ADMIN_PORT,
            Role::LocalCa => ACME_PORT,
            Role::PaymentSandbox => SANDBOX_PORT,
            Role::Relay => RELAY_PORT,
        }
    }

    /// Whether it runs when nothing says.
    pub fn on_by_default(self) -> bool {
        !matches!(self, Role::FaultProxy | Role::Relay)
    }
}

/// A service's switch and port.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Service {
    /// On or off; none: [`Role::on_by_default`].
    pub enabled: Option<bool>,
    /// Its port; none: its default on the port base.
    pub port: Option<u16>,
}

/// The local services.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LocalServices {
    /// Every port keeps its distance to this one (sqld's); none: [`DEFAULT_PORT_BASE`].
    pub port_base: Option<u16>,
    pub token_server: Service,
    pub load_balancer: Service,
    pub fault_proxy: Service,
    pub local_ca: Service,
    pub payment_sandbox: Service,
    pub relay: Service,
}

impl LocalServices {
    pub fn get(&self, role: Role) -> &Service {
        match role {
            Role::TokenServer => &self.token_server,
            Role::LoadBalancer => &self.load_balancer,
            Role::FaultProxy => &self.fault_proxy,
            Role::LocalCa => &self.local_ca,
            Role::PaymentSandbox => &self.payment_sandbox,
            Role::Relay => &self.relay,
        }
    }

    pub fn get_mut(&mut self, role: Role) -> &mut Service {
        match role {
            Role::TokenServer => &mut self.token_server,
            Role::LoadBalancer => &mut self.load_balancer,
            Role::FaultProxy => &mut self.fault_proxy,
            Role::LocalCa => &mut self.local_ca,
            Role::PaymentSandbox => &mut self.payment_sandbox,
            Role::Relay => &mut self.relay,
        }
    }

    /// Whether `role` runs.
    pub fn on(&self, role: Role) -> bool {
        self.get(role).enabled.unwrap_or(role.on_by_default())
    }

    /// The port base.
    pub fn base(&self) -> u16 {
        self.port_base.unwrap_or(DEFAULT_PORT_BASE)
    }

    /// The port `role` listens on: its own, else its default on the base.
    pub fn port_of(&self, role: Role) -> u16 {
        self.get(role)
            .port
            .unwrap_or_else(|| on_base(self.base(), role.default_port()))
    }

    /// The role whose default port is `default`, if it has a port of its own: what `dev::port`
    /// answers instead of the port on the base.
    pub fn own_port(&self, default: u16) -> Option<u16> {
        Role::ALL
            .into_iter()
            .find(|r| r.default_port() == default)
            .and_then(|r| self.get(r).port)
    }
}

/// The VMs' size and kind.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct VmSettings {
    /// Each VM's memory, MB; none: what the preset or the layout gives a server.
    pub memory_mb: Option<u32>,
    /// Each VM's processor cores; none: 2.
    pub cpus: Option<u32>,
    /// The VM profile (one of the `qemu-` hardware profiles); none: this machine's arch.
    pub profile: Option<String>,
    /// The size of a disk Add disk plugs into a running VM, GiB; none: 4.
    pub new_disk_gib: Option<u32>,
}

/// The least memory a VM may get, MB.
pub const MIN_VM_MEMORY_MB: u32 = 512;
/// The most cores a VM may get.
pub const MAX_VM_CPUS: u32 = 64;

/// Something a check refused: the setting (`services.relay.port`) and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Problem {
    pub field: String,
    pub message: String,
}

impl Problem {
    fn new(field: impl Into<String>, message: impl Into<String>) -> Problem {
        Problem {
            field: field.into(),
            message: message.into(),
        }
    }
}

impl LocalConfig {
    /// The shape `preset` starts from.
    pub fn shape(&self, preset: Preset) -> Shape {
        self.shapes
            .get(&preset)
            .copied()
            .unwrap_or_else(|| preset.default_shape())
    }

    /// The settings the CLI's variables name (`var` reads one; a number or a word that does not
    /// read sets nothing): `AZLIN_AZINIT`, `AZLIN_SQLD`, `AZLIN_DEV_STATE`, `AZLIN_DEV_PORT_BASE`,
    /// `AZLIN_PAY_SANDBOX_PORT`, `AZLIN_VM_MEMORY_MB`, `AZLIN_VM_CPUS`, `AZLIN_DEV_DB`
    /// (`builtin` or `sqld`), `AZLIN_DEV_DB_MEMORY` (`1`: the built-in one in memory).
    pub fn from_vars(var: impl Fn(&str) -> Option<String>) -> LocalConfig {
        let text = |n: &str| {
            var(n)
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
        };
        let path = |n: &str| text(n).map(PathBuf::from);
        let mut c = LocalConfig::default();
        c.paths.azinit = path("AZLIN_AZINIT");
        c.paths.sqld = path("AZLIN_SQLD");
        c.paths.state_dir = path("AZLIN_DEV_STATE");
        c.services.port_base = text("AZLIN_DEV_PORT_BASE").and_then(|v| v.parse().ok());
        c.services.payment_sandbox.port =
            text("AZLIN_PAY_SANDBOX_PORT").and_then(|v| v.parse().ok());
        c.vms.memory_mb = text("AZLIN_VM_MEMORY_MB").and_then(|v| v.parse().ok());
        c.vms.cpus = text("AZLIN_VM_CPUS").and_then(|v| v.parse().ok());
        c.db.engine = text("AZLIN_DEV_DB").and_then(|v| DbEngine::parse(&v));
        c.db.storage = text("AZLIN_DEV_DB_MEMORY")
            .filter(|v| v == "1")
            .map(|_| DbStorage::Memory);
        c
    }

    /// These settings with `over`'s on top: what `over` sets wins, what it leaves open stays.
    pub fn overlay(&self, over: &LocalConfig) -> LocalConfig {
        let mut c = self.clone();
        for t in Tool::ALL {
            if let Some(p) = over.paths.get(t) {
                c.paths.set(t, Some(p.clone()));
            }
        }
        c.services.port_base = over.services.port_base.or(c.services.port_base);
        for r in Role::ALL {
            let (o, s) = (*over.services.get(r), c.services.get_mut(r));
            s.enabled = o.enabled.or(s.enabled);
            s.port = o.port.or(s.port);
        }
        c.vms.memory_mb = over.vms.memory_mb.or(c.vms.memory_mb);
        c.vms.cpus = over.vms.cpus.or(c.vms.cpus);
        c.vms.profile = over.vms.profile.clone().or(c.vms.profile);
        c.vms.new_disk_gib = over.vms.new_disk_gib.or(c.vms.new_disk_gib);
        c.shapes.extend(over.shapes.iter().map(|(p, s)| (*p, *s)));
        c.db.engine = over.db.engine.or(c.db.engine);
        c.db.storage = over.db.storage.or(c.db.storage);
        c.stack.apps_db = over.stack.apps_db.or(c.stack.apps_db);
        c.stack.watcher = over.stack.watcher.or(c.stack.watcher);
        c.stack.meet = over.stack.meet.or(c.stack.meet);
        c.stack.token_worker = over.stack.token_worker.or(c.stack.token_worker);
        c
    }

    /// What is wrong with these settings, in the order a settings page shows them (paths aside:
    /// [`LocalConfig::check_paths`] looks at the disk).
    pub fn check(&self) -> Vec<Problem> {
        let mut p = Vec::new();
        if let Some(base) = self.services.port_base {
            if let Err(e) = port_base_ok(base) {
                p.push(Problem::new("services.port_base", e));
            }
        }
        p.extend(self.check_ports());
        for preset in Preset::ALL {
            if let Err(e) = self.shape(preset).check(preset.store()) {
                p.push(Problem::new(format!("shapes.{}", preset.name()), e));
            }
        }
        if let Some(mb) = self.vms.memory_mb.filter(|mb| *mb < MIN_VM_MEMORY_MB) {
            p.push(Problem::new(
                "vms.memory_mb",
                format!("a VM needs at least {MIN_VM_MEMORY_MB} MB, not {mb}"),
            ));
        }
        if let Some(n) = self.vms.cpus.filter(|n| !(1..=MAX_VM_CPUS).contains(n)) {
            p.push(Problem::new(
                "vms.cpus",
                format!("from 1 to {MAX_VM_CPUS} cores, not {n}"),
            ));
        }
        if self.vms.new_disk_gib == Some(0) {
            p.push(Problem::new(
                "vms.new_disk_gib",
                "a new disk needs at least 1 GiB",
            ));
        }
        p
    }

    /// The ports of the services that run: each between 1024 and 65535, none another's, none a
    /// port the stack keeps for sqld, the load balancer's admin, the off-site stand-in or the
    /// nodes.
    fn check_ports(&self) -> Vec<Problem> {
        let s = &self.services;
        let base = s.base();
        let mut fixed: Vec<(u16, u16, &str)> = vec![
            (on_base(base, SQLD_PORT), 1, "the database"),
            (on_base(base, DAV_PORT), 2, "the off-site stand-in"),
            (
                on_base(base, NODE_S3_PORT),
                NODE_PORT_ROOM,
                "the servers' S3 ports",
            ),
            (
                on_base(base, NODE_ADMIN_PORT),
                NODE_PORT_ROOM,
                "the servers' admin ports",
            ),
            (
                on_base(base, NODE_CLUSTER_PORT),
                NODE_PORT_ROOM,
                "the servers' cluster ports",
            ),
            (
                on_base(base, PROXY_BASE_PORT),
                PROXY_PORT_ROOM,
                "the fault proxy's listeners",
            ),
        ];
        if s.on(Role::LoadBalancer) {
            fixed.push((on_base(base, LB_ADMIN_PORT), 1, "the load balancer's admin"));
        }
        if s.on(Role::Relay) {
            fixed.push((
                s.port_of(Role::Relay).saturating_add(1),
                1,
                "the relay's metrics",
            ));
        }
        let st = &self.stack;
        if st.apps_db_on() {
            fixed.push((on_base(base, APPS_DB_PORT), 1, "the apps' database"));
        }
        if st.watcher_on() {
            fixed.push((on_base(base, WATCHER_PORT), 1, "the watcher"));
            fixed.push((on_base(base, HOOK_PORT), 1, "the watcher's test webhook"));
        }
        if st.meet_on() {
            fixed.push((on_base(base, MEET_PORT), 1, "AzMeet's server"));
        }
        let mut taken: Vec<(u16, Role)> = Vec::new();
        let mut p = Vec::new();
        for r in Role::ALL.into_iter().filter(|r| s.on(*r)) {
            let port = s.port_of(r);
            let field = format!("services.{}.port", r.key());
            if port < 1024 {
                p.push(Problem::new(
                    field,
                    format!("a port from 1024 to 65535, not {port}"),
                ));
                continue;
            }
            if let Some((_, other)) = taken.iter().find(|(q, _)| *q == port) {
                p.push(Problem::new(
                    field,
                    format!("port {port} is also the {}'s", role_words(*other)),
                ));
                continue;
            }
            if let Some((_, _, what)) = fixed
                .iter()
                .find(|(start, room, _)| (*start..start.saturating_add(*room)).contains(&port))
            {
                p.push(Problem::new(
                    field,
                    format!("port {port} is kept for {what}"),
                ));
                continue;
            }
            taken.push((port, r));
        }
        p
    }

    /// The chosen programs and folders that are not there (`look` sees the disk).
    pub fn check_paths(&self, look: &dyn Look) -> Vec<Problem> {
        Tool::ALL
            .into_iter()
            .filter_map(|t| {
                let path = self.paths.get(t)?;
                let ok = match t {
                    // made at the start when it is not there yet
                    Tool::StateDir => !look.is_file(path),
                    _ => present(t, path, look),
                };
                (!ok).then(|| {
                    Problem::new(
                        format!("paths.{}", t.key()),
                        format!("{} is not there", path.display()),
                    )
                })
            })
            .collect()
    }
}

/// A service in words, for the checks' sentences.
fn role_words(r: Role) -> &'static str {
    match r {
        Role::TokenServer => "token server",
        Role::LoadBalancer => "load balancer",
        Role::FaultProxy => "fault proxy",
        Role::LocalCa => "local CA",
        Role::PaymentSandbox => "payment sandbox",
        Role::Relay => "relay",
    }
}

// ---- discovery ------------------------------------------------------------------------------------

/// What discovery may look at: files and folders. The disk itself in a run ([`OnDisk`]), a
/// made-up one in a test.
pub trait Look {
    fn is_file(&self, p: &Path) -> bool;
    fn is_dir(&self, p: &Path) -> bool;
    /// The entries of a folder (none: it is not there).
    fn list(&self, p: &Path) -> Vec<PathBuf>;
}

/// The disk of this machine.
pub struct OnDisk;

impl Look for OnDisk {
    #[expect(
        clippy::disallowed_methods,
        reason = "ARCH30-3 B tool discovery over the disk: a path that cannot be looked at is 'not there', so the next candidate is tried, and a chosen path that is missing is a problem `check_paths` names (a refusal, never a replacement)"
    )]
    fn is_file(&self, p: &Path) -> bool {
        p.is_file()
    }
    #[expect(
        clippy::disallowed_methods,
        reason = "ARCH30-3 B tool discovery over the disk: a folder that cannot be looked at is 'not there', so the next candidate is tried, and a chosen folder that is missing is a problem `check_paths` names (a refusal, never a replacement)"
    )]
    fn is_dir(&self, p: &Path) -> bool {
        p.is_dir()
    }
    fn list(&self, p: &Path) -> Vec<PathBuf> {
        let mut v: Vec<PathBuf> = std::fs::read_dir(p)
            .map(|rd| rd.flatten().map(|e| e.path()).collect())
            .unwrap_or_default();
        v.sort();
        v
    }
}

/// Where discovery looks: read from this machine by the caller, made up by a test.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Places {
    /// The running program (azctl, or a program that links it).
    pub exe: Option<PathBuf>,
    /// The checkout the program runs from (the folder holding `iso/`), if it runs from one.
    pub repo: Option<PathBuf>,
    /// The folders of `PATH`, in order.
    pub path: Vec<PathBuf>,
    /// Homebrew's program folders.
    pub homebrew: Vec<PathBuf>,
    /// The user's home folder.
    pub home: Option<PathBuf>,
    /// azctl's download cache (`build fetch` puts sqld there).
    pub cache: Option<PathBuf>,
    /// This machine is an Arm one: its own VM image line comes first.
    pub arm: bool,
}

/// The standard Homebrew program folders: Apple silicon, Intel Macs, Linux.
pub const HOMEBREW_BINS: [&str; 3] = [
    "/opt/homebrew/bin",
    "/usr/local/bin",
    "/home/linuxbrew/.linuxbrew/bin",
];

impl Places {
    /// This machine's places: `var` reads its variables (`PATH`, `HOME`, `HOMEBREW_PREFIX`),
    /// `repo` and `cache` are what azctl knows of them.
    pub fn of_this_machine(
        var: impl Fn(&str) -> Option<String>,
        repo: Option<PathBuf>,
        cache: Option<PathBuf>,
    ) -> Places {
        let path = var("PATH")
            .map(|p| std::env::split_paths(&p).collect())
            .unwrap_or_default();
        let mut homebrew: Vec<PathBuf> = var("HOMEBREW_PREFIX")
            .map(|p| PathBuf::from(p).join("bin"))
            .into_iter()
            .collect();
        for b in HOMEBREW_BINS {
            let b = PathBuf::from(b);
            if !homebrew.contains(&b) {
                homebrew.push(b);
            }
        }
        Places {
            exe: std::env::current_exe().ok(),
            repo,
            path,
            homebrew,
            home: var("HOME").map(PathBuf::from),
            cache,
            arm: Arch::of_this_build() == Some(Arch::Arm64),
        }
    }
}

/// Where a candidate was found.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    /// The settings name it.
    Setting,
    /// In the running program's folder.
    BesideProgram,
    /// Inside the running program's app bundle.
    AppBundle,
    /// The checkout's release build.
    RepoRelease,
    /// The checkout's debug build.
    RepoDebug,
    /// A folder of `PATH`.
    Path,
    /// A Homebrew folder.
    Homebrew,
    /// What azctl downloaded.
    Download,
    /// The checkout's built images (`iso/out`).
    RepoOut,
    /// The checkout's own folder for it.
    Repo,
    /// A folder in the home folder.
    Home,
    /// An installed app (`/Applications`, the home folder's `Applications`).
    Installed,
}

/// One place a program or folder could be.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Candidate {
    pub path: PathBuf,
    pub source: Source,
    /// It is there.
    pub found: bool,
}

/// Why [`resolve`] has nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Missing {
    /// Not set and found nowhere.
    NotFound(Tool),
    /// The settings name one that is not there.
    SettingGone(Tool, PathBuf),
}

/// The kernel of an image setting: the file itself, or the `kernel` in the folder.
pub fn kernel_of(image: &Path, look: &dyn Look) -> Option<PathBuf> {
    if look.is_file(image) {
        return Some(image.to_path_buf());
    }
    let k = image.join("kernel");
    look.is_file(&k).then_some(k)
}

/// The file that makes a folder one of blank VM disks.
pub const BLANK_DISK: &str = "data-blank.img.zst";

/// Whether `path` is a `tool` that can be used.
fn present(tool: Tool, path: &Path, look: &dyn Look) -> bool {
    match tool {
        Tool::VmImage => kernel_of(path, look).is_some(),
        Tool::VmDisks => look.is_file(&path.join(BLANK_DISK)),
        Tool::StateDir => look.is_dir(path),
        _ => look.is_file(path),
    }
}

/// Where `tool` could be on this machine, in the order it is looked for, each with its source
/// and whether it is there: beside the running program, inside its app bundle, the checkout's
/// builds, `PATH`, Homebrew, azctl's downloads, the checkout's built images and folders, the
/// home folder. A place that comes twice is listed once.
pub fn discover(tool: Tool, places: &Places, look: &dyn Look) -> Vec<Candidate> {
    let mut v: Vec<(PathBuf, Source)> = Vec::new();
    let repo = places.repo.as_deref();
    match tool {
        Tool::VmImage => {
            if let Some(r) = repo {
                let arch = if places.arm { Arch::Arm64 } else { Arch::X86 };
                let own = image_line(arch, arch.baseline());
                let mut images: Vec<PathBuf> = look
                    .list(&r.join("iso").join("out").join("images"))
                    .into_iter()
                    .filter(|d| look.is_file(&d.join("kernel")))
                    .collect();
                images
                    .sort_by_key(|d| (d.file_name().is_none_or(|n| n != own.as_str()), d.clone()));
                v.extend(images.into_iter().map(|d| (d, Source::RepoOut)));
            }
        }
        Tool::VmDisks => {
            if let Some(r) = repo {
                v.push((r.join("iso").join("out"), Source::RepoOut));
            }
        }
        Tool::StateDir => {
            if let Some(r) = repo {
                v.push((r.join("iso").join("dev").join("state"), Source::Repo));
            }
            if let Some(h) = &places.home {
                v.push((
                    h.join(".local").join("share").join("azlin").join("dev"),
                    Source::Home,
                ));
            }
        }
        _ => {
            let Some(name) = tool.program() else {
                return Vec::new();
            };
            if tool == Tool::Azinit {
                if let Some(exe) = &places.exe {
                    v.push((exe.with_file_name(name), Source::BesideProgram));
                    if let Some(resources) = bundle_resources(exe) {
                        v.push((resources.join(name), Source::AppBundle));
                    }
                }
                if let Some(r) = repo {
                    let target = r.join("iso").join("target");
                    v.push((target.join("release").join(name), Source::RepoRelease));
                    v.push((target.join("debug").join(name), Source::RepoDebug));
                }
            }
            if tool == Tool::IrohRelay {
                // what local/relay.sh installs: a folder per version in azlin's cache
                if let Some(h) = &places.home {
                    let cache = h.join(".cache").join("azlin");
                    for d in look.list(&cache) {
                        if d.file_name()
                            .and_then(|n| n.to_str())
                            .is_some_and(|n| n.starts_with("iroh-relay-"))
                        {
                            v.push((d.join("bin").join(name), Source::Download));
                        }
                    }
                }
            }
            if tool == Tool::AzDrive {
                // the installed app, then a build in the azul checkout beside this one
                for apps in [
                    Some(PathBuf::from("/Applications")),
                    places.home.as_ref().map(|h| h.join("Applications")),
                ]
                .into_iter()
                .flatten()
                {
                    let app = apps
                        .join("AzDrive.app")
                        .join("Contents")
                        .join("MacOS")
                        .join(name);
                    v.push((app, Source::Installed));
                }
                if let Some(azul) = repo.and_then(Path::parent).map(|p| p.join("azul")) {
                    v.push((
                        azul.join("target").join("release").join(name),
                        Source::RepoRelease,
                    ));
                }
            }
            v.extend(places.path.iter().map(|d| (d.join(name), Source::Path)));
            v.extend(
                places
                    .homebrew
                    .iter()
                    .map(|d| (d.join(name), Source::Homebrew)),
            );
            if tool == Tool::Sqld {
                if let Some(c) = &places.cache {
                    v.push((c.join("sqld").join("sqld"), Source::Download));
                }
            }
        }
    }
    let mut out: Vec<Candidate> = Vec::new();
    for (path, source) in v {
        if out.iter().any(|c| c.path == path) {
            continue;
        }
        let found = present(tool, &path, look);
        out.push(Candidate {
            path,
            source,
            found,
        });
    }
    out
}

/// The `Contents/Resources` folder of the app bundle `exe` runs from (`X.app/Contents/MacOS/X`).
fn bundle_resources(exe: &Path) -> Option<PathBuf> {
    let macos = exe.parent()?;
    let contents = macos.parent()?;
    let app = contents.parent()?;
    let is_bundle = macos.file_name()? == "MacOS"
        && contents.file_name()? == "Contents"
        && app.extension()? == "app";
    is_bundle.then(|| contents.join("Resources"))
}

/// The candidates a settings page shows for `tool`: the setting first (when there is one), what
/// the chosen image implies (its blank disks beside it), then [`discover`]'s.
pub fn candidates(
    tool: Tool,
    cfg: &LocalConfig,
    places: &Places,
    look: &dyn Look,
) -> Vec<Candidate> {
    let mut v = Vec::new();
    if let Some(p) = cfg.paths.get(tool) {
        v.push(Candidate {
            path: p.clone(),
            source: Source::Setting,
            found: present(tool, p, look),
        });
    }
    if tool == Tool::VmDisks {
        // a built image's folder is `<out>/images/<line>`: its blank disks are in `<out>`
        let out = cfg
            .paths
            .vm_image
            .as_deref()
            .and_then(|i| kernel_of(i, look))
            .and_then(|k| Some(k.parent()?.parent()?.parent()?.to_path_buf()));
        if let Some(out) = out.filter(|o| look.is_file(&o.join(BLANK_DISK))) {
            v.push(Candidate {
                path: out,
                source: Source::RepoOut,
                found: true,
            });
        }
    }
    for c in discover(tool, places, look) {
        if !v.iter().any(|x: &Candidate| x.path == c.path) {
            v.push(c);
        }
    }
    v
}

/// What the environment uses for `tool`: the setting (even when another is found: a choice is
/// never replaced silently), else the first one found. The state folder always resolves: it is
/// made at the start.
///
/// # Errors
/// The setting names one that is not there; nothing set and nothing found.
pub fn resolve(
    tool: Tool,
    cfg: &LocalConfig,
    places: &Places,
    look: &dyn Look,
) -> Result<Candidate, Missing> {
    if let Some(p) = cfg.paths.get(tool) {
        let found = present(tool, p, look);
        if found || tool == Tool::StateDir {
            return Ok(Candidate {
                path: p.clone(),
                source: Source::Setting,
                found,
            });
        }
        return Err(Missing::SettingGone(tool, p.clone()));
    }
    let list = candidates(tool, cfg, places, look);
    // the first place, whether its folder is there yet or not: a start makes it
    if tool == Tool::StateDir {
        return list.into_iter().next().ok_or(Missing::NotFound(tool));
    }
    list.into_iter()
        .find(|c| c.found)
        .ok_or(Missing::NotFound(tool))
}

// ---- the report a settings page shows -------------------------------------------------------------

/// When a start needs a program or folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Need {
    /// Every start.
    Always,
    /// A start with the servers as processes on this computer.
    Processes,
    /// A start with the servers as VMs.
    Vms,
    /// No start: the tools around it (the Workers' local run), or QEMU of the other arch.
    Optional,
}

/// One program or folder as a settings page shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolReport {
    pub tool: Tool,
    /// What the environment uses: the setting, else the first found. None: nothing (a chosen
    /// one that is gone stands for nothing; nothing else is taken in its place).
    pub used: Option<Candidate>,
    /// Every place looked at, the setting first ([`candidates`]).
    pub candidates: Vec<Candidate>,
    /// What the used one says of its version (a program's `--version`, an image's manifest).
    pub version: Option<String>,
    pub need: Need,
}

/// The local settings as a settings page shows them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalReport {
    /// Every program and folder, in [`Tool::ALL`]'s order.
    pub items: Vec<ToolReport>,
    /// What the checks refuse, the paths' too.
    pub problems: Vec<Problem>,
    /// The VM profiles a VM can be.
    pub vm_profiles: Vec<String>,
}

#[cfg(test)]
#[path = "localcfg_tests.rs"]
mod tests;
