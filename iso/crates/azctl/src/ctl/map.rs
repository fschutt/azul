//! `azctl map`: the cluster map from the operator's side.
//!
//! The next epoch is prepared as a DRAFT on this machine (`<config>/<env>/map-draft.json`): `map
//! init`, `map rule`, `map dc add`, `server add` / `confirm` / `drain` / `remove` and `disk
//! add` / `state` / `weight` / `replace` all edit it. `map plan` is the dry run against the
//! published epoch: the shard positions that move, the bytes and the time at the link's speed,
//! what the layout survives, and the burn-in gate (a disk becomes `In` only with a passed burn-in
//! record of its own server for its serial). `map apply` signs the draft with the operator's map
//! key ([`keys`]; keychain `<env>/map-key`, never the token master) and inserts it into
//! `cluster_maps`; the nodes take it on their next poll, and `map progress` shows how far it spread.
//!
//! This computer remembers the newest map of every cluster ([`super::seen`]) and keeps a copy of it.
//! A control database that holds an older one, because somebody deleted rows or restored a backup,
//! gets the newer ones back before anything new is published ([`look`]).
//!
//! Two signed maps with one number stop every step that builds on the map, until the root key says which one counts ([`settle()`]).
//!
//! A map that was not signed on this computer is shown before the next one is signed on top of it ([`unread()`]).
//!
//! The pure editing steps are functions over the draft, so the tests drive them without Turso.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;

use azlin_clusterkeys::identity::{check_keys, Reason};
use azlin_proto::args;
use azlin_proto::control::{Heard, Node};
use azlin_proto::inventory::{BurnInRecord, DiskRole, Inventory, Verdict};
use azlin_proto::node_toml::NATIVE_PORT;
use azlin_proto::placement::diff::{self, Plan};
use azlin_proto::placement::gate::{self, Evidence, Stopped};
use azlin_proto::placement::map::{
    ClusterMap, Dc, DcId, Disk, DiskId, DiskState, Founding, MapError, Rule, Server, ServerId,
    ServerState, VoterCount,
};
use azlin_proto::placement::mark::MapMark;
use azlin_proto::placement::names::{BoxId, LinkId, MapHash};
use azlin_proto::placement::sign::{self, Dispute, Issuer, MapMemory, MapRow, MapTrust};
use azlin_proto::units::Secs;
use serde::{Deserialize, Serialize};

use azinit::util::now;

use super::config::config_dir;
use super::control::Ctl;
use super::env::Env;
use super::out::{self, Action};
use super::seen::Seen;
use super::target::{Target, TargetKind, Targets};

pub mod changes;
pub mod keys;
pub mod root;
pub mod rotate;
pub mod rows;
pub mod settle;
pub mod sign_up;
pub mod trusted;
pub mod unread;

pub use keys::{
    key_doc, key_init, key_init_for, key_init_with, key_rotate_with, key_rows, key_text, map_key,
    own_card, own_card_checked, own_issuer, own_trust, price_anchor, signing_key, OldKey, Root,
};
pub use root::RootArgs;
pub use rotate::{rotate, NotSignedHere};
pub use rows::drop_rows;
pub use settle::{settle, Answers};
pub use sign_up::{set_sign_up, SignUpArgs};
pub use trusted::{first_group_key, group_key, name_group_key, name_payments_key, payments_key};
pub use unread::{unread, UnreadMap};

pub const DEFAULT_CLUSTER: &str = "eu1";

/// The link speed `map plan` estimates with when the operator names none: 10 Gbit/s at 80 %.
pub const DEFAULT_LINK_BYTES_PER_SEC: u64 = 1_000_000_000;

/// A server `server add` registered that has not reported its hardware yet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingServer {
    /// The node id and name `server add` registered.
    pub id: ServerId,
    pub name: String,
    /// The datacenter it goes into.
    pub dc: DcId,
    /// When it was added, unix seconds.
    pub added_at: i64,
}

/// A disk `server confirm` or `disk replace` refused, and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RefusedDisk {
    /// The server and the disk (its tag, its device name, its model) that admission refused.
    pub server: ServerId,
    pub tag: String,
    pub dev: String,
    pub model: String,
    /// Admission's reason, shown to the operator.
    pub why: String,
}

/// The next epoch in preparation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Draft {
    /// The file's format version.
    pub v: u32,
    /// The published epoch the draft builds on (0: nothing published yet); `map apply` refuses a
    /// draft whose base is no longer the newest epoch. The hash of that epoch is the map's `prev`.
    pub base_epoch: u64,
    /// The next epoch's map.
    pub map: ClusterMap,
    /// Servers waiting for their first hardware report.
    #[serde(default)]
    pub pending: Vec<PendingServer>,
    /// Serials by map disk id, from the servers' sealed reports: what the burn-in gate matches.
    /// The draft lives only on the operator's machine.
    #[serde(default)]
    pub serials: BTreeMap<DiskId, String>,
    /// Disks that `server confirm` refused, with the reason, until the server is confirmed again.
    #[serde(default)]
    pub refused: Vec<RefusedDisk>,
    /// The cluster-map editor's steps on the draft, oldest first: who did what and when, and the
    /// map before each (its Undo puts that back). The command line and the Add-server wizard
    /// change the draft without a step.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub steps: Vec<super::mapedit::DraftStep>,
}

impl Draft {
    /// A draft on top of the `published` map.
    pub fn on(published: &ClusterMap, now: i64) -> Draft {
        Draft {
            base_epoch: published.epoch,
            ..Draft::first(published.successor(now))
        }
    }

    /// The draft of a cluster that has no map yet, with its first one.
    pub fn first(map: ClusterMap) -> Draft {
        Draft {
            v: 1,
            base_epoch: 0,
            map,
            pending: Vec::new(),
            serials: BTreeMap::new(),
            refused: Vec::new(),
            steps: Vec::new(),
        }
    }
}

pub fn draft_path(env: &str) -> PathBuf {
    config_dir().join(env).join("map-draft.json")
}

pub fn load_draft(env: &str) -> anyhow::Result<Option<Draft>> {
    let p = draft_path(env);
    match std::fs::read(&p) {
        Ok(b) => Ok(Some(
            serde_json::from_slice(&b).map_err(|e| anyhow::anyhow!("{}: {e}", p.display()))?,
        )),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(anyhow::anyhow!("{}: {e}", p.display())),
    }
}

pub fn save_draft(env: &str, d: &Draft) -> anyhow::Result<()> {
    let p = draft_path(env);
    if let Some(dir) = p.parent() {
        std::fs::create_dir_all(dir)?;
    }
    azinit::util::durable::DurableFile::new(&p)
        .replace(&serde_json::to_vec_pretty(d)?)
        .map_err(|e| anyhow::anyhow!("{}: {e}", p.display()))
}

pub fn discard_draft(env: &str) -> anyhow::Result<()> {
    match std::fs::remove_file(draft_path(env)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
        _ => Ok(()),
    }
}

// ---- editing the draft ------------------------------------------------------------------------

fn bad(msg: impl Into<String>) -> anyhow::Error {
    out::err(out::USAGE, msg.into())
}

/// The datacenter named `name`, added when new.
pub fn ensure_dc(map: &mut ClusterMap, name: &str, metro: &str) -> DcId {
    if let Some(d) = map.dcs.iter().find(|d| d.name == name) {
        return d.id;
    }
    let id = map.next_dc_id();
    map.dcs.push(Dc {
        id,
        name: name.to_string(),
        metro: metro.to_string(),
    });
    id
}

pub fn set_rule(map: &mut ClusterMap, name: &str) -> anyhow::Result<()> {
    let rule = Rule::named(name).ok_or_else(|| {
        bad(format!(
            "no rule {name}: one-server, three-servers, three-dcs-one-server, three-dcs-two-servers, three-dcs, many-dcs"
        ))
    })?;
    map.set_rule(rule);
    Ok(())
}

/// Who runs the cluster, as an app shows it before somebody signs up.
pub fn set_operator(map: &mut ClusterMap, name: &str) -> anyhow::Result<()> {
    let name = name.trim();
    if name.is_empty() {
        return Err(bad("the name of who runs the cluster is empty"));
    }
    map.operator = name.to_string();
    Ok(())
}

/// How many servers vote in the metadata group (1, 3 or 5), and which ones may; `among` empty: every
/// server of the cluster.
pub fn set_voters(map: &mut ClusterMap, count: u8, among: &[ServerId]) -> anyhow::Result<()> {
    let voters = VoterCount::try_from(count).map_err(bad)?;
    if let Some(id) = among.iter().find(|id| !is_member(map, **id)) {
        return Err(out::err(
            out::NOT_FOUND,
            format!("server {id} is no server of the cluster"),
        ));
    }
    let mut eligible = among.to_vec();
    eligible.sort_unstable();
    eligible.dedup();
    let may = if eligible.is_empty() {
        map.members().count()
    } else {
        eligible.len()
    };
    if may < voters.count() {
        return Err(out::err(
            out::REFUSED,
            format!("{count} servers shall vote, and {may} may"),
        ));
    }
    map.voters = voters;
    map.meta_eligible = eligible;
    Ok(())
}

/// The number of receipts that fits the rule and the servers there are ([`ClusterMap::receipts_by_rule`]). Nobody chooses it, so it is
/// worked out again wherever a map is checked or signed: a drained server gives no receipt any more, and a map that still waits for his
/// is refused.
pub fn settle_receipts(map: &mut ClusterMap) {
    map.receipts_needed = map.receipts_by_rule();
}

fn is_member(map: &ClusterMap, id: ServerId) -> bool {
    map.members().any(|s| s.id == id)
}

/// The number of voters that fits the servers there are. One becomes three as soon as three servers may
/// vote: one voter among three servers stops with its server. Five is the operator's choice
/// ([`set_voters`]) and stays while five may vote. With fewer servers than voters it goes down.
pub fn settle_voters(map: &mut ClusterMap) {
    let most = VoterCount::at_most(map.eligible().count());
    map.voters = match map.voters {
        VoterCount::One => most.min(VoterCount::Three),
        more => more.min(most),
    };
}

/// The seeds of a new cluster are its first servers, up to this many. Three are enough: a stranger
/// needs one that answers.
const SEEDS: usize = 3;

fn settle_seeds(map: &mut ClusterMap) {
    let missing = SEEDS.saturating_sub(map.seeds.len());
    let more: Vec<ServerId> = map
        .members()
        .map(|s| s.id)
        .filter(|id| !map.seeds.contains(id))
        .take(missing)
        .collect();
    map.seeds.extend(more);
}

/// Adds a server, or changes where it is reached when it is there already. The number of voters and
/// the seeds follow the servers.
///
/// Its number and its keys belong together for good. A server that was removed does not come back, and
/// a machine with new keys is a new server: with the old number it would take over what the others keep
/// for the old one.
pub fn put_server(map: &mut ClusterMap, s: Server) -> anyhow::Result<()> {
    if map.dc(s.dc).is_none() {
        return Err(bad(format!("datacenter {} is not in the map", s.dc)));
    }
    let refuse = |why: String| Err(out::err(out::REFUSED, why));
    match map.servers.iter_mut().find(|x| x.id == s.id) {
        Some(was) if was.state == ServerState::Removed => {
            return refuse(format!(
                "server {} ({}) was removed from the cluster, and a removed server never comes back: `azctl server add` takes its machine in as a new one",
                was.name, was.id
            ));
        }
        Some(was) if !was.same_keys(&s) => {
            return refuse(format!(
                "server {} ({}) has other keys in the map: `azctl server add` takes a machine with new keys in as a new server, and `azctl server remove {}` lets the old one go",
                was.name, was.id, was.id
            ));
        }
        Some(was) => *was = s,
        None => {
            if let Some(other) = map.servers.iter().find(|x| x.shares_a_key(&s)) {
                return refuse(format!(
                    "server {} ({}) has the key of server {} ({}) already: every server makes its own",
                    other.name, other.id, s.name, s.id
                ));
            }
            map.servers.push(s);
        }
    }
    settle_voters(map);
    settle_seeds(map);
    Ok(())
}

