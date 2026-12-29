//! `azctl map`: the cluster map from the operator's side.
//!
//! The next epoch is prepared as a DRAFT on this machine (`<config>/<env>/map-draft.json`): `map
//! init`, `map rule`, `map dc add`, `server add` / `confirm` / `drain` / `remove` and `disk
//! add` / `state` / `weight` / `replace` all edit it. `map plan` is the dry run against the
//! published epoch: the shard positions that move, the bytes and the time at the link's speed,
//! what the layout survives, and the burn-in gate (a disk becomes `In` only with a passed burn-in
//! record of its own server for its serial). `map apply` signs the draft with the operator's map
//! key (keychain `<env>/map-key`, never the token master) and inserts it into `cluster_maps`; the
//! nodes take it on their next poll, and `map progress` shows how far it spread.
//!
//! The pure editing steps are functions over the draft, so the tests drive them without Turso.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use azlin_proto::args;
use azlin_proto::control::{rows, Heard};
use azlin_proto::inventory::{BurnInRecord, DiskRole, Inventory, Verdict};
use azlin_proto::master::{GenerationRow, Pin, Trust};
use azlin_proto::placement::diff::{self, Plan};
use azlin_proto::placement::gate::{self, Evidence, Stopped};
use azlin_proto::placement::map::{
    ClusterMap, Dc, DcId, Disk, DiskId, DiskState, Rule, Server, ServerId, ServerState,
};
use azlin_proto::placement::sign::{self, MapKey, MapRow};
use azlin_proto::units::Secs;
use serde::{Deserialize, Serialize};

use azinit::s3d::cluster::roster::has_to_agree;
use azinit::s3d::placed::map_voters;
use azinit::s3d::raft::Voters;
use azinit::util::now;