pub fn set_disk_state(map: &mut ClusterMap, disk: DiskId, state: DiskState) -> anyhow::Result<()> {
    let k = map
        .disk_mut(disk)
        .ok_or_else(|| out::err(out::NOT_FOUND, format!("no disk {disk} in the map")))?;
    if !k.state.may_become(state) {
        return Err(out::err(
            out::REFUSED,
            format!(
                "disk {disk} is {}; it cannot become {} (new -> burn-in -> in -> draining -> out; out is final)",
                k.state.as_str(),
                state.as_str()
            ),
        ));
    }
    k.state = state;
    Ok(())
}

pub fn set_disk_weight(
    map: &mut ClusterMap,
    disk: DiskId,
    weight_milli: u32,
) -> anyhow::Result<()> {
    if weight_milli > azlin_proto::placement::map::MAX_WEIGHT_MILLI {
        return Err(bad(
            "weight_milli is at most 10000 (1000 = the disk's full share)",
        ));
    }
    let k = map
        .disk_mut(disk)
        .ok_or_else(|| out::err(out::NOT_FOUND, format!("no disk {disk} in the map")))?;
    k.weight_milli = weight_milli;
    Ok(())
}

/// Adds a disk of `server` as `New` (burn-in follows); returns its id.
pub fn add_disk(
    map: &mut ClusterMap,
    server: ServerId,
    tag: &str,
    capacity_gb: u32,
    weight_milli: u32,
) -> anyhow::Result<DiskId> {
    if map.server(server).is_none() {
        return Err(out::err(
            out::NOT_FOUND,
            format!("no server {server} in the map"),
        ));
    }
    if map
        .disks_of(server)
        .any(|k| k.tag == tag && k.state != DiskState::Out)
    {
        return Err(out::err(
            out::REFUSED,
            format!("server {server} has disk {tag} already"),
        ));
    }
    let id = map.next_disk_id();
    map.disks.push(Disk {
        id,
        server,
        tag: tag.to_string(),
        capacity_gb,
        state: DiskState::New,
        weight_milli,
    });
    Ok(id)
}

/// `server drain`: every disk of the server that takes shards starts draining (its shards are
/// copied away while it still serves reads). The number of disks that changed.
pub fn drain_server(map: &mut ClusterMap, server: ServerId) -> anyhow::Result<usize> {
    if map.server(server).is_none() {
        return Err(out::err(
            out::NOT_FOUND,
            format!("no server {server} in the map"),
        ));
    }
    let mut n = 0;
    for k in map.disks.iter_mut().filter(|k| k.server == server) {
        match k.state {
            DiskState::In => {
                k.state = DiskState::Draining;
                n += 1;
            }
            DiskState::New | DiskState::BurnIn => {
                k.state = DiskState::Out;
                n += 1;
            }
            DiskState::Draining | DiskState::Out => {}
        }
    }
    Ok(n)
}

/// Why [`remove_server`] leaves a server where it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StaysIn {
    NotInTheMap {
        server: ServerId,
    },
    /// These disks take data in the published map: the shards on them need an epoch to move away first.
    HoldsShards {
        server: ServerId,
        disks: Vec<DiskId>,
    },
    /// It is the only one that was chosen to vote. An empty list means that every server may vote, and the
    /// group's keys are sealed to each one that may.
    OnlyVoter {
        server: ServerId,
    },
}

impl From<StaysIn> for anyhow::Error {
    fn from(why: StaysIn) -> anyhow::Error {
        match why {
            StaysIn::NotInTheMap { server } => {
                out::err(out::NOT_FOUND, format!("no server {server} in the map"))
            }
            StaysIn::HoldsShards { server, disks } => out::err(
                out::REFUSED,
                format!(
                    "server {server} still holds shards on disks {disks:?} in the published map: `server drain {server}`, `map apply`, wait for the moves, then remove (--force for a dead server)"
                ),
            ),
            StaysIn::OnlyVoter { server } => out::err(
                out::REFUSED,
                format!(
                    "server {server} is the only one that was chosen to vote, and without it every server could: `azctl map voters 1 --among <servers>` chooses others first"
                ),
            ),
        }
    }
}

/// `server remove`: the server's disks go `Out`. Without `force` only a server whose disks are
/// already draining in the published map (so its shards had an epoch to move away) is taken:
/// redundancy never drops by a removal. `force` is for a dead server whose shards are rebuilt.
///
/// # Errors
/// Why the server stays; the map is as it was.
pub fn remove_server(
    published: Option<&ClusterMap>,
    map: &mut ClusterMap,
    server: ServerId,
    force: bool,
) -> Result<usize, StaysIn> {
    if map.server(server).is_none() {
        return Err(StaysIn::NotInTheMap { server });
    }
    if map.meta_eligible == [server] {
        return Err(StaysIn::OnlyVoter { server });
    }
    if !force {
        let disks: Vec<DiskId> = published
            .map(|m| {
                m.disks_of(server)
                    .filter(|k| k.state == DiskState::In)
                    .map(|k| k.id)
                    .collect()
            })
            .unwrap_or_default();
        if !disks.is_empty() {
            return Err(StaysIn::HoldsShards { server, disks });
        }
    }
    let mut n = 0;
    for k in map
        .disks
        .iter_mut()
        .filter(|k| k.server == server && k.state != DiskState::Out)
    {
        k.state = DiskState::Out;
        n += 1;
    }
    if let Some(s) = map.servers.iter_mut().find(|s| s.id == server) {
        s.state = ServerState::Removed;
    }
    map.meta_eligible.retain(|v| *v != server);
    map.seeds.retain(|v| *v != server);
    settle_voters(map);
    settle_seeds(map);
    Ok(n)
}

/// Puts `new` in the place of the lost server `old`, whose disks go out. When `old` was chosen to vote, `new`
/// is chosen now. It joins before `old` goes, or five voters would become three on the way.
///
/// # Errors
/// As [`put_server`]; `old` is not in the map.
pub fn replace_server(
    published: Option<&ClusterMap>,
    map: &mut ClusterMap,
    old: ServerId,
    new: Server,
) -> anyhow::Result<()> {
    let id = new.id;
    put_server(map, new)?;
    if map.meta_eligible.contains(&old) && !map.meta_eligible.contains(&id) {
        map.meta_eligible.push(id);
        map.meta_eligible.sort_unstable();
    }
    remove_server(published, map, old, true)?;
    Ok(())
}

/// What `server confirm` did with a server's reported disks.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Confirmed {
    /// Disks put into the draft, now in burn-in: (disk id, tag, weight_milli).
    pub added: Vec<(DiskId, String, u32)>,
    /// Disks admission refused.
    pub refused: Vec<RefusedDisk>,
    /// Disks the draft has already.
    pub known: Vec<String>,
}

/// `server confirm`: every data disk of the report that admission takes goes into the draft and
/// straight into burn-in (`New` -> `BurnIn`); SMR, desktop and failing disks are refused with the
/// reason. `serials` (tag -> serial, unsealed) is kept for the burn-in gate.
pub fn confirm_server(
    draft: &mut Draft,
    server: ServerId,
    inv: &Inventory,
    serials: &BTreeMap<String, String>,
) -> anyhow::Result<Confirmed> {
    if draft.map.server(server).is_none() {
        return Err(out::err(
            out::NOT_FOUND,
            format!("server {server} is not in the draft: `server add` first"),
        ));
    }
    let mut out = Confirmed::default();
    draft.refused.retain(|r| r.server != server);
    for d in inv.disks.iter().filter(|d| d.role == DiskRole::Data) {
        if draft
            .map
            .disks_of(server)
            .any(|k| k.tag == d.tag && k.state != DiskState::Out)
        {
            out.known.push(d.tag.clone());
            continue;
        }
        match inv.admit_disk(d) {
            Verdict::Refuse { why } => {
                let r = RefusedDisk {
                    server,
                    tag: d.tag.clone(),
                    dev: d.dev.clone(),
                    model: d.model.clone(),
                    why,
                };
                draft.refused.push(r.clone());
                out.refused.push(r);
            }
            Verdict::Admit { weight_milli } => {
                let id = add_disk(
                    &mut draft.map,
                    server,
                    &d.tag,
                    inv.map_capacity_gb(d),
                    weight_milli,
                )?;
                set_disk_state(&mut draft.map, id, DiskState::BurnIn)?;
                if let Some(s) = serials.get(&d.tag) {
                    draft.serials.insert(id, s.clone());
                }
                out.added.push((id, d.tag.clone(), weight_milli));
            }
        }
    }
    draft.pending.retain(|p| p.id != server);
    Ok(out)
}

/// Disks in burn-in whose burn-in passed (the gate lets them in) become `In`. Returns their ids.
pub fn promote_burned_in(draft: &mut Draft, evidence: &[Evidence]) -> Vec<DiskId> {
    let candidates: Vec<DiskId> = draft
        .map
        .disks
        .iter()
        .filter(|k| k.state == DiskState::BurnIn)
        .map(|k| k.id)
        .collect();
    let mut promoted = Vec::new();
    for id in candidates {
        let mut trial = draft.map.clone();
        if let Some(k) = trial.disk_mut(id) {
            k.state = DiskState::In;
        }
        let only: Vec<Stopped> = gate::check(Some(&draft.map), &trial, evidence, &draft.serials)
            .into_iter()
            .filter(|s| s.disk == id)
            .collect();
        if only.is_empty() {
            if let Some(k) = draft.map.disk_mut(id) {
                k.state = DiskState::In;
            }
            promoted.push(id);
        }
    }
    promoted
}

/// What the node of a disk in burn-in last said of its run (its signed `disk_states` row).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BurnInState {
    /// It passed on the node; its record is on its way to Turso (the node sends it when the run
    /// ends) or was not sent yet.
    Passed,
    /// Still running, at this many permille.
    Running(u32),
    /// It failed or was aborted, with why.
    Failed(String),
    /// The node has not said anything about the disk yet.
    Unknown,
}

/// What `row` (the node's newest row for the disk, if any) says of the disk's burn-in.
pub fn burnin_state(row: Option<&azlin_proto::disklife::DiskRow>) -> BurnInState {
    use azlin_proto::inventory::BurnInResult;
    let Some(p) = row.and_then(|r| r.burnin.as_ref()) else {
        return BurnInState::Unknown;
    };
    match p.result {
        Some(BurnInResult::Passed) => BurnInState::Passed,
        Some(_) if p.reason.is_empty() => BurnInState::Failed("no reason given".into()),
        Some(_) => BurnInState::Failed(p.reason.clone()),
        None => BurnInState::Running(p.total_permille()),
    }
}

/// One sentence per disk of the draft that stays in burn-in, saying why.
pub fn burnin_notes(states: &[(DiskId, BurnInState)]) -> Vec<String> {
    states
        .iter()
        .map(|(id, s)| match s {
            BurnInState::Passed => format!(
                "disk {id} stays in burn-in: its burn-in passed, but its record is not in Turso yet \
                 (its node sends it when the run ends); `map apply` again takes it in"
            ),
            BurnInState::Running(permille) => format!(
                "disk {id} stays in burn-in: its burn-in runs, {}.{} % done",
                permille / 10,
                permille % 10
            ),
            BurnInState::Failed(why) => {
                format!("disk {id} stays in burn-in: its burn-in failed: {why}")
            }
            BurnInState::Unknown => format!(
                "disk {id} stays in burn-in: its node has reported no burn-in of it (`azctl disk \
                 burnin` starts one)"
            ),
        })
        .collect()
}

/// The draft's disks in burn-in, each with what its node last said of its run.
pub async fn burnin_states(ctl: &Ctl, d: &Draft) -> anyhow::Result<Vec<(DiskId, BurnInState)>> {
    let waiting: Vec<&Disk> = d
        .map
        .disks
        .iter()
        .filter(|k| k.state == DiskState::BurnIn)
        .collect();
    if waiting.is_empty() {
        return Ok(Vec::new());
    }
    let keys: BTreeMap<i64, (String, String)> = ctl
        .nodes(None)
        .await?
        .into_iter()
        .map(|n| (n.id, (n.name.clone(), n.sign_pubkey.clone())))
        .collect();
    let raw = ctl
        .rows(
            "select node_id, disk_tag, lifecycle, updated_at, body, sig from disk_states order by node_id, disk_tag limit 4096",
            vec![],
        )
        .await?;
    let rows: Vec<azlin_proto::disklife::DiskRow> = super::disklife::verified_rows(&raw, &keys)
        .into_iter()
        .filter_map(|(_, r)| r.ok())
        .collect();
    Ok(waiting
        .into_iter()
        .map(|k| {
            let row = rows
                .iter()
                .find(|r| r.node_id == u64::from(k.server) && r.tag == k.tag);
            (k.id, burnin_state(row))
        })
        .collect())
}

/// How long `map plan` and `map apply` wait for the record of a burn-in that passed on its
/// node: the node sends it when the run ends, so it is in Turso within seconds.
const RECORD_WAIT: std::time::Duration = std::time::Duration::from_secs(60);

/// Promotes the draft's burned-in disks; a disk whose burn-in passed on its node and whose
/// record is not in Turso yet is waited for (at most [`RECORD_WAIT`]). Returns the evidence,
/// the disks promoted and a sentence for every disk that stays in burn-in.
pub async fn promote_waiting(
    ctl: &Ctl,
    env: &str,
    d: &mut Draft,
) -> anyhow::Result<(Vec<Evidence>, Vec<DiskId>, Vec<String>)> {
    let deadline = std::time::Instant::now() + RECORD_WAIT;
    let mut ev = evidence(ctl, env, d).await?;
    let mut promoted = promote_burned_in(d, &ev);
    loop {
        let states = burnin_states(ctl, d).await?;
        let passed = states.iter().any(|(_, s)| *s == BurnInState::Passed);
        if !passed || std::time::Instant::now() >= deadline {
            return Ok((ev, promoted, burnin_notes(&states)));
        }
        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        ev = evidence(ctl, env, d).await?;
        promoted.extend(promote_burned_in(d, &ev));
    }
}

/// `disk replace`: the old disk drains (or, `dead`, goes out at once), and the server's newest
/// report's data disk that the map does not know yet is enrolled (admission, then burn-in).
pub fn replace_disk(
    draft: &mut Draft,
    old: DiskId,
    dead: bool,
    inv: &Inventory,
    serials: &BTreeMap<String, String>,
) -> anyhow::Result<Confirmed> {
    let server = draft
        .map
        .disk(old)
        .map(|k| k.server)
        .ok_or_else(|| out::err(out::NOT_FOUND, format!("no disk {old} in the map")))?;
    let next = if dead {
        DiskState::Out
    } else {
        DiskState::Draining
    };
    let state = draft
        .map
        .disk(old)
        .map(|k| k.state)
        .unwrap_or(DiskState::Out);
    if state == DiskState::In || dead {
        set_disk_state(&mut draft.map, old, next)?;
    } else if state != DiskState::Draining && state != DiskState::Out {
        set_disk_state(&mut draft.map, old, DiskState::Out)?;
    }
    confirm_server(draft, server, inv, serials)
}

/// The disk whose serial is `serial` (from the draft's serials).
pub fn disk_by_serial(draft: &Draft, serial: &str) -> Option<DiskId> {
    draft
        .serials
        .iter()
        .find(|(_, s)| s.trim() == serial.trim())
        .map(|(id, _)| *id)
}

// ---- the plan ---------------------------------------------------------------------------------

/// A gate refusal as the plan shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct GateRow {
    /// The disk that may not become `In`, its server, and why.
    pub disk: DiskId,
    pub server: ServerId,
    pub why: String,
}

/// `map plan`: everything the operator reads before `map apply`.
#[derive(Debug, Clone, Serialize)]
pub struct PlanDoc {
    /// The cluster, the published epoch and the draft's.
    pub cluster: String,
    pub from_epoch: u64,
    pub to_epoch: u64,
    /// The draft's rule by name.
    pub rule: String,
    /// What the draft changes, a line each ([`changes`]).
    pub changes: Vec<String>,
    /// The moves and the survival; None when the draft cannot be placed (see `error`).
    pub plan: Option<Plan>,
    /// Why the draft cannot be placed or checked, when it cannot.
    pub error: Option<String>,
    /// Disks that would become `In` without a passed burn-in of their own: `map apply` refuses.
    pub gate: Vec<GateRow>,
    /// What the cluster stores, what the moves copy, at what speed, and how long that takes.
    pub stored_bytes: u64,
    pub bytes_to_move: u64,
    pub link_bytes_per_sec: u64,
    pub seconds: u64,
    /// Servers waiting for their first report, and disks refused at confirm.
    pub pending: Vec<PendingServer>,
    pub refused_disks: Vec<RefusedDisk>,
    /// The draft can be signed as it is.
    pub ok: bool,
    /// The plan's warnings, the gate's refusals, the waiting servers, in sentences.
    pub warnings: Vec<String>,
}

/// What `new` changes against `published`, a sentence each: `map plan` and `map show` write the same ones.
fn change_lines(published: Option<&ClusterMap>, new: &ClusterMap) -> Vec<String> {
    changes::changes(published, new)
        .iter()
        .map(ToString::to_string)
        .collect()
}

/// The plan of `draft` against `published`.
pub fn plan_doc(
    published: Option<&ClusterMap>,
    draft: &Draft,
    evidence: &[Evidence],
    stored_bytes: u64,
    link_bytes_per_sec: u64,
) -> PlanDoc {
    let mut new = draft.map.clone();
    settle_receipts(&mut new);
    let new = &new;
    let gate: Vec<GateRow> = gate::check(published, new, evidence, &draft.serials)
        .into_iter()
        .map(|s| GateRow {
            disk: s.disk,
            server: new.disk(s.disk).map(|k| k.server).unwrap_or(0),
            why: s.refusal.to_string(),
        })
        .collect();
    let mut warnings = Vec::new();
    // what every node refuses is never signed: a disk moved against the table or dropped
    // (TESTREVIEW27 sign_tests.rs:262)
    let moved = published.and_then(|m| sign::bad_transition(m, new));
    // a key that ends too early locks out everybody whose papers it signed
    let keys = published.map(|m| check_keys(m, new, Reason::Renewal));
    let refused = match (moved, keys) {
        (Some(moved), _) => Some(moved.to_string()),
        (None, Some(Err(why))) => Some(why.to_string()),
        (None, Some(Ok(())) | None) => None,
    };
    let (plan, error) = match (new.validate(), refused) {
        (Err(e), _) => (None, Some(refused_map(new, &e))),
        (Ok(()), Some(r)) => (
            None,
            Some(format!(
                "against epoch {}: {r}",
                published.map(|m| m.epoch).unwrap_or(0)
            )),
        ),
        (Ok(()), None) => match diff::plan(published, new) {
            Ok(p) => (Some(p), None),
            Err(e) => (None, Some(e.to_string())),
        },
    };
    if let Some(p) = &plan {
        warnings.extend(p.warnings.iter().cloned());
    }
    for g in &gate {
        warnings.push(format!("disk {} may not become in: {}", g.disk, g.why));
    }
    for p in &draft.pending {
        warnings.push(format!(
            "server {} ({}) has not reported its hardware yet",
            p.name, p.id
        ));
    }
    let bytes = plan
        .as_ref()
        .map(|p| p.bytes_to_move(stored_bytes))
        .unwrap_or(0);
    let unchanged = published.is_some_and(|m| same_content(m, new));
    if unchanged {
        warnings.push("the draft changes nothing against the published epoch".to_string());
    }
    PlanDoc {
        cluster: new.cluster.clone(),
        from_epoch: published.map(|m| m.epoch).unwrap_or(0),
        to_epoch: new.epoch,
        rule: new.rule().name().to_string(),
        changes: change_lines(published, new),
        ok: error.is_none() && gate.is_empty() && !unchanged,
        plan,
        error,
        gate,
        stored_bytes,
        bytes_to_move: bytes,
        link_bytes_per_sec,
        seconds: diff::seconds_at(bytes, link_bytes_per_sec),
        pending: draft.pending.clone(),
        refused_disks: draft.refused.clone(),
        warnings,
    }
}

/// Why the draft is no map yet, with the command that helps where one is missing.
fn refused_map(draft: &ClusterMap, why: &MapError) -> String {
    if draft.operator.trim().is_empty() {
        return format!("{why}: `azctl map operator NAME`");
    }
    why.to_string()
}

/// Whether two maps say the same, their epochs, hashes and times aside.
#[must_use]
pub fn same_content(a: &ClusterMap, b: &ClusterMap) -> bool {
    let at_b = ClusterMap {
        epoch: b.epoch,
        prev: b.prev,
        created_at: b.created_at,
        ..a.clone()
    };
    at_b == *b
}

pub fn plan_text(d: &PlanDoc) -> String {
    let mut t = format!(
        "cluster {}: epoch {} -> {} (rule {})\n",
        d.cluster, d.from_epoch, d.to_epoch, d.rule
    );
    for c in &d.changes {
        t.push_str(&format!("  {c}\n"));
    }
    if let Some(p) = &d.plan {
        t.push_str(&format!(
            "moves: {} shard positions in {} groups ({}.{} %), {:.2}x the fewest possible\n",
            p.moved,
            p.groups_touched,
            p.moved_permille() / 10,
            p.moved_permille() % 10,
            f64::from(p.ratio_permille()) / 1000.0
        ));
        if d.bytes_to_move > 0 {
            t.push_str(&format!(
                "about {} GB to copy, {} at {} MB/s\n",
                d.bytes_to_move / 1_000_000_000,
                duration(d.seconds),
                d.link_bytes_per_sec / 1_000_000
            ));
        }
        let s = &p.survival;
        t.push_str(&format!(
            "survives: a disk {}, a server {}, a datacenter {}\n",
            yes_no(s.survives_disk),
            yes_no(s.survives_server),
            if s.datacenters >= 3 {
                yes_no(s.survives_dc)
            } else {
                "n/a (fewer than 3)"
            }
        ));
    }
    if let Some(e) = &d.error {
        t.push_str(&format!("cannot be placed: {e}\n"));
    }
    for w in &d.warnings {
        t.push_str(&format!("  warning: {w}\n"));
    }
    t.push_str(if d.ok {
        "ready: `azctl map apply`\n"
    } else {
        "not ready to apply\n"
    });
    t
}

/// `3 d 4 h`, `5 h 20 min`, `12 min`, `40 s`.
pub fn duration(secs: u64) -> String {
    let (d, h, m) = (secs / 86_400, secs / 3600 % 24, secs / 60 % 60);
    if d > 0 {
        format!("{d} d {h} h")
    } else if h > 0 {
        format!("{h} h {m} min")
    } else if m > 0 {
        format!("{m} min")
    } else {
        format!("{secs} s")
    }
}