use super::config::{config_dir, secret_name};
use super::control::Ctl;
use super::env::Env;
use super::keychain;
use super::out::{self, Action};
use super::target::{Target, TargetKind, Targets};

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
    /// The published epoch the draft builds on (0: nothing published yet) and its hash; `map
    /// apply` refuses a draft whose base is no longer the newest epoch.
    pub base_epoch: u64,
    pub base_hash: String,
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
    /// A draft on top of `published` (or the first epoch of `cluster`).
    pub fn on(published: Option<&ClusterMap>, cluster: &str, now: i64) -> Draft {
        match published {
            Some(m) => Draft {
                v: 1,
                base_epoch: m.epoch,
                base_hash: sign::map_hash_hex(m),
                map: m.successor(now),
                pending: Vec::new(),
                serials: BTreeMap::new(),
                refused: Vec::new(),
                steps: Vec::new(),
            },
            None => Draft {
                v: 1,
                base_epoch: 0,
                base_hash: String::new(),
                map: ClusterMap::first(cluster, Rule::ONE_SERVER, now),
                pending: Vec::new(),
                serials: BTreeMap::new(),
                refused: Vec::new(),
                steps: Vec::new(),
            },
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
    map.rule = Rule::named(name).ok_or_else(|| {
        bad(format!(
            "no rule {name}: one-server, three-servers, three-dcs-one-server, three-dcs-two-servers, three-dcs, many-dcs"
        ))
    })?;
    Ok(())
}

/// Adds a server (or updates its dialing details when it is there already).
pub fn put_server(map: &mut ClusterMap, s: Server) -> anyhow::Result<()> {
    if map.dc(s.dc).is_none() {
        return Err(bad(format!("datacenter {} is not in the map", s.dc)));
    }
    match map.servers.iter_mut().find(|x| x.id == s.id) {
        Some(x) => *x = s,
        None => map.servers.push(s),
    }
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

/// `server remove`: the server's disks go `Out`. Without `force` only a server whose disks are
/// already draining in the published map (so its shards had an epoch to move away) is taken:
/// redundancy never drops by a removal. `force` is for a dead server whose shards are rebuilt.
pub fn remove_server(
    published: Option<&ClusterMap>,
    map: &mut ClusterMap,
    server: ServerId,
    force: bool,
) -> anyhow::Result<usize> {
    if map.server(server).is_none() {
        return Err(out::err(
            out::NOT_FOUND,
            format!("no server {server} in the map"),
        ));
    }
    if !force {
        let still_in: Vec<DiskId> = published
            .map(|m| {
                m.disks_of(server)
                    .filter(|k| k.state == DiskState::In)
                    .map(|k| k.id)
                    .collect()
            })
            .unwrap_or_default();
        if !still_in.is_empty() {
            return Err(out::err(
                out::REFUSED,
                format!(
                    "server {server} still holds shards on disks {still_in:?} in the published map: `server drain {server}`, `map apply`, wait for the moves, then remove (--force for a dead server)"
                ),
            ));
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
    map.meta_voters.retain(|v| *v != server);
    Ok(n)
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

/// Whether the servers that stay need `server`, which leaves with `new`, to change the Raft voters: they are no majority of the voters
/// that `old` names. The servers judge it by the same rule ([`has_to_agree`]) and by the voters that Raft holds.
fn still_votes(old: &ClusterMap, new: &ClusterMap, server: ServerId) -> bool {
    let ids = |map: &ClusterMap| -> BTreeSet<u64> {
        map_voters(map).unwrap_or_default().into_keys().collect()
    };
    has_to_agree(u64::from(server), &Voters::Are(vec![ids(old)]), &ids(new))
}

/// What a server that stays is called, where it answers and which key it has, when the draft changes
/// it: whoever holds the key and the address in the map is handed that server's part of the files.
fn server_changes(was: &Server, is: &Server) -> Vec<String> {
    let of = format!("server {} ({})", is.name, is.id);
    [
        ("name", &was.name, &is.name),
        ("key", &was.sign_pubkey, &is.sign_pubkey),
        ("address", &was.cluster_addr, &is.cluster_addr),
        ("address for clients", &was.public_url, &is.public_url),
    ]
    .into_iter()
    .filter(|(_, was, is)| was != is)
    .map(|(what, was, is)| format!("{of}: its {what} changes from {was} to {is}"))
    .collect()
}

/// One line of what the draft changes against the published map.
fn changes(old: Option<&ClusterMap>, new: &ClusterMap) -> Vec<String> {
    let mut out = Vec::new();
    let Some(old) = old else {
        out.push(format!("the first epoch of cluster {}", new.cluster));
        return out;
    };
    if old.rule != new.rule {
        out.push(format!("rule {} -> {}", old.rule.name(), new.rule.name()));
    }
    for d in &new.dcs {
        if old.dc(d.id).is_none() {
            out.push(format!("datacenter {} ({}) joins", d.name, d.id));
        }
    }
    for s in &new.servers {
        match (old.server(s.id).map(|o| o.state), s.state) {
            (Some(ServerState::Member), ServerState::Member) => {
                if let Some(was) = old.server(s.id) {
                    out.extend(server_changes(was, s));
                }
            }
            (Some(ServerState::Removed), ServerState::Removed) | (None, ServerState::Removed) => {}
            (None, ServerState::Member) => out.push(format!("server {} ({}) joins", s.name, s.id)),
            (Some(ServerState::Member), ServerState::Removed) => {
                let then = if still_votes(old, new, s.id) {
                    "if it still runs and was not replaced, leave it on until the Raft voters are changed, the servers that stay are no majority without it"
                } else {
                    "the others let it in no more"
                };
                out.push(format!("server {} ({}) is removed: {then}", s.name, s.id));
            }
            (Some(ServerState::Removed), ServerState::Member) => {
                out.push(format!("server {} ({}) is taken in again", s.name, s.id));
            }
        }
    }
    for k in &new.disks {
        match old.disk(k.id) {
            None => out.push(format!(
                "disk {} on server {} joins as {}",
                k.id,
                k.server,
                k.state.as_str()
            )),
            Some(o) if o.state != k.state => out.push(format!(
                "disk {}: {} -> {}",
                k.id,
                o.state.as_str(),
                k.state.as_str()
            )),
            Some(o) if o.weight_milli != k.weight_milli => out.push(format!(
                "disk {}: weight {} -> {}",
                k.id, o.weight_milli, k.weight_milli
            )),
            Some(_) => {}
        }
    }
    out
}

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
    /// What the draft changes, a line each.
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

/// The plan of `draft` against `published`.
pub fn plan_doc(
    published: Option<&ClusterMap>,
    draft: &Draft,
    evidence: &[Evidence],
    stored_bytes: u64,
    link_bytes_per_sec: u64,
) -> PlanDoc {
    let new = &draft.map;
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
    let (plan, error) = match (new.validate(), moved) {
        (Err(e), _) => (None, Some(e.to_string())),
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
    let unchanged =
        published.is_some_and(|m| sign::canonical(&with_epoch(m, new)) == sign::canonical(new));
    if unchanged {
        warnings.push("the draft changes nothing against the published epoch".to_string());
    }
    PlanDoc {
        cluster: new.cluster.clone(),
        from_epoch: published.map(|m| m.epoch).unwrap_or(0),
        to_epoch: new.epoch,
        rule: new.rule.name().to_string(),
        changes: changes(published, new),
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

/// `m` as if it were at `new`'s epoch (to tell a draft that changes nothing).
fn with_epoch(m: &ClusterMap, new: &ClusterMap) -> ClusterMap {
    let mut c = m.clone();
    c.epoch = new.epoch;
    c.prev = new.prev.clone();
    c.created_at = new.created_at;
    c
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

/// The map-key rows. They say which newer keys an older one vouches for, never which key is ours
/// ([`own_trust`]).
pub async fn key_rows(ctl: &Ctl) -> anyhow::Result<Vec<GenerationRow>> {
    let r = ctl
        .client
        // gate:rows-of-servers allow: the first key comes from the keychain, these rows only add the ones it vouches for
        .query("select * from map_keys order by gen", vec![])
        .await?;
    Ok(r.iter().filter_map(rows::row_generation).collect())
}

/// The map keys whose signature counts for azctl: the one in this computer's keychain, the older
/// ones that a rotation kept beside it, and every newer one that the newest of them vouches for
/// (another computer rotated the key).
///
/// The first key never comes out of the table `map_keys`. Whoever can write that table put his own
/// key in front, signed a map of the cluster in which server 3 was his computer, and azctl built
/// the next map on it.
///
/// # Errors
/// The keychain has no map key or could not be read: whose maps are good is not known then.
pub fn own_trust(env: &str, key_rows: &[GenerationRow]) -> anyhow::Result<Trust> {
    let kept = |name: &str| -> anyhow::Result<Option<Pin>> {
        let unread = |why: String| keychain::not_read("the map key", &why);
        match keychain::public_checked(name).map_err(unread)? {
            Some(anchor) => Pin::parse_anchor(&anchor).map(Some).map_err(unread),
            None => Ok(None),
        }
    };
    let own = kept(&key_name(env))?.ok_or_else(|| {
        out::err(
            out::NOT_CONFIGURED,
            format!(
                "this computer's keychain has no map key of {env}, so whether a map of the cluster or a price list is ours cannot be checked: copy `{}` from the keychain of the computer that made it",
                key_name(env)
            ),
        )
    })?;
    let mut anchors: Vec<Pin> = Vec::new();
    for gen in 0..own.gen {
        if let Some(pin) = kept(&kept_key_name(env, gen))? {
            let pin = in_use_since(pin, &anchors, key_rows);
            anchors.push(pin);
        }
    }
    let own = in_use_since(own, &anchors, key_rows);
    anchors.push(own);
    Ok(sign::key_trust(&anchors, &[], key_rows, false))
}

/// The map key `pin` with the time since when it is in use, which ends the time of the ones before
/// it. Only a row that one of the `older` keys vouched for says it: whoever writes the table could
/// otherwise name a time far ahead and keep an older key good.
fn in_use_since(mut pin: Pin, older: &[Pin], key_rows: &[GenerationRow]) -> Pin {
    let says = key_rows.iter().find(|r| {
        r.gen == pin.gen
            && r.pubkey == pin.pubkey
            && older.iter().any(|voucher| sign::vouched_by(r, voucher))
    });
    if let Some(row) = says {
        pin.activated_at = row.activated_at;
    }
    pin
}

/// The newest published map of `cluster` that verifies, with its row. This computer remembers its
/// epoch ([`super::seen::Seen::map`]).
pub async fn published(
    ctl: &Ctl,
    env: &str,
    cluster: &str,
) -> anyhow::Result<Option<(MapRow, ClusterMap)>> {
    let r = ctl
        .client
        .query(
            "select cluster, epoch, body, hash, key_gen, sig, created_at from cluster_maps where cluster = ? order by epoch desc limit 4",
            args![cluster],
        )
        .await?;
    let rows: Vec<MapRow> = r
        .iter()
        .map(|r| MapRow {
            cluster: r.str("cluster"),
            epoch: u64::try_from(r.i64("epoch")).unwrap_or(0),
            body: r.str("body"),
            hash: r.str("hash"),
            key_gen: u32::try_from(r.i64("key_gen")).unwrap_or(u32::MAX),
            sig: r.str("sig"),
            created_at: r.i64("created_at"),
        })
        .collect();
    let Some(newest) = rows.first() else {
        return Ok(None);
    };
    let trust = own_trust(env, &key_rows(ctl).await?)?;
    let map = sign::verify_row(&trust, newest, now()).map_err(|e| {
        out::err(
            out::REFUSED,
            format!(
                "the newest published map (epoch {}) does not verify: {e}",
                newest.epoch
            ),
        )
    })?;
    ctl.seen
        .change(|seen| seen.map(&map.cluster, map.epoch))
        .await?;
    Ok(Some((newest.clone(), map)))
}

/// The draft, or a new one on top of the published map.
pub async fn draft(
    ctl: &Ctl,
    env: &str,
    cluster: &str,
) -> anyhow::Result<(Draft, Option<ClusterMap>)> {
    let published = published(ctl, env, cluster).await?.map(|(_, m)| m);
    let d = match load_draft(env)? {
        Some(d) => d,
        None => Draft::on(published.as_ref(), cluster, now()),
    };
    Ok((d, published))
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

// ---- the map key --------------------------------------------------------------------------------

fn key_name(env: &str) -> String {
    secret_name(env, "map-key")
}

/// Where a rotation keeps the map key of generation `gen` beside the current one.
fn kept_key_name(env: &str, gen: u32) -> String {
    secret_name(env, &format!("map-key-g{gen}"))
}

/// The public half of the operator's map key (`g<N>:<public key>`), read without unlocking it.
pub fn own_anchor(env: &str) -> Option<azlin_proto::master::Pin> {
    keychain::public(&key_name(env)).and_then(|a| azlin_proto::master::Pin::parse_anchor(&a).ok())
}

/// The operator's current map key from the keychain (unlocked to sign), as a three-way answer: a
/// key store that could not be read, or an entry that is no map key, is [`keychain::Read::Failed`]
/// and never "no key" (X-DELTA-OPS-CMD-25: `map key init` made a second key where the read failed).
pub fn map_key_read(env: &str) -> keychain::Read<MapKey> {
    match keychain::read(&key_name(env)) {
        keychain::Read::Found(s) => match MapKey::from_entry(&s) {
            Ok(k) => keychain::Read::Found(k),
            Err(e) => keychain::Read::Failed(format!("{}: {e}", key_name(env))),
        },
        keychain::Read::Absent => keychain::Read::Absent,
        keychain::Read::Failed(why) => keychain::Read::Failed(why),
    }
}

/// The operator's current map key from the keychain, none when it holds none or could not be read:
/// for a display that degrades to "no key". A step that makes or rotates a key reads
/// [`map_key_read`].
pub fn map_key(env: &str) -> Option<MapKey> {
    match map_key_read(env) {
        keychain::Read::Found(k) => Some(k),
        keychain::Read::Absent | keychain::Read::Failed(_) => None,
    }
}

/// `map key init`: a first map key (generation 0) in the keychain and its root row in
/// `map_keys`. A key that exists is kept.
pub async fn key_init(ctl: &Ctl, env: &str) -> anyhow::Result<(MapKey, bool)> {
    let rows = key_rows(ctl).await?;
    // a key is made only where the keychain says it holds none: one that did not read stops here,
    // and the `Absent` of this read is the licence `create` writes through (a key another azctl
    // made since is refused there, never written over: X-DELTA-STRUCT-KIT-8)
    let none = match keychain::seen(&key_name(env), "the map key")? {
        keychain::Seen::Found(entry, _) => {
            // an entry that is no map key is no absent one: it is kept as it is
            let k = MapKey::from_entry(&entry).map_err(|e| {
                keychain::not_read("the map key", &format!("{}: {e}", key_name(env)))
            })?;
            if !rows.iter().any(|r| r.gen == k.gen) {
                insert_key_row(ctl, &k.root_row(now())).await?;
            }
            return Ok((k, false));
        }
        keychain::Seen::Absent(none) => none,
    };
    if let Some(r) = rows.first() {
        return Err(out::err(
            out::REFUSED,
            format!(
                "map_keys has generation {} already, but this keychain has no map key: copy `{}` from the machine that made it",
                r.gen,
                key_name(env)
            ),
        ));
    }
    let k = MapKey::generate(0);
    keychain::create(none, &key_name(env), &k.entry())
        .map_err(|e| anyhow::anyhow!("the keychain did not take the map key: {e}"))?;
    insert_key_row(ctl, &k.root_row(now())).await?;
    Ok((k, true))
}

async fn insert_key_row(ctl: &Ctl, r: &GenerationRow) -> anyhow::Result<()> {
    ctl.client
        .execute(
            "insert into map_keys (gen, pubkey, vouched_by, vouch, activated_at, created_at) values (?, ?, ?, ?, ?, ?)",
            args![r.gen, r.pubkey.as_str(), r.vouched_by, r.vouch.clone(), r.activated_at, now()],
        )
        .await?;
    Ok(())
}

/// `map key rotate`: the next generation, vouched for by the current key, becomes the keychain's
/// key (the old one stays as `<env>/map-key-g<N>`). The caller re-signs the current map with it.
///
/// The new key is kept as `<env>/map-key-g<N+1>` before its row is published (K3-5). Published
/// first, a run cut off before the keychain write left nodes trusting a generation whose
/// private half existed nowhere; once the old one retired (24 h) no map could be signed, and
/// the re-run collided on the row. A run cut off after the publish is finished by the next
/// one: the row of N+1 is there and the kept key is its key.
pub async fn key_rotate(ctl: &Ctl, env: &str) -> anyhow::Result<MapKey> {
    let old = match map_key_read(env) {
        keychain::Read::Found(k) => k,
        keychain::Read::Absent => {
            return Err(out::err(
                out::NOT_CONFIGURED,
                "no map key in this keychain: `azctl map key init`",
            ))
        }
        keychain::Read::Failed(why) => return Err(keychain::not_read("the map key", &why)),
    };
    let gen = old.gen.saturating_add(1);
    let kept = kept_key_name(env, gen);
    let keep = |name: &str, k: &MapKey| -> anyhow::Result<()> {
        keychain::put(name, &format!("the map key `{name}`"), &k.entry()).map(|_| ())
    };
    keep(&kept_key_name(env, old.gen), &old)?;
    let published = key_rows(ctl).await?.into_iter().find(|r| r.gen == gen);
    let next = match published {
        // a rotation cut off after its publish: its kept key is the published one
        Some(row) => {
            let held = match keychain::read(&kept) {
                keychain::Read::Found(s) => MapKey::from_entry(&s)
                    .ok()
                    .filter(|k| k.gen == gen && k.public_b64() == row.pubkey),
                keychain::Read::Absent => None,
                keychain::Read::Failed(why) => {
                    return Err(keychain::not_read(&format!("the map key `{kept}`"), &why))
                }
            };
            held.ok_or_else(|| {
                out::err(
                    out::REFUSED,
                    format!(
                        "map_keys has generation {gen} already, but this keychain does not hold its key (`{kept}`): copy it from the machine that rotated"
                    ),
                )
            })?
        }
        None => {
            let next = MapKey::generate(gen);
            keep(&kept, &next)?;
            insert_key_row(ctl, &old.vouch(&next, now())).await?;
            next
        }
    };
    keep(&key_name(env), &next)?;
    Ok(next)
}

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
            "cluster_maps: {e} (did someone publish epoch {} meanwhile? `azctl map show`)",
            row.epoch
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
            "select epoch from cluster_maps where cluster = ? order by epoch desc limit 16",
            args![published.cluster.as_str()],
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

/// Where `map apply` keeps a copy of every epoch it published from this computer: a control
/// database restored from an export older than an epoch gets it back from here (DOCS27 #6).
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
    match publish_raw(ctl, row).await {
        Ok(()) => Ok(kept.err().map(|e| {
            format!(
                "epoch {} was not kept in {}: {e:#}",
                row.epoch,
                records_dir(env).display()
            )
        })),
        Err(e) => {
            if kept.is_ok() && !azlin_proto::outcome::MayHaveApplied::may_have_applied(&e) {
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

/// What a map key rotation did: the new key, the epoch signed again with it (none: no map was
/// published yet) and, when that epoch could not be kept on this computer, why.
pub struct Rotated {
    pub key: MapKey,
    pub epoch: Option<u64>,
    pub warning: Option<String>,
}

/// The work of `map key rotate` (the command and the setup window): the new generation, vouched for
/// by the old one, and the published map of `cluster` signed again with it as its next epoch,
/// published and kept on this computer like the epochs `map apply` publishes. Both callers held a
/// copy of this, and neither kept the epoch (REVIEW28 WO-9).
pub async fn rotate_and_resign(ctl: &Ctl, env: &str, cluster: &str) -> anyhow::Result<Rotated> {
    let was = published(ctl, env, cluster).await?;
    let key = key_rotate(ctl, env).await?;
    let (epoch, warning) = match was {
        Some((_, m)) => {
            let row = key
                .sign(&m.successor(now()))
                .map_err(|e| out::err(out::REFUSED, e.to_string()))?;
            let warning = publish_keeping(ctl, env, &row).await?;
            (Some(row.epoch), warning)
        }
        None => (None, None),
    };
    Ok(Rotated {
        key,
        epoch,
        warning,
    })
}

/// The epoch of `cluster` this computer kept, if it has it.
pub fn kept_record(env: &str, cluster: &str, epoch: u64) -> Option<MapRow> {
    let bytes = std::fs::read(record_path(env, cluster, epoch)).ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// The newest epoch of `cluster` that this computer published. The database that holds an older one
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

/// The epochs after `have` up to `theirs` that `kept` lacks, oldest first.
pub fn missing_epochs(have: u64, theirs: u64, kept: &[u64]) -> Vec<u64> {
    (have.saturating_add(1)..=theirs)
        .filter(|e| !kept.contains(e))
        .collect()
}

/// The newest map epoch a live server reports holding (its heartbeat's `map_epoch`, fresh within
/// [`SETTLED_FRESH`] by the control database's clock): among `servers` when given, else every
/// node's. None when none does.
pub async fn servers_epoch(ctl: &Ctl, servers: Option<&[i64]>) -> anyhow::Result<Option<u64>> {
    let rows = ctl.rows(&heartbeats_sql(), vec![]).await?;
    Ok(rows
        .iter()
        .filter(|r| {
            servers.is_none_or(|ids| {
                r.get("node_id")
                    .and_then(|v| v.parse::<i64>().ok())
                    .is_some_and(|id| ids.contains(&id))
            })
        })
        .filter(|r| heard_recently(r, SETTLED_FRESH))
        .filter_map(|r| r.get("map_epoch").and_then(|v| v.parse::<u64>().ok()))
        .max())
}

/// The servers hold epochs of `cluster` up to `theirs` that the database lacks (it holds `have`):
/// it was restored from an export made before they were applied. A new epoch on `have` would fork
/// from what the servers hold, and they refuse a fork. The epochs this computer kept are published
/// again, oldest first, each verified with the map key's trust, when it kept every one; else
/// nothing is written. Always an error to `map apply`: its draft was made on `have`.
async fn servers_ahead(
    ctl: &Ctl,
    env: &str,
    cluster: &str,
    have: u64,
    theirs: u64,
) -> anyhow::Error {
    let keys = match key_rows(ctl).await {
        Ok(k) => k,
        Err(e) => return e,
    };
    let trust = match own_trust(env, &keys) {
        Ok(t) => t,
        Err(e) => return e,
    };
    let kept: Vec<MapRow> = (have.saturating_add(1)..=theirs)
        .filter_map(|e| kept_record(env, cluster, e))
        .filter(|r| r.cluster == cluster && sign::verify_row(&trust, r, now()).is_ok())
        .collect();
    let epochs: Vec<u64> = kept.iter().map(|r| r.epoch).collect();
    let missing = missing_epochs(have, theirs, &epochs);
    if !missing.is_empty() {
        return out::err(
            out::REFUSED,
            format!(
                "the servers hold map epoch {theirs} (or this computer published it), the control database only {have}: rows were deleted from it, or it was restored from an export made before epochs {}..={theirs} were applied, and a new epoch on {have} would fork from the servers' (they refuse it). This computer has not kept epochs {missing:?} ({}): restore an export made after epoch {theirs} was applied, or run `azctl map apply` on the computer that applied it (it keeps them there); the servers serve on with epoch {theirs} meanwhile",
                have + 1,
                records_dir(env).display()
            ),
        );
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
/// [`draft_hash`] the confirmed preview showed; another draft is refused.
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
    let (mut d, published) = draft(ctl, env, cluster).await?;
    let fingerprint = draft_hash(&d);
    same_as_planned(planned, &fingerprint, "the draft")?;
    // a control database restored from an older export: the servers hold a newer epoch
    let have = published.as_ref().map(|m| m.epoch).unwrap_or(0);
    let servers: Option<Vec<i64>> = published
        .as_ref()
        .map(|m| m.servers.iter().map(|s| i64::from(s.id)).collect());
    let held = servers_epoch(ctl, servers.as_deref()).await?;
    if let Some(theirs) = held.max(newest_kept(env, cluster)?).filter(|t| *t > have) {
        return Err(servers_ahead(ctl, env, cluster, have, theirs).await);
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
    if !super::config::confirm(&format!("sign and publish epoch {}?", d.map.epoch), yes)? {
        return Err(out::err(out::REFUSED, "cancelled"));
    }
    let key = match map_key(env) {
        Some(k) => k,
        None if Env::of(env).is_dev() => key_init(ctl, env).await?.0,
        None => return Err(out::err(out::NOT_CONFIGURED, "no map key in this keychain: `azctl map key init` (or copy it from the machine that has it)")),
    };
    if key_rows(ctl).await?.is_empty() {
        insert_key_row(ctl, &key.root_row(now())).await?;
    }
    d.map.created_at = now();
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

/// One node's view of the map, for `map progress`.
#[derive(Debug, Clone, Serialize)]
pub struct NodeEpoch {
    /// The node.
    pub node_id: i64,
    pub name: String,
    /// The map epoch its last heartbeat named, and when that was.
    pub epoch: Option<u64>,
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
    let epoch = published(ctl, env, cluster).await?.map(|(r, _)| r.epoch);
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
        out.push(NodeEpoch {
            node_id: n.id,
            name: n.name.clone(),
            epoch: r
                .and_then(|r| r.get("map_epoch"))
                .and_then(|v| v.parse().ok()),
            reported_at: num("reported_at"),
            settled,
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
        current: out
            .iter()
            .filter(|n| n.epoch.is_some() && n.epoch == epoch)
            .count(),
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
                .map(|e| format!("epoch {e}"))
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
    let base = Draft::on(published.as_ref().map(|(_, m)| m), cluster, now());
    let shown = draft.as_ref().unwrap_or(&base);
    Ok(ShowDoc {
        cluster: cluster.to_string(),
        changes: draft
            .as_ref()
            .map(|d| changes(published.as_ref().map(|(_, m)| m), &d.map))
            .unwrap_or_default(),
        servers: summaries(shown),
        published_hash: published.as_ref().map(|(r, _)| r.hash.clone()),
        key_gen: published.as_ref().map(|(r, _)| r.key_gen),
        published: published.map(|(_, m)| m),
        draft,
    })
}

pub fn show_text(s: &ShowDoc) -> String {
    let mut t = match &s.published {
        Some(m) => format!(
            "cluster {} epoch {} ({}), rule {}, signed by map key g{}\n",
            s.cluster,
            m.epoch,
            s.published_hash
                .as_deref()
                .and_then(|h| h.get(..12))
                .unwrap_or("-"),
            m.rule.name(),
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

/// The servers a fresh draft needs dialing details for come from their `nodes` rows.
pub fn server_from_node(n: &azlin_proto::control::Node, dc: DcId) -> Server {
    Server {
        id: u32::try_from(n.id).unwrap_or(u32::MAX),
        dc,
        name: n.name.clone(),
        sign_pubkey: n.sign_pubkey.clone(),
        state: ServerState::Member,
        cluster_addr: n.cluster_addr.clone(),
        public_url: n.public_url.clone(),
    }
}