fn yes_no(b: bool) -> &'static str {
    if b {
        "yes"
    } else {
        "NO"
    }
}

// ---- Turso: the published map, the keys, burn-in records ---------------------------------------

/// What the control database answers about the map of a cluster, after this computer has checked it.
#[derive(Debug, Clone)]
pub enum Published {
    /// There is none, and this computer never saw one.
    NoMap,
    /// The newest one, with its row.
    Map(Box<(MapRow, ClusterMap)>),
    /// This computer has seen a newer one than the database has: somebody deleted rows, or restored a
    /// backup. The servers go on with the newer one and refuse everything older.
    Lost {
        /// The newest epoch in the database; 0 when it has no map of the cluster.
        have: u64,
        /// The newest epoch this computer has seen.
        seen: u64,
    },
}

/// So many of the newest maps are read when only the newest one is asked for. Those below it show what it was built on.
const LOOKED_AT: usize = 4;

/// Looks at the published map of `cluster`. "There is none" and "it cannot be read" are two answers: the
/// first is [`Published::NoMap`], the second is the error. A step that took the second for the first
/// moved a bucket between two names of one cluster and deleted the only copy.
///
/// This computer remembers the newest map ([`super::seen::Seen::map`]) and keeps a copy of it.
///
/// A row above the newest map that no map key has signed is named and passed over ([`rows`]). The number of the next map is taken by it
/// then, so [`apply`] stops and names the command that takes it away.
///
/// # Errors
/// The database or the keychain does not answer; no row can be a map; the newest map does not count: its
/// form, or what it changes against the one this computer has seen; or two signed maps have one number.
pub async fn look(ctl: &Ctl, env: &str, cluster: &str) -> anyhow::Result<Published> {
    look_by(ctl, env, cluster, None).await
}

/// [`look`]; `issuer`: the root key and its cluster, when the keychain cannot say them.
async fn look_by(
    ctl: &Ctl,
    env: &str,
    cluster: &str,
    issuer: Option<Issuer>,
) -> anyhow::Result<Published> {
    let page = rows::newest(ctl, cluster).await?;
    let held = ctl.seen.read(|seen| seen.maps().remove(cluster))?;
    let seen = held.as_ref().map_or(0, |h| h.epoch);
    if page.is_empty() {
        return match held {
            Some(MapMemory {
                dispute: Some(dispute),
                ..
            }) => Err(disputed(cluster, &dispute)),
            Some(_) => Ok(Published::Lost { have: 0, seen }),
            None => Ok(Published::NoMap),
        };
    }
    let trust = match issuer {
        Some(issuer) => keys::trust_from(ctl, &issuer).await?,
        None => own_trust(ctl, env).await?,
    };
    let may_be = |row: &MapRow| sign::may_be_newest(&trust, held.as_ref(), row, now());
    let listed = rows::down(ctl, cluster, page, LOOKED_AT, may_be).await?;
    let Some(newest) = listed.from_newest().first() else {
        return Err(listed.none_counts(cluster));
    };
    if let Some(warning) = listed.warning(cluster) {
        say!("{warning}");
    }
    let have = newest.epoch;
    let held_map = held
        .as_ref()
        .and_then(|held| kept_record(env, cluster, held.epoch))
        .and_then(|row| row.parse().ok());
    // the rules of the servers, against the newest map this computer has seen
    let outcome = sign::accept_over(
        &trust,
        held.as_ref(),
        held_map.as_ref(),
        cluster,
        listed.from_newest(),
        now(),
    );
    if let Some(dispute) = &outcome.dispute {
        let below = outcome
            .take
            .as_ref()
            .map(|(row, map)| MapMemory::of(row, map));
        ctl.seen
            .change(|seen| {
                if let Some(below) = &below {
                    seen.map(below);
                }
                seen.disputed(cluster, dispute);
            })
            .await?;
        return Err(disputed(cluster, dispute));
    }
    if have < seen {
        return Ok(Published::Lost { have, seen });
    }
    let map = judged(&trust, held.as_ref(), outcome, newest).map_err(|refusal| {
        out::err(
            out::REFUSED,
            format!("the newest published map (epoch {have}) does not count: {refusal}"),
        )
    })?;
    if have > seen {
        let memory = MapMemory::of(newest, &map);
        ctl.seen.change(|seen| seen.map(&memory)).await?;
        if !Env::of(env).is_dev() && kept_record(env, cluster, have).is_none() {
            if let Err(e) = keep_record(env, newest) {
                say!("the map of epoch {have} was not kept on this computer: {e:#}");
            }
        }
    }
    Ok(Published::Map(Box::new((newest.clone(), map))))
}

/// What a step answers that builds on the map, while two signed maps have one number.
fn disputed(cluster: &str, dispute: &Dispute) -> anyhow::Error {
    let refusal = sign::Refusal::Disputed {
        dispute: dispute.clone(),
    };
    out::err(
        out::REFUSED,
        format!(
            "cluster {cluster}: {refusal}. Until then nobody can change the map: no server joins or leaves, and none becomes a voter or stops being one. `{}` shows the maps and ends it",
            keys::SETTLE
        ),
    )
}

/// The map of the `newest` row, when the servers would take it. `outcome` is what their rules say about it.
fn judged(
    trust: &MapTrust,
    held: Option<&MapMemory>,
    outcome: sign::Outcome,
    newest: &MapRow,
) -> Result<ClusterMap, sign::Refusal> {
    if let Some(held) = held.filter(|h| h.epoch == newest.epoch) {
        let hash = newest.hash_of_body();
        if hash != held.hash {
            return Err(sign::Refusal::Fork {
                held_hash: held.hash.to_string(),
                seen_hash: hash.to_string(),
            });
        }
        // it was taken while its key was good, and the key's end changes nothing about that: a
        // rotation that was cut off before it signed the map again goes on from here
        return sign::verify_taken(trust, newest);
    }
    if let Some((row, map)) = outcome.take {
        if row.epoch == newest.epoch {
            return Ok(map);
        }
    }
    // the newest one has a fault, or it follows one that has
    match outcome.refused.into_iter().max_by_key(|r| r.epoch) {
        Some(refused) => Err(refused.refusal),
        None => sign::verify_row(trust, newest, now()),
    }
}

/// The names of the clusters that have a map: the ones in the database, and the ones this computer has seen a map of.
///
/// # Errors
/// The database does not answer, or what this computer remembers cannot be read.
pub async fn clusters(ctl: &Ctl) -> anyhow::Result<BTreeSet<String>> {
    let sql = "select distinct cluster from cluster_maps";
    let rows = ctl.client.query(sql, vec![]).await?;
    let mut clusters: BTreeSet<String> = ctl.seen.read(Seen::maps)?.into_keys().collect();
    clusters.extend(rows.iter().map(|r| r.str("cluster")));
    Ok(clusters)
}

/// The newest published map of `cluster` with its row; none when there is none.
///
/// # Errors
/// As [`look`]; and the database lost the newest maps ([`Published::Lost`]).
pub async fn published(
    ctl: &Ctl,
    env: &str,
    cluster: &str,
) -> anyhow::Result<Option<(MapRow, ClusterMap)>> {
    found(cluster, look(ctl, env, cluster).await?)
}

fn found(cluster: &str, published: Published) -> anyhow::Result<Option<(MapRow, ClusterMap)>> {
    match published {
        Published::NoMap => Ok(None),
        Published::Map(both) => Ok(Some(*both)),
        Published::Lost { have, seen } => Err(out::err(
            out::REFUSED,
            format!(
                "{}. `azctl map apply` puts the newer ones back, on a computer that has them",
                lost(cluster, have, seen)
            ),
        )),
    }
}

/// What is known when the database has less than this computer has seen.
fn lost(cluster: &str, have: u64, seen: u64) -> String {
    let has = match have {
        0 => "no map of it".to_string(),
        epoch => format!("only its epoch {epoch}"),
    };
    format!(
        "this computer has seen epoch {seen} of cluster {cluster}'s map, and the control database has {has}: rows were deleted, or a backup was restored"
    )
}

/// The draft, or a new one on top of the published map.
pub async fn draft(
    ctl: &Ctl,
    env: &str,
    cluster: &str,
) -> anyhow::Result<(Draft, Option<ClusterMap>)> {
    let published = published(ctl, env, cluster).await?.map(|(_, m)| m);
    let d = draft_on(ctl, env, cluster, published.as_ref()).await?;
    Ok((d, published))
}

async fn draft_on(
    ctl: &Ctl,
    env: &str,
    cluster: &str,
    published: Option<&ClusterMap>,
) -> anyhow::Result<Draft> {
    if let Some(draft) = load_draft(env)? {
        return Ok(draft);
    }
    Ok(match published {
        Some(map) => Draft::on(map, now()),
        None => Draft::first(first_map(ctl, env, cluster).await?),
    })
}

/// What the local cluster calls who runs it.
const LOCAL_OPERATOR: &str = "Local cluster";

/// The first map of a cluster, with no server yet. It names the root key, so the map key is made before
/// it. Who runs the cluster comes from the operator's card, when there is one; else `map operator` says
/// it, and the plan refuses the draft until then.
async fn first_map(ctl: &Ctl, env: &str, cluster: &str) -> anyhow::Result<ClusterMap> {
    let local = Env::of(env).is_dev();
    let issuer = if local {
        key_init(ctl, env).await?.0.issuer()
    } else {
        own_issuer(env)?
    };
    keys::of_cluster(issuer, env, cluster)?;
    let operator = if local {
        LOCAL_OPERATOR.to_string()
    } else {
        super::operator_card::published_name(ctl, env)
            .await?
            .unwrap_or_default()
    };
    Ok(ClusterMap::first(Founding {
        cluster,
        operator: &operator,
        root: issuer.root,
        rule: Rule::ONE_SERVER,
        created_at: now(),
    }))
}

/// The burn-in records of the draft's servers, unsealed with the inventory key (records that do
/// not open are skipped with a line; the gate then reports the disk as without a record).
pub async fn evidence(ctl: &Ctl, env: &str, draft: &Draft) -> anyhow::Result<Vec<Evidence>> {
    let Some(key) = super::servers::inventory_key(env, false)? else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    for s in &draft.map.servers {
        let rs = ctl
            .rows(
                "select body_sealed, sig from burnin_records where node_id = ? order by finished_at desc limit 64",
                args![i64::from(s.id)],
            )
            .await?;
        for r in rs {
            let sealed = r.get("body_sealed").cloned().unwrap_or_default();
            let sig = r.get("sig").cloned().unwrap_or_default();
            let opened = key
                .unseal_b64(&sealed)
                .map_err(|e| e.to_string())
                .and_then(|b| {
                    serde_json::from_slice::<BurnInRecord>(&b).map_err(|e| e.to_string())
                });
            match opened {
                Ok(record) => out.push(Evidence { record, sig }),
                Err(e) => say!("a burn-in record of server {} does not open: {e}", s.id),
            }
        }
    }
    Ok(out)
}

/// What the cluster stores (the nodes' used bytes), for the plan's byte estimate.
/// A status table that does not read is an error, never 0 bytes (K5: a plan said a change moves
/// nothing, and `finance costs` divided by no data).
pub async fn stored_bytes(ctl: &Ctl) -> anyhow::Result<u64> {
    let st = ctl.statuses().await?;
    Ok(st
        .iter()
        .map(|s| u64::try_from(s.disk_used.unwrap_or(0)).unwrap_or(0))
        .sum())
}

// ---- publishing ----------------------------------------------------------------------------------

/// Inserts a signed row; an existing (cluster, epoch) is refused by the primary key, so two
/// operators cannot publish one epoch twice.
pub async fn publish(ctl: &Ctl, row: &MapRow) -> anyhow::Result<()> {
    publish_raw(ctl, row)
        .await
        .map_err(|e| refused_publish(row, &e))
}

/// [`publish`] with the database's own error, which says whether the insert may have applied.
async fn publish_raw(ctl: &Ctl, row: &MapRow) -> Result<(), azlin_proto::hrana::HranaError> {
    ctl.client
        .execute(
            "insert into cluster_maps (cluster, epoch, body, hash, key_gen, sig, created_at) values (?, ?, ?, ?, ?, ?, ?)",
            args![row.cluster.as_str(), row.epoch, row.body.as_str(), row.hash.as_str(), row.key_gen, row.sig.as_str(), row.created_at],
        )
        .await
        .map(|_| ())
}

fn refused_publish(row: &MapRow, e: &azlin_proto::hrana::HranaError) -> anyhow::Error {
    out::err(
        out::REFUSED,
        format!(
            "epoch {} was not published ({e}). When the number is the reason: {}",
            row.epoch,
            rows::taken(&row.cluster, row.epoch)
        ),
    )
}

/// After a publish: seals the key of every block a server of `row`'s map stands in to each
/// server of the map that lacks it, so every server fronts S3 for every bucket of the cluster
/// (REVIEW27 R03, [`Ctl::seal_cluster_keys`]). What it could not seal comes back as warnings; the
/// published epoch stands either way, and the next publish seals what is still missing.
pub async fn seal_keys(ctl: &Ctl, row: &MapRow) -> Vec<String> {
    let map = match row.parse() {
        Ok(m) => m,
        Err(e) => return vec![format!("epoch {}: no block key sealed: {e}", row.epoch)],
    };
    let (all, members) = key_servers(&map);
    let k = match ctl.seal_cluster_keys(&all, &members).await {
        Ok(k) => k,
        Err(e) => {
            return vec![format!(
                "the cluster's block keys were not sealed to its servers: {e:#} (the next publish seals them)"
            )]
        }
    };
    seal_warnings(&k)
}

/// [`seal_keys`] before the publish (ARCH27 K3-9): the epoch's servers hold every block key of
/// the cluster before any node reads the epoch. A seal that fails refuses the publish, and the
/// apply run again seals and publishes - a seal that failed after the publish was redone by
/// nothing, since a draft without a change is refused. What cannot be sealed from this keychain
/// (a block key it lacks, an unsigned node row) stays a warning.
pub async fn seal_keys_first(ctl: &Ctl, row: &MapRow) -> anyhow::Result<Vec<String>> {
    let map = row
        .parse()
        .map_err(|e| out::err(out::REFUSED, format!("epoch {}: {e}", row.epoch)))?;
    let (all, members) = key_servers(&map);
    let k = ctl.seal_cluster_keys(&all, &members).await.map_err(|e| {
        out::err(
            out::FAILED,
            format!(
                "the cluster's block keys were not sealed to its servers, so epoch {} was not published: {e:#}; run the apply again",
                row.epoch
            ),
        )
    })?;
    Ok(seal_warnings(&k))
}

/// The servers whose blocks belong to the cluster, and the ones that get their keys: a removed server gets none, while its block stays
/// one of the cluster's, with its buckets.
fn key_servers(map: &ClusterMap) -> (Vec<i64>, Vec<i64>) {
    let ids = |s: &Server| i64::from(s.id);
    (
        map.servers.iter().map(ids).collect(),
        map.members().map(ids).collect(),
    )
}

/// What a seal of the cluster's keys could not do, as warnings.
fn seal_warnings(k: &super::control::ClusterKeys) -> Vec<String> {
    let mut w = Vec::new();
    if !k.missing.is_empty() {
        w.push(format!(
            "this keychain holds no usable key of block(s) {}: the servers of the cluster's other blocks refuse their buckets' credentials until a publish from the keychain that holds it",
            k.missing.join(", ")
        ));
    }
    if !k.unsigned.is_empty() {
        w.push(format!(
            "server(s) {:?}: their nodes row carries no signature of this keychain's token master; no block key was sealed to them",
            k.unsigned
        ));
    }
    w
}

/// The published epochs not every live node has settled under yet: those above the lowest epoch
/// the nodes report settled (`settled`: each node's, none for one that never settled). Without a
/// live node nothing waits.
pub fn unsettled_epochs(published: &[u64], settled: &[Option<u64>]) -> Vec<u64> {
    let Some(lowest) = settled.iter().map(|s| s.unwrap_or(0)).min() else {
        return Vec::new();
    };
    let mut out: Vec<u64> = published.iter().copied().filter(|e| *e > lowest).collect();
    out.sort_unstable();
    out.dedup();
    out
}

/// The disks `draft` takes out that drain in `published`. Their shards move away under the map
/// version that published the drain; taking them out moves nothing more (a plan counts 0 moves),
/// but they stop serving the shards not copied away yet.
pub fn drained_out(published: Option<&ClusterMap>, draft: &ClusterMap) -> Vec<DiskId> {
    draft
        .disks
        .iter()
        .filter(|k| k.state == DiskState::Out)
        .filter(|k| {
            published
                .and_then(|m| m.disk(k.id))
                .is_some_and(|o| o.state == DiskState::Draining)
        })
        .map(|k| k.id)
        .collect()
}

/// The unsettled map versions that stop publishing a change, if they do: one that moves shards
/// waits while two versions are unsettled (old ones must never pile up); one that takes a
/// draining disk out (`drained_out`) waits until every version has settled, its drain's
/// included, so no shard is still only on that disk.
pub fn settle_wait(moves: bool, drained_out: &[DiskId], unsettled: &[u64]) -> Option<Vec<u64>> {
    let wait =
        (moves && unsettled.len() >= 2) || (!drained_out.is_empty() && !unsettled.is_empty());
    wait.then(|| unsettled.to_vec())
}

/// A node counts for the settled epochs while its heartbeat is this fresh: a server that is
/// gone (a lost datacenter) must not hold every map change back. The PG reports' own bound.
const SETTLED_FRESH: Secs = azlin_proto::pghealth::SETTLED_FRESH;

/// `node_status` with the control database's clock beside each row (`db_now`): a heartbeat's
/// age is read on that clock alone ([`heard_recently`]). `*`, so a database without
/// `received_at` (schema 7) still answers.
fn heartbeats_sql() -> String {
    format!(
        "select *, {} as db_now from node_status",
        azlin_proto::control::DB_NOW_SQL
    )
}

/// Whether the `node_status` row `r` (read by [`heartbeats_sql`]) was heard within `fresh`, by
/// the control database's clock (ARCH27 K8-5): this computer's clock is not read. It counted the
/// operator's clock minus the node's `reported_at`: a computer ten minutes ahead dropped every
/// node from the settled gate (a third unsettled epoch was published), and a node whose clock
/// ran ahead and that died counted as live and held every map change.
pub fn heard_recently(r: &BTreeMap<String, String>, fresh: Secs) -> bool {
    let num = |k: &str| r.get(k).and_then(|v| v.parse::<i64>().ok());
    let Some(db_now) = num("db_now") else {
        return false;
    };
    Heard::new(db_now, num("received_at"), num("reported_at")).within(fresh)
}

/// What the servers' heartbeats say about the published epochs ([`settling`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Settling {
    /// The published epochs above the lowest one the servers heard from settled under; when
    /// none was heard, above the lowest one they said last.
    pub epochs: Vec<u64>,
    /// No server of the map reported within [`SETTLED_FRESH`]: the newest published epoch,
    /// whose settling nobody vouches for.
    pub unheard: Option<u64>,
}

impl Settling {
    /// The unsettled epochs [`settle_wait`] weighs for a change that takes `drained_out` disks
    /// out. A move with every server silent weighs the epochs published since they said last;
    /// a drain nobody reported on may not have copied anything away: then the newest epoch
    /// counts as unsettled, and the draining disk stays in (TESTREVIEW27 map_tests.rs:229).
    pub fn for_change(&self, drained_out: &[DiskId]) -> Vec<u64> {
        match self.unheard {
            Some(newest) if !drained_out.is_empty() => vec![newest],
            _ => self.epochs.clone(),
        }
    }
}

/// The cluster's published epochs above the lowest one its live servers settled under, from the
/// placement-group engines' reports in their heartbeats (`node_status.pg_health`).
pub async fn unsettled(ctl: &Ctl, published: &ClusterMap) -> anyhow::Result<Vec<u64>> {
    Ok(settling(ctl, published).await?.epochs)
}

/// [`unsettled`], and whether any server of `published` was heard at all.
pub async fn settling(ctl: &Ctl, published: &ClusterMap) -> anyhow::Result<Settling> {
    let servers: Vec<i64> = published.members().map(|s| i64::from(s.id)).collect();
    let rows = ctl.rows(&heartbeats_sql(), vec![]).await?;
    let of_map: Vec<&BTreeMap<String, String>> = rows
        .iter()
        .filter(|r| {
            r.get("node_id")
                .and_then(|v| v.parse::<i64>().ok())
                .is_some_and(|id| servers.contains(&id))
        })
        .collect();
    let settled_of = |r: &&BTreeMap<String, String>| {
        r.get("pg_health")
            .and_then(|b| serde_json::from_str::<azlin_proto::pghealth::PgHealth>(b).ok())
            .and_then(|h| h.settled_through())
    };
    let settled: Vec<Option<u64>> = of_map
        .iter()
        .filter(|r| heard_recently(r, SETTLED_FRESH))
        .map(settled_of)
        .collect();
    // nobody heard: what the servers said last still counts the epochs published since, so
    // placement changes do not pile up while the whole map is silent (TESTREVIEW27
    // map_tests.rs:772: a move with every server stale waited for nothing). Stale rows never
    // count while some server is heard: a lost datacenter holds no change back.
    let last_said: Vec<Option<u64>> = if settled.is_empty() {
        of_map.iter().map(settled_of).collect()
    } else {
        settled.clone()
    };
    let epochs: Vec<u64> = ctl
        .rows(
            "select epoch from cluster_maps where cluster = ? and epoch <= ? order by epoch desc limit 16",
            args![published.cluster.as_str(), published.epoch],
        )
        .await?
        .iter()
        .filter_map(|r| r.get("epoch").and_then(|v| v.parse::<u64>().ok()))
        .collect();
    let unheard = settled.is_empty().then(|| {
        epochs
            .iter()
            .copied()
            .max()
            .unwrap_or(published.epoch)
            .max(published.epoch)
    });
    Ok(Settling {
        epochs: unsettled_epochs(&epochs, &last_said),
        unheard,
    })
}

/// Where this computer keeps a copy of every epoch that it published, and of the newest one it read:
/// a control database restored from an export older than an epoch gets it back from here (DOCS27 #6).
pub fn records_dir(env: &str) -> PathBuf {
    config_dir().join(env).join("maps")
}

fn record_path(env: &str, cluster: &str, epoch: u64) -> PathBuf {
    records_dir(env).join(format!("{cluster}-{epoch:010}.json"))
}

/// Keeps the published `row` on this computer.
pub fn keep_record(env: &str, row: &MapRow) -> anyhow::Result<()> {
    std::fs::create_dir_all(records_dir(env))?;
    super::config::write_private(
        &record_path(env, &row.cluster, row.epoch),
        &serde_json::to_vec(row)?,
    )
}

/// Publishes `row` and keeps it on this computer (REVIEW28 WO-9): every epoch a restored control
/// database may need again comes from here. The warning, when the copy could not be kept; the
/// epoch stands published either way.
///
/// The copy is kept FIRST, then the epoch is published (stash, publish, drop; X-DELTA-OPS-CMD-19):
/// kept after the publish, a process that ended between the two left an epoch the servers hold and
/// no computer's record of it - the very hole the copy exists to close. A publish the database
/// refused changed nothing, so the copy goes (what stood before it, a record of an epoch published
/// earlier, comes back); one whose answer did not come may have been published, so its copy stays.
///
/// This computer remembers afterwards that the epoch was signed on it ([`unread()`]).
pub async fn publish_keeping(ctl: &Ctl, env: &str, row: &MapRow) -> anyhow::Result<Option<String>> {
    let path = record_path(env, &row.cluster, row.epoch);
    // what stands in the record's place, to bring back when the publish is refused: no file is
    // nothing to bring back, a file that cannot be read is not - the copy about to be kept would
    // replace it, and a refusal would then delete what it could not give back, so nothing is kept
    // and nothing is published
    let previous = match std::fs::read(&path) {
        Ok(bytes) => Some(bytes),
        // no file, or nowhere for one (a path below a file): no record to bring back
        Err(e)
            if matches!(
                e.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
            ) =>
        {
            None
        }
        Err(e) => {
            return Err(out::err(
                out::REFUSED,
                format!(
                    "the record of epoch {} on this computer ({}) exists and cannot be read: {e}; nothing was kept or published (a refused publish brings that record back)",
                    row.epoch,
                    path.display()
                ),
            ))
        }
    };
    let kept = keep_record(env, row);
    let published = publish_raw(ctl, row).await;
    let refused = published
        .as_ref()
        .is_err_and(|e| !azlin_proto::outcome::MayHaveApplied::may_have_applied(e));
    let remembered = if refused {
        Ok(())
    } else {
        ctl.seen.change(|seen| seen.signed_map(row)).await
    };
    match published {
        Ok(()) => {
            let kept = kept.err().map(|e| {
                format!(
                    "epoch {} was not kept in {}: {e:#}",
                    row.epoch,
                    records_dir(env).display()
                )
            });
            let remembered = remembered.err().map(|e| {
                format!(
                    "this computer did not remember that it signed epoch {}, and will ask about it: {e:#}",
                    row.epoch
                )
            });
            let warnings: Vec<String> = kept.into_iter().chain(remembered).collect();
            Ok((!warnings.is_empty()).then(|| warnings.join("; ")))
        }
        Err(e) => {
            if kept.is_ok() && refused {
                match previous {
                    Some(bytes) => {
                        let _ = super::config::write_private(&path, &bytes);
                    }
                    None => {
                        let _ = std::fs::remove_file(&path);
                    }
                }
            }
            Err(refused_publish(row, &e))
        }
    }
}

/// The epoch of `cluster` this computer kept, if it has it.
pub fn kept_record(env: &str, cluster: &str, epoch: u64) -> Option<MapRow> {
    let bytes = std::fs::read(record_path(env, cluster, epoch)).ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// The newest epoch of `cluster` that this computer has a copy of. The database that holds an older one
/// lost it: somebody deleted the newest rows, or the database was restored. None for the local
/// stack, whose database is made anew all the time.
///
/// # Errors
/// The folder is there and cannot be read.
pub fn newest_kept(env: &str, cluster: &str) -> anyhow::Result<Option<u64>> {
    if Env::of(env).is_dev() {
        return Ok(None);
    }
    let dir = records_dir(env);
    let unread = |e: std::io::Error| anyhow::anyhow!("{}: {e}", dir.display());
    let files = match std::fs::read_dir(&dir) {
        Ok(files) => files,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(unread(e)),
    };
    let mut newest = None;
    for file in files {
        let name = file.map_err(unread)?.file_name();
        let epoch = name
            .to_str()
            .and_then(|n| {
                n.strip_suffix(".json")?
                    .strip_prefix(cluster)?
                    .strip_prefix('-')
            })
            .and_then(|epoch| epoch.parse::<u64>().ok());
        newest = newest.max(epoch);
    }
    Ok(newest)
}

/// The most epochs that are looked for on this computer at once. An operator signs a few in a week, and the
/// number to reach comes from a heartbeat, which nobody signs: a server that says 9,000,000,000,000,000,000
/// would keep this computer busy for years.
const LOST_AT_MOST: u64 = 1_000;

/// Why the copies of this computer do not lead back to the epoch that is held elsewhere.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NoWayBack {
    /// It has no good copy of these epochs, lowest first.
    Missing(Vec<u64>),
    /// More epochs than an operator signs lie between the two ([`LOST_AT_MOST`]).
    TooFar,
}

/// The copies on this computer that lead from epoch `have` to `theirs`, oldest first. `copy` gives a copy
/// whose signature holds, with its map.
///
/// Each one must be the one that the next names as the one before it, and the newest must be the one
/// this computer remembers (`held`). A publish that lost a race left a copy of a map that no server
/// has, and that one would split the cluster's history.
///
/// # Errors
/// Copies are missing, or the two epochs are too far apart to be looked for.
pub fn way_back(
    have: u64,
    theirs: u64,
    held: Option<&MapMemory>,
    copy: impl Fn(u64) -> Option<(MapRow, ClusterMap)>,
) -> Result<Vec<MapRow>, NoWayBack> {
    if theirs.saturating_sub(have) > LOST_AT_MOST {
        return Err(NoWayBack::TooFar);
    }
    let mut wanted = held.filter(|h| h.epoch == theirs).map(|h| h.hash);
    let mut rows = Vec::new();
    let mut missing = Vec::new();
    for epoch in (have.saturating_add(1)..=theirs).rev() {
        let good = copy(epoch).filter(|(row, map)| {
            map.epoch == epoch && wanted.is_none_or(|hash| hash == row.hash_of_body())
        });
        match good {
            Some((row, map)) => {
                wanted = Some(map.prev);
                rows.push(row);
            }
            None => {
                wanted = None;
                missing.push(epoch);
            }
        }
    }
    rows.reverse();
    missing.reverse();
    if missing.is_empty() {
        Ok(rows)
    } else {
        Err(NoWayBack::Missing(missing))
    }
}

/// Who holds a newer epoch than the control database.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Holder {
    /// This computer, in a copy or in its memory.
    ThisComputer,
    /// The server with this number, as its heartbeat says.
    Server(i64),
}

/// An epoch, and who holds it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HeldEpoch {
    pub epoch: u64,
    /// The hash of that map; none when the holder said only the number.
    pub hash: Option<MapHash>,
    pub by: Holder,
}

/// The hash that the heartbeat `r` names beside its `map_epoch`.
fn said_hash(r: &BTreeMap<String, String>) -> Option<MapHash> {
    MapHash::parse(r.get("map_hash")?).ok()
}

/// The first of `held` that has another map than the one with this `epoch` and `hash`, under the same number: waiting does not end that.
fn another_map(held: &[HeldEpoch], epoch: u64, hash: MapHash) -> Option<&HeldEpoch> {
    let other = |h: &&HeldEpoch| h.epoch == epoch && h.hash.is_some_and(|theirs| theirs != hash);
    held.iter().find(other)
}

/// The newest map epoch a live server reports holding (its heartbeat's `map_epoch`, fresh within
/// [`SETTLED_FRESH`] by the control database's clock), among `servers`. None when none does.
pub async fn servers_epoch(ctl: &Ctl, servers: &[i64]) -> anyhow::Result<Option<HeldEpoch>> {
    let held = servers_epochs(ctl, servers).await?;
    Ok(newest_held(&held))
}

fn newest_held(held: &[HeldEpoch]) -> Option<HeldEpoch> {
    held.iter().max_by_key(|held| held.epoch).copied()
}

/// The epoch that each live server among `servers` reports holding, as in [`servers_epoch`]. A server that is silent or names none is
/// not in the answer.
async fn servers_epochs(ctl: &Ctl, servers: &[i64]) -> anyhow::Result<Vec<HeldEpoch>> {
    servers_epochs_of(ctl, |server| servers.contains(&server)).await
}

/// [`servers_epochs`] of the servers that `asked` says yes to.
async fn servers_epochs_of(
    ctl: &Ctl,
    asked: impl Fn(i64) -> bool,
) -> anyhow::Result<Vec<HeldEpoch>> {
    let rows = ctl.rows(&heartbeats_sql(), vec![]).await?;
    Ok(rows
        .iter()
        .filter(|r| heard_recently(r, SETTLED_FRESH))
        .filter_map(|r| {
            let server = r.get("node_id")?.parse::<i64>().ok()?;
            let epoch = r.get("map_epoch")?.parse::<u64>().ok()?;
            asked(server).then_some(HeldEpoch {
                epoch,
                hash: said_hash(r),
                by: Holder::Server(server),
            })
        })
        .collect())
}

/// The servers hold epochs of `cluster` up to `newer` that the database lacks (it holds `have`):
/// it was restored from an export made before they were applied. A new epoch on `have` would fork
/// from what the servers hold, and they refuse a fork. The epochs this computer kept are published
/// again, oldest first, each verified with the map key's trust, when it kept every one; else
/// nothing is written. Always an error to `map apply`: its draft was made on `have`.
async fn servers_ahead(
    ctl: &Ctl,
    env: &str,
    cluster: &str,
    have: u64,
    newer: HeldEpoch,
) -> anyhow::Error {
    let theirs = newer.epoch;
    let trust = match own_trust(ctl, env).await {
        Ok(t) => t,
        Err(e) => return e,
    };
    let held = match ctl.seen.read(|seen| seen.maps().remove(cluster)) {
        Ok(held) => held,
        Err(e) => return e,
    };
    let copy = |epoch: u64| {
        let row = kept_record(env, cluster, epoch).filter(|r| r.cluster == cluster)?;
        // an older one may be signed by a key that has ended since; it was good in its time
        let map = sign::verify_taken(&trust, &row).ok()?;
        Some((row, map))
    };
    let kept = match way_back(have, theirs, held.as_ref(), copy) {
        Ok(kept) => kept,
        Err(NoWayBack::TooFar) => {
            return out::err(
                out::REFUSED,
                format!(
                    "{} map epoch {theirs}, the control database only {have}: no operator signs that many epochs. {}",
                    holds(newer.by),
                    not_true(newer.by)
                ),
            )
        }
        Err(NoWayBack::Missing(missing)) => {
            return out::err(
                out::REFUSED,
                format!(
                    "{} map epoch {theirs}, the control database only {have}: rows were deleted from it, or it was restored from an export made before epochs {}..={theirs} were applied, and a new epoch on {have} would fork from the servers' (they refuse it). This computer has not kept epochs {missing:?} ({}): run `azctl map apply` on the computer that applied them (it keeps them there), or restore an export made after epoch {theirs} was applied; the servers serve on with epoch {theirs} meanwhile. {}",
                    holds(newer.by),
                    have + 1,
                    records_dir(env).display(),
                    not_true(newer.by)
                ),
            )
        }
    };
    match other_map_below(ctl, &trust, cluster, have, kept.first()).await {
        Ok(None) => {}
        Ok(Some(dispute)) => {
            let noted = ctl.seen.change(|seen| seen.disputed(cluster, &dispute));
            return match noted.await {
                Ok(()) => disputed(cluster, &dispute),
                Err(e) => e,
            };
        }
        Err(e) => return e,
    }
    for row in &kept {
        if let Err(e) = publish(ctl, row).await {
            return e;
        }
    }
    out::err(
        out::REFUSED,
        format!(
            "the control database lacked epochs {}..={theirs} the servers hold (restored from an older export): they are published again from this computer's records. The draft was made on epoch {have}: `azctl map draft --discard` and make the change again",
            have + 1
        ),
    )
}

/// The two maps with the number `have`, when the database holds another one there than the one that `next` was built on. Example: this
/// computer has 2 and 3, the database was set back to 1, and somebody signed a new 2 there. With our 3 put on top of that one, every
/// server would find two maps with the number 2.
async fn other_map_below(
    ctl: &Ctl,
    trust: &MapTrust,
    cluster: &str,
    have: u64,
    next: Option<&MapRow>,
) -> anyhow::Result<Option<Dispute>> {
    let Some(next) = next else { return Ok(None) };
    let map = next.parse()?;
    // one that settled a dispute may leave numbers out below it
    let settled = MapMemory::of(next, &map).settles;
    let row = rows::at(ctl, cluster, have).await?;
    let Some(row) = row.filter(|_| !settled) else {
        return Ok(None);
    };
    let hash = row.hash_of_body();
    if hash == map.prev || sign::verify_taken(trust, &row).is_err() {
        return Ok(None);
    }
    Ok(Some(Dispute {
        epoch: have,
        since: now(),
        hashes: BTreeSet::from([hash, map.prev]),
    }))
}

fn holds(by: Holder) -> String {
    match by {
        Holder::ThisComputer => "this computer has seen".to_string(),
        Holder::Server(id) => format!("server {id} says that it holds"),
    }
}

/// What to do when the holder is wrong. A heartbeat is not signed, so one server that somebody else runs
/// could hold up every change of the map, its own removal too.
fn not_true(by: Holder) -> String {
    match by {
        Holder::ThisComputer => "Restore a newer export of the control database".to_string(),
        Holder::Server(id) => format!(
            "If that is not true, remove the server: `azctl server remove {id} --force`, then `azctl map apply`. A server that the draft removes is not asked"
        ),
    }
}

/// `--dev-skip-burnin` is for the dev environment's process-mode disks only: refused for any
/// other environment before `map apply` reads anything, so no disk comes in past its burn-in.
pub fn skip_burnin_allowed(env: &str, dev_skip_burnin: bool) -> anyhow::Result<()> {
    if dev_skip_burnin && !Env::of(env).is_dev() {
        return Err(out::err(
            out::REFUSED,
            "--dev-skip-burnin is for the dev environment's process-mode disks only",
        ));
    }
    Ok(())
}

/// The draft's fingerprint (`draft_hash` of a preview's and a plan's document): the confirmed
/// run publishes the draft only while it is still the one previewed (TESTREVIEW27
/// mapedit_tests.rs:516). Taken before the burn-in gate promotes anything.
pub fn draft_hash(d: &Draft) -> String {
    let bytes = serde_json::to_vec(d).unwrap_or_default();
    blake3::hash(&bytes).to_hex().to_string()
}

/// Refuses a confirmed run whose draft (or price draft, export file) is no longer the one its
/// preview showed: `planned` the preview's fingerprint, `now` the one there now.
pub fn same_as_planned(planned: Option<&str>, now: &str, what: &str) -> anyhow::Result<()> {
    match planned {
        Some(p) if p != now => Err(out::err(
            out::REFUSED,
            format!(
                "{what} changed after it was previewed: preview it again and confirm what it shows"
            ),
        )),
        _ => Ok(()),
    }
}

/// `map apply`: the plan, then (with --yes) the signature and the insert. `planned`: the
/// [`draft_hash`] the confirmed preview showed; another draft is refused. The draft names the published map
/// that it builds on, so the hash also says that the person has read what that map changes ([`unread()`]).
#[allow(clippy::too_many_arguments)]
pub async fn apply(
    ctl: &Ctl,
    env: &str,
    cluster: &str,
    link: u64,
    yes: bool,
    dry_run: bool,
    dev_skip_burnin: bool,
    planned: Option<&str>,
) -> anyhow::Result<Action> {
    skip_burnin_allowed(env, dev_skip_burnin)?;
    // a control database restored from an older export: this computer or the servers have a newer epoch
    let published = match look(ctl, env, cluster).await? {
        Published::NoMap => None,
        Published::Map(both) => Some(both.1),
        Published::Lost { have, seen } => {
            let newer = HeldEpoch {
                epoch: seen,
                hash: None,
                by: Holder::ThisComputer,
            };
            return Err(servers_ahead(ctl, env, cluster, have, newer).await);
        }
    };
    let mut d = draft_on(ctl, env, cluster, published.as_ref()).await?;
    let fingerprint = draft_hash(&d);
    same_as_planned(planned, &fingerprint, "the draft")?;
    let have = published.as_ref().map(|m| m.epoch).unwrap_or(0);
    // the servers that the draft keeps: one that says what is not true can be removed
    let servers: Vec<i64> = d.map.members().map(|s| i64::from(s.id)).collect();
    let kept = newest_kept(env, cluster)?.map(|epoch| HeldEpoch {
        epoch,
        hash: None,
        by: Holder::ThisComputer,
    });
    let reported = servers_epochs(ctl, &servers).await?;
    let held = newest_held(&reported);
    let newest = held.into_iter().chain(kept).max_by_key(|held| held.epoch);
    if let Some(newer) = newest.filter(|held| held.epoch > have) {
        return Err(servers_ahead(ctl, env, cluster, have, newer).await);
    }
    if let Some(map) = &published {
        if let Some(other) = another_map(&reported, map.epoch, sign::map_hash(map)) {
            return Err(out::err(
                out::REFUSED,
                format!(
                    "{} another map under the number {have} than the one in the control database: a map on top of this one would not be taken there. `{}` ends it",
                    holds(other.by),
                    keys::SETTLE
                ),
            ));
        }
    }
    if d.base_epoch != published.as_ref().map(|m| m.epoch).unwrap_or(0) {
        return Err(out::err(
            out::REFUSED,
            format!(
                "the draft builds on epoch {}, but epoch {} is published now: `azctl map draft --discard` and redo the changes",
                d.base_epoch,
                published.as_ref().map(|m| m.epoch).unwrap_or(0)
            ),
        ));
    }
    rows::number_is_free(ctl, cluster, d.map.epoch).await?;
    let from_elsewhere = match &published {
        Some(map) => unread(ctl, env, map)?.map(|unread| unread.lines()),
        None => None,
    };
    let from_elsewhere = from_elsewhere.unwrap_or_default();
    if yes && !dry_run && planned.is_none() && !from_elsewhere.is_empty() {
        return Err(out::err(
            out::REFUSED,
            format!(
                "nobody has said here that this is right, and the new epoch would sign it as well:\n{}\n`azctl map apply --dry-run` prints a draft_hash; `--draft-hash HASH --yes` says that you have read it",
                from_elsewhere.join("\n")
            ),
        ));
    }
    let (ev, mut promoted, waits) = promote_waiting(ctl, env, &mut d).await?;
    if dev_skip_burnin && Env::of(env).is_dev() {
        // the dev stack's process-mode "disks" are directories: nothing to burn in
        for k in d
            .map
            .disks
            .iter_mut()
            .filter(|k| k.state == DiskState::BurnIn)
        {
            k.state = DiskState::In;
            promoted.push(k.id);
        }
    }
    let mut plan = plan_doc(published.as_ref(), &d, &ev, stored_bytes(ctl).await?, link);
    // the disks the skip did not take in say why they stay in burn-in
    if !(dev_skip_burnin && Env::of(env).is_dev()) {
        plan.warnings.extend(waits);
    }
    plan.warnings.extend(from_elsewhere.iter().cloned());
    if dev_skip_burnin {
        plan.warnings
            .push("dev: the burn-in gate is skipped".to_string());
        plan.gate.clear();
        plan.ok = plan.error.is_none();
    }
    let mut a = Action::destructive(
        "map apply",
        dry_run,
        format!(
            "sign and publish cluster {} epoch {}",
            d.map.cluster, d.map.epoch
        ),
        Targets::one(Target::own(
            TargetKind::Database,
            format!(
                "cluster {}'s published map: epoch {} is added to the control database and every node takes it on its next poll",
                d.map.cluster, d.map.epoch
            ),
        )),
    );
    a.steps = vec![
        format!("check the draft against epoch {}", plan.from_epoch),
        format!("sign epoch {} with the map key", plan.to_epoch),
        "insert it into cluster_maps; every node takes it on its next poll".to_string(),
    ];
    for id in &promoted {
        a.steps.push(format!("disk {id} passed burn-in: in"));
    }
    a.warnings = plan.warnings.clone();
    a.details = serde_json::to_value(&plan)?;
    a.details["draft_hash"] = serde_json::json!(fingerprint);
    if !plan.ok {
        return Err(out::err(
            out::REFUSED,
            format!("the draft cannot be applied:\n{}", plan_text(&plan)),
        ));
    }
    // no third placement change while two are unsettled: old epochs must never pile up; and a
    // draining disk goes out only once its drain has settled (taking it out moves nothing, so
    // the moves alone never asked)
    let moves = plan.plan.as_ref().is_some_and(|p| p.moved > 0);
    let drained = drained_out(published.as_ref(), &d.map);
    if let (true, Some(base)) = (moves || !drained.is_empty(), published.as_ref()) {
        let heard = settling(ctl, base).await?;
        if let Some(waiting) = settle_wait(moves, &drained, &heard.for_change(&drained)) {
            let why = if drained.is_empty() {
                String::new()
            } else if heard.unheard.is_some() {
                format!(" (no server of the map reported in the last {} minutes, so nothing shows the drain of disks {drained:?} copied their shards away: out now, they would stop serving them)", SETTLED_FRESH.get() / 60)
            } else {
                format!(" (disks {drained:?} still drain: out now, they would stop serving shards not copied away yet)")
            };
            return Err(out::err(
                out::REFUSED,
                format!(
                    "epochs {waiting:?} are unsettled: the servers still move their shards{why}; `azctl map progress` shows when they settle, then apply this one"
                ),
            ));
        }
    }
    if dry_run {
        return Ok(a);
    }
    if !yes {
        for line in &from_elsewhere {
            say!("{line}");
        }
    }
    if !super::config::confirm(&format!("sign and publish epoch {}?", d.map.epoch), yes)? {
        return Err(out::err(out::REFUSED, "cancelled"));
    }
    let key = signing_key(ctl, env).await?;
    d.map.created_at = now();
    settle_receipts(&mut d.map);
    let row = key
        .sign(&d.map)
        .map_err(|e| out::err(out::REFUSED, e.to_string()))?;
    // the block keys first, then the epoch that needs them (K3-9)
    a.warnings.extend(seal_keys_first(ctl, &row).await?);
    // kept on this computer too: a database restored from an older export gets it back
    if let Some(w) = publish_keeping(ctl, env, &row).await? {
        a.warnings.push(w);
    }
    discard_draft(env)?;
    a.finish(serde_json::json!({ "epoch": row.epoch, "hash": row.hash, "key_gen": row.key_gen }));
    Ok(a)
}

/// The map that a node says it holds, beside the newest published one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Holds {
    /// It has named none, or none is published.
    NotSaid,
    /// It has the number of the published one, and has not said which map that is.
    NumberOnly,
    Published,
    Older,
    Newer,
    /// Another map under the number of the published one: only the root key ends that.
    AnotherWithThisNumber,
}

impl Holds {
    pub(super) fn of(
        epoch: Option<u64>,
        hash: Option<MapHash>,
        published: Option<MapMark>,
    ) -> Holds {
        let (Some(epoch), Some(published)) = (epoch, published) else {
            return Holds::NotSaid;
        };
        match (epoch.cmp(&published.number().get()), hash) {
            (Ordering::Less, _) => Holds::Older,
            (Ordering::Greater, _) => Holds::Newer,
            (Ordering::Equal, None) => Holds::NumberOnly,
            (Ordering::Equal, Some(hash)) if hash == published.hash() => Holds::Published,
            (Ordering::Equal, Some(_)) => Holds::AnotherWithThisNumber,
        }
    }

    /// What stands behind the node's epoch.
    const fn note(self) -> &'static str {
        match self {
            Holds::NotSaid | Holds::Published | Holds::Older | Holds::Newer => "",
            Holds::NumberOnly => ", which map it is was not said",
            Holds::AnotherWithThisNumber => ", another map under this number: `azctl map settle`",
        }
    }
}

/// One node's view of the map, for `map progress`.
#[derive(Debug, Clone, Serialize)]
pub struct NodeEpoch {
    /// The node.
    pub node_id: i64,
    pub name: String,
    /// The map epoch its last heartbeat named, and when that was.
    pub epoch: Option<u64>,
    /// Which map that is, beside the published one.
    pub holds: Holds,
    pub reported_at: Option<i64>,
    /// Whether its PG engine has settled under the newest published epoch
    /// ([`azlin_proto::pghealth::settled_under`], the rule `map apply` and AzCtl's watch use).
    pub settled: bool,
    /// The groups its PG engine has waiting for a move or a rebuild, and the bytes still to copy;
    /// none without a report.
    pub groups_waiting: Option<u64>,
    pub bytes_left: Option<u64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ProgressDoc {
    /// The cluster and its newest published epoch.
    pub cluster: String,
    pub epoch: Option<u64>,
    /// Nodes that hold the newest epoch, of all that report one.
    pub current: usize,
    /// Nodes whose PG engine has settled under the newest epoch.
    pub settled: usize,
    /// Every node's epoch.
    pub nodes: Vec<NodeEpoch>,
    /// The groups waiting for a move or a rebuild over every node that reported (ARCH27 K1-4:
    /// it was always none, although `map apply`'s refusal sends the operator here).
    pub moves_left: Option<u64>,
    /// The bytes those moves still copy.
    pub bytes_left: Option<u64>,
}

pub async fn progress(ctl: &Ctl, env: &str, cluster: &str) -> anyhow::Result<ProgressDoc> {
    use azlin_proto::pghealth::PgHealth;
    let mark = match published(ctl, env, cluster).await? {
        Some((row, _)) => Some(
            row.mark()
                .map_err(|e| out::err(out::REFUSED, e.to_string()))?,
        ),
        None => None,
    };
    let epoch = mark.map(|mark| mark.number().get());
    let nodes = ctl.nodes(None).await?;
    // the control database's clock beside each row: a report's age is read on it (K8-5)
    let rs = ctl.rows(&heartbeats_sql(), vec![]).await?;
    let mut out = Vec::new();
    for n in nodes {
        let r = rs
            .iter()
            .find(|r| r.get("node_id").map(String::as_str) == Some(n.id.to_string().as_str()));
        let num = |k: &str| r.and_then(|r| r.get(k)).and_then(|v| v.parse::<i64>().ok());
        let heard = num("db_now").map(|t| Heard::new(t, num("received_at"), num("reported_at")));
        let pg = r
            .and_then(|r| r.get("pg_health"))
            .and_then(|b| serde_json::from_str::<PgHealth>(b).ok())
            .map(|h| super::rebalance::on_db_clock(&h, heard));
        let settled = match (epoch, heard) {
            (Some(e), Some(h)) => super::rebalance::settled_under(pg.as_ref(), e, h.db_now.get()),
            _ => false,
        };
        let named = r
            .and_then(|r| r.get("map_epoch"))
            .and_then(|v| v.parse().ok());
        let holds = Holds::of(named, r.and_then(said_hash), mark);
        out.push(NodeEpoch {
            node_id: n.id,
            name: n.name.clone(),
            epoch: named,
            holds,
            reported_at: num("reported_at"),
            settled: settled && holds != Holds::AnotherWithThisNumber,
            groups_waiting: pg.as_ref().map(|h| h.backlog.values().sum()),
            bytes_left: pg.as_ref().map(|h| h.bytes_left),
        });
    }
    let sum = |f: fn(&NodeEpoch) -> Option<u64>| -> Option<u64> {
        out.iter().filter_map(f).reduce(u64::saturating_add)
    };
    Ok(ProgressDoc {
        cluster: cluster.to_string(),
        epoch,
        current: out.iter().filter(|n| n.holds == Holds::Published).count(),
        settled: out.iter().filter(|n| n.settled).count(),
        moves_left: sum(|n| n.groups_waiting),
        bytes_left: sum(|n| n.bytes_left),
        nodes: out,
    })
}

pub fn progress_text(p: &ProgressDoc) -> String {
    let mut t = match p.epoch {
        Some(e) => format!(
            "cluster {} epoch {}: {} of {} nodes hold it, {} settled under it\n",
            p.cluster,
            e,
            p.current,
            p.nodes.len(),
            p.settled
        ),
        None => format!("cluster {}: no map published\n", p.cluster),
    };
    if let (Some(groups), Some(bytes)) = (p.moves_left, p.bytes_left) {
        t.push_str(&format!(
            "  {groups} group(s) wait for a move or a rebuild, {bytes} bytes left\n"
        ));
    }
    for n in &p.nodes {
        t.push_str(&format!(
            "  {:<10} {}{}\n",
            n.name,
            n.epoch
                .map(|e| format!("epoch {e}{}", n.holds.note()))
                .unwrap_or_else(|| "-".into()),
            if n.settled { ", settled" } else { "" }
        ));
    }
    t
}

/// `map show`: the draft, the published epoch and what differs.
#[derive(Debug, Clone, Serialize)]
pub struct ShowDoc {
    pub cluster: String,
    /// The newest published map, its hash and the map-key generation that signed it.
    pub published: Option<ClusterMap>,
    pub published_hash: Option<String>,
    pub key_gen: Option<u32>,
    /// The draft on this machine, and what it changes.
    pub draft: Option<Draft>,
    pub changes: Vec<String>,
    /// Per server: disks by state, for the tree view.
    pub servers: Vec<ServerSummary>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ServerSummary {
    /// The server, its name and its datacenter's name.
    pub id: ServerId,
    pub name: String,
    pub dc: String,
    /// Its disks that are not out, then by state.
    pub disks: usize,
    pub in_disks: usize,
    pub burn_in: usize,
    pub draining: usize,
    /// The capacity of its `In` disks.
    pub capacity_gb: u64,
    /// Still waiting for its first hardware report.
    pub pending: bool,
}

pub fn summaries(d: &Draft) -> Vec<ServerSummary> {
    d.map
        .servers
        .iter()
        .map(|s| {
            let ks: Vec<&Disk> = d.map.disks_of(s.id).collect();
            let count = |st: DiskState| ks.iter().filter(|k| k.state == st).count();
            ServerSummary {
                id: s.id,
                name: s.name.clone(),
                dc: d.map.dc(s.dc).map(|x| x.name.clone()).unwrap_or_default(),
                disks: ks.iter().filter(|k| k.state != DiskState::Out).count(),
                in_disks: count(DiskState::In),
                burn_in: count(DiskState::BurnIn) + count(DiskState::New),
                draining: count(DiskState::Draining),
                capacity_gb: ks
                    .iter()
                    .filter(|k| k.state == DiskState::In)
                    .map(|k| u64::from(k.capacity_gb))
                    .sum(),
                pending: d.pending.iter().any(|p| p.id == s.id),
            }
        })
        .collect()
}

pub async fn show(ctl: &Ctl, env: &str, cluster: &str) -> anyhow::Result<ShowDoc> {
    let published = published(ctl, env, cluster).await?;
    let draft = load_draft(env)?;
    let servers = match (&draft, &published) {
        (Some(draft), _) => summaries(draft),
        (None, Some((_, map))) => summaries(&Draft::on(map, now())),
        (None, None) => Vec::new(),
    };
    Ok(ShowDoc {
        cluster: cluster.to_string(),
        changes: draft
            .as_ref()
            .map(|d| change_lines(published.as_ref().map(|(_, m)| m), &d.map))
            .unwrap_or_default(),
        servers,
        published_hash: published.as_ref().map(|(r, _)| r.hash.clone()),
        key_gen: published.as_ref().map(|(r, _)| r.key_gen),
        published: published.map(|(_, m)| m),
        draft,
    })
}

pub fn show_text(s: &ShowDoc) -> String {
    let mut t = match &s.published {
        Some(m) => format!(
            "cluster {}, run by {}: epoch {} ({}), rule {}, signed by map key g{}\n",
            s.cluster,
            m.operator,
            m.epoch,
            s.published_hash
                .as_deref()
                .and_then(|h| h.get(..12))
                .unwrap_or("-"),
            m.rule().name(),
            s.key_gen.unwrap_or(0)
        ),
        None => format!("cluster {}: no map published yet\n", s.cluster),
    };
    for v in &s.servers {
        t.push_str(&format!(
            "  {:<12} {:<8} {:>2} disks: {} in, {} in burn-in, {} draining, {} TB{}\n",
            v.name,
            v.dc,
            v.disks,
            v.in_disks,
            v.burn_in,
            v.draining,
            v.capacity_gb / 1000,
            if v.pending {
                "  (waiting for its first report)"
            } else {
                ""
            }
        ));
    }
    match &s.draft {
        Some(d) => {
            t.push_str(&format!("draft of epoch {}:\n", d.map.epoch));
            for c in &s.changes {
                t.push_str(&format!("  {c}\n"));
            }
            t.push_str("`azctl map plan` to see what it moves\n");
        }
        None => t.push_str("no draft\n"),
    }
    t
}

/// The addresses at which apps reach the server of row `n`: the public ones of the row, at the port
/// that every server listens on.
#[must_use]
pub fn udp_of(n: &Node) -> Vec<SocketAddr> {
    [&n.ipv4, &n.ipv6]
        .into_iter()
        .flatten()
        .filter_map(|ip| ip.trim().parse::<IpAddr>().ok())
        .map(|ip| SocketAddr::new(ip, NATIVE_PORT))
        .collect()
}

/// The server of row `n` as the map lists it, in datacenter `dc`. Apps reach it at `udp`. Its three keys were made by the `azctl` that
/// took the machine in, and this row has the signature of that operator: whoever can write into the database cannot put another key
/// into it.
///
/// # Errors
/// The row names no key for the links between the servers: the others could not tell who dials them. Or it names no key of suite 3 that
/// secrets are sealed to: the server could be given no key of the metadata group.
pub fn server_from_node(
    n: &super::signed::Signed<Node>,
    dc: DcId,
    udp: Vec<SocketAddr>,
) -> anyhow::Result<Server> {
    let refuse = |why: &str| out::err(out::REFUSED, format!("server {} ({}): {why}", n.name, n.id));
    let link = LinkId::parse(n.mesh_id.trim())
        .map_err(|_| refuse("its row names no key for the links between the servers"))?;
    let seal = azlin_proto::keys::strong_public_of(&n.box_pubkey).map_err(|_| {
        refuse("its row names no strong key that secrets are sealed to: `azctl server add` makes one for a new server")
    })?;
    let id = u32::try_from(n.id).map_err(|_| refuse("its number is too large for the map"))?;
    Ok(Server {
        id,
        dc,
        name: n.name.clone(),
        sign_pubkey: n.sign_pubkey.clone(),
        link,
        seal: BoxId::of(&seal),
        state: ServerState::Member,
        cluster_addr: n.cluster_addr.clone(),
        udp,
    })
}
