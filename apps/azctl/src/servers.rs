//! The Servers & disks page: the cluster-map editor on its Map sub-page ([`crate::mapedit`]),
//! the disks' life (burn-in, health, drains, replace), and the Add-server wizard. The documents
//! of `map show`, `map plan` and `map progress` are read here too (the Capacity page's growth
//! card shows `map show`'s).
//!
//! The wizard has four steps: the server's details, its costs (for the books: price, rent,
//! write-off, VAT), Register (`server add`, planned and confirmed; then the boot instructions
//! to copy), and Check & confirm: AzCtl waits for the node's first hardware report (`server
//! status` says "waiting" until then) and shows the configuration check as green, amber or red
//! rows with the fix, then Confirm puts the admitted disks into burn-in. Everything runs through
//! azctl's library, linked in (`map ...`, `server ...`, `disk ...`); the IPMI password is a form
//! field handed to its run as AZLIN_IPMI_PASSWORD, never an argument ([`crate::forms`]).

use azul::prelude::*;
use serde::Deserialize;
use serde_json::Value;

use crate::actions::{ActionKind, ActionRequest};
use crate::forms::{Field, Forms};
use crate::l10n::{count, decimal, t, t_args, tr, Arg};
use crate::pages::{place, Fetch, Filters, Page};
use crate::ui::{
    badge, button, card_help, field, form_row, info, para, primary, quiet, segmented, table,
    text, tip, vcol, Row, Tone,
};
use crate::view::{pending, slot};
use crate::{ids, look, model::Body, Act, AzCtl, Seg};

// ==== the documents ====

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct RuleBody {
    /// At most this many shards of a group per datacenter, and per server.
    pub max_per_dc: u8,
    pub max_per_server: u8,
    /// Datacenters, and servers, take their share whatever their weight.
    pub whole_dc: bool,
    pub whole_server: bool,
}

/// A storage class: its name and how its pieces are spread.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct ClassBody {
    pub name: String,
    pub rule: RuleBody,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct DcBody {
    /// The datacenter, its name and metro.
    pub id: u32,
    pub name: String,
    pub metro: String,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct ServerBody {
    /// The server (its node id), its datacenter, name and cluster address.
    pub id: u32,
    pub dc: u32,
    pub name: String,
    pub cluster_addr: String,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct DiskBody {
    /// The disk, its server and its tag (the node names it so; no serial).
    pub id: u32,
    pub server: u32,
    pub tag: String,
    /// Its size, the base of its weight.
    pub capacity_gb: u32,
    /// new | burn-in | in | draining | out.
    pub state: String,
    /// 1000 = its full share for its size.
    pub weight_milli: u32,
    /// Fill in permille, when a node reports it.
    pub fill_permille: Option<u32>,
    /// Burn-in progress in permille, when the node's burn-in reports it.
    pub burnin_permille: Option<u32>,
}

/// A map (the published epoch, or the draft's).
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct MapBody {
    /// The cluster and the epoch.
    pub cluster: String,
    pub epoch: u64,
    /// The storage classes, `standard` first.
    pub classes: Vec<ClassBody>,
    /// The tree: datacenters, servers, disks.
    pub dcs: Vec<DcBody>,
    pub servers: Vec<ServerBody>,
    pub disks: Vec<DiskBody>,
}

impl MapBody {
    /// How the pieces of a chunk are spread: the rule of the class `standard`.
    pub fn rule(&self) -> RuleBody {
        self.classes
            .first()
            .map(|c| c.rule.clone())
            .unwrap_or_default()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct RefusedBody {
    /// A disk admission refused: its server, tag, device, model and why.
    pub server: u32,
    pub tag: String,
    pub dev: String,
    pub model: String,
    pub why: String,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct PendingBody {
    /// A server waiting for its first report: id, name, datacenter, when added.
    pub id: u32,
    pub name: String,
    pub dc: u32,
    pub added_at: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct DraftBody {
    /// The epoch the draft builds on.
    pub base_epoch: u64,
    /// The draft's map: the tree shows it over the published one.
    pub map: MapBody,
    /// Waiting servers and refused disks.
    pub pending: Vec<PendingBody>,
    pub refused: Vec<RefusedBody>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Summary {
    /// One server of the draft with its disks counted by state.
    pub id: u32,
    pub name: String,
    pub dc: String,
    pub disks: usize,
    pub in_disks: usize,
    pub burn_in: usize,
    pub draining: usize,
    pub capacity_gb: u64,
    pub pending: bool,
}

/// `map show`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct MapDoc {
    /// The cluster.
    pub cluster: String,
    /// The published epoch, its hash and the map-key generation that signed it.
    pub published: Option<MapBody>,
    pub published_hash: Option<String>,
    pub key_gen: Option<u32>,
    /// The draft on the operator's machine and what it changes.
    pub draft: Option<DraftBody>,
    pub changes: Vec<String>,
    /// Per server: disks by state, capacity, waiting.
    pub servers: Vec<Summary>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct SurvivalBody {
    /// What the layout survives, and the groups placed under a loosened rule.
    pub survives_disk: bool,
    pub survives_server: bool,
    pub survives_dc: bool,
    pub relaxed_groups: u32,
    /// Datacenters and servers that take shards.
    pub datacenters: usize,
    pub servers: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct MovesBody {
    /// Shard positions that move, the fewest possible, the groups touched.
    pub moved: u32,
    pub optimum: u32,
    pub groups_touched: u32,
    /// What the new layout survives.
    pub survival: SurvivalBody,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct GateBody {
    /// A disk that may not become in, its server, and why.
    pub disk: u32,
    pub server: u32,
    pub why: String,
}

/// `map plan`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct PlanDoc {
    /// The cluster, the published epoch, the draft's, its rule and what it changes.
    pub cluster: String,
    pub from_epoch: u64,
    pub to_epoch: u64,
    pub rule: String,
    pub changes: Vec<String>,
    /// The moves and survival; none when it cannot be placed (then `error`).
    pub plan: Option<MovesBody>,
    pub error: Option<String>,
    /// The burn-in gate's refusals.
    pub gate: Vec<GateBody>,
    /// What the moves copy, at what speed, and how long it takes.
    pub bytes_to_move: u64,
    pub link_bytes_per_sec: u64,
    pub seconds: u64,
    /// Disks refused at confirm.
    pub refused_disks: Vec<RefusedBody>,
    /// Ready to apply, and why not.
    pub ok: bool,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct NodeEpoch {
    /// A node and the epoch its heartbeat names.
    pub node_id: i64,
    pub name: String,
    pub epoch: Option<u64>,
}

/// `map progress`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct ProgressDoc {
    /// The newest epoch and how many nodes hold it.
    pub cluster: String,
    pub epoch: Option<u64>,
    pub current: usize,
    /// Every node's epoch.
    pub nodes: Vec<NodeEpoch>,
    /// Shard moves left, once the nodes report them.
    pub moves_left: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct CheckRow {
    /// One row of the configuration check: its id, level, what was found, what it means, the fix.
    pub id: String,
    /// green | amber | red.
    pub level: String,
    pub title: String,
    pub detail: String,
    pub fix: String,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct InvDiskBody {
    /// A reported disk: tag, device, model, size, role (data, ssd, boot).
    pub tag: String,
    pub dev: String,
    pub model: String,
    pub size_bytes: u64,
    pub role: String,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct InventoryBody {
    /// The node's release, its disks, its RAM.
    pub release: String,
    pub disks: Vec<InvDiskBody>,
    pub ram_bytes: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct ConfirmedBody {
    /// `[disk id, tag, weight_milli]` each.
    pub added: Vec<Value>,
    /// Disks admission refused, and the ones already in the draft.
    pub refused: Vec<RefusedBody>,
    pub known: Vec<String>,
}

/// `server status` and `server confirm`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct ServerDoc {
    /// The server and its name.
    pub server: u32,
    pub name: String,
    /// No report yet: the wizard waits.
    pub waiting: bool,
    /// When it reported, what, and its configuration check.
    pub reported_at: Option<i64>,
    pub inventory: Option<InventoryBody>,
    pub check: Vec<CheckRow>,
    pub worst: Option<String>,
    /// What `server confirm` did.
    pub confirmed: Option<ConfirmedBody>,
}

/// A burn-in as `disk life` shows it.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct BurnInBody {
    pub run_id: String,
    /// prepare | short-test | write | read | long-test | compare | done.
    pub phase: String,
    /// The whole run's progress, permille.
    pub permille: u32,
    pub eta_secs: Option<i64>,
    /// passed | failed | aborted, once it ended.
    pub result: Option<String>,
    pub reason: String,
    pub write_mbps: Option<u32>,
    pub read_mbps: Option<u32>,
}

/// The SMART counters `disk life` shows.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct SmartBody {
    pub passed: Option<bool>,
    pub reallocated: Option<u64>,
    pub pending: Option<u64>,
    pub uncorrectable: Option<u64>,
    pub offline_uncorrectable: Option<u64>,
    pub temp_c: Option<i64>,
    pub power_on_hours: Option<u64>,
    pub last_self_test: Option<String>,
}

/// One data disk as its node sees it.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct LifeRowBody {
    pub node: String,
    pub node_id: u64,
    pub label: String,
    /// The bay (`Slot 03`).
    pub slot: String,
    pub tag: String,
    /// Empty without the inventory key.
    pub serial: String,
    pub model: String,
    pub map_disk: Option<u32>,
    pub map_state: Option<String>,
    /// untested | burn-in | burn-in-failed | ready | serving | suspect | drain-advised |
    /// draining | drained | out | safe-to-remove (unknown: a row that did not verify).
    pub lifecycle: String,
    pub burnin: Option<BurnInBody>,
    pub smart: Option<SmartBody>,
    /// ok | suspect | drain | out-now.
    pub level: Option<String>,
    pub reasons: Vec<String>,
    pub weight_milli: Option<u32>,
    pub hot: bool,
    /// What a drain must still move.
    pub live_bytes: Option<u64>,
    pub safe_to_remove: Option<String>,
    /// The next commands.
    pub advice: Vec<String>,
    pub updated_at: i64,
    pub stale: bool,
    /// Why the row is not trusted (its signature did not verify).
    pub unverified: Option<String>,
}

/// `disk life`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct LifeDoc {
    pub disks: Vec<LifeRowBody>,
    pub safe_to_remove: Vec<String>,
}

/// The page's documents.
#[derive(Debug, Clone, PartialEq)]
pub enum ServersBody {
    Map(MapDoc),
    Plan(PlanDoc),
    Progress(ProgressDoc),
    Server(ServerDoc),
    Life(LifeDoc),
}

/// The commands this page reads.
#[must_use]
pub fn handles(command: &str) -> bool {
    matches!(
        command,
        "map show" | "map plan" | "map progress" | "server status" | "server confirm" | "disk life"
    )
}

/// A document of one of [`handles`]' commands.
///
/// # Errors
/// A document that does not read as its command's.
pub fn read_body(command: &str, v: Value) -> Result<ServersBody, String> {
    let e = |e: serde_json::Error| e.to_string();
    Ok(match command {
        "map show" => ServersBody::Map(serde_json::from_value(v).map_err(e)?),
        "map plan" => ServersBody::Plan(serde_json::from_value(v).map_err(e)?),
        "map progress" => ServersBody::Progress(serde_json::from_value(v).map_err(e)?),
        "disk life" => ServersBody::Life(serde_json::from_value(v).map_err(e)?),
        _ => ServersBody::Server(serde_json::from_value(v).map_err(e)?),
    })
}

// ==== the fetches and what the buttons run ====

/// The slot keys of this page (the Map sub-page's are the editor's, [`crate::mapedit`]).
pub const SERVER_KEY: &str = "server-status";
/// Where the run of `server add` is kept (its boot instructions, the new server's id).
pub const ADDED_KEY: &str = "server-added";
/// Where the answer of `server confirm` is kept.
pub const CONFIRMED_KEY: &str = "server-confirmed";

/// The wizard's steps: keys of the resources.
pub const STEPS: [&str; 4] = [
    "azctl-servers-step-details",
    "azctl-servers-step-costs",
    "azctl-servers-step-register",
    "azctl-servers-step-check",
];

/// What the page fetches: the map editor's view and a look at the moves, the disks' life (the
/// editor's tiles show their bays, fill and tests too), the hardware profiles; the wizard's
/// server once named.
#[must_use]
pub fn fetches(f: &Filters) -> Vec<Fetch> {
    let mut v = crate::mapedit::fetches();
    v.extend([
        Fetch::new(LIFE_KEY, &["disk", "life"]),
        // the wizard's hardware profiles (the Images page shows the same list)
        Fetch::new(PROFILES_KEY, &["profile", "list"]),
    ]);
    // Disks: every disk beside their life (the Disks page's list shows here)
    if f.servers_tab == place::SERVERS_DISKS {
        v.push(Fetch::new("disks", &["disks"]));
    }
    let id = f.servers_server.trim();
    if !id.is_empty() {
        v.push(Fetch::new(SERVER_KEY, &["server", "status", id]));
    }
    // the wizard's Register step makes the new server's boot media (crate::golive_boot)
    if f.servers_tab == place::SERVERS_ADD {
        v.extend(crate::golive::boot_fetches());
    }
    v
}

fn push_opt(args: &mut Vec<String>, flag: &str, value: &str) {
    let v = value.trim();
    if !v.is_empty() {
        args.push(flag.to_string());
        args.push(v.to_string());
    }
}

/// Where the answer of `profile list` is kept (the Images page's slot too).
pub const PROFILES_KEY: &str = "profiles";

/// The hardware profiles the wizard offers as (slug, words): first the prompt with no value,
/// then every profile not retired, a draft one marked. Before the list came: the prompt only.
#[must_use]
pub fn profile_choices(doc: Option<&crate::model::ProfilesDoc>) -> Vec<(String, String)> {
    let mut v = vec![(String::new(), t("azctl-servers-profile-choose"))];
    for p in doc.into_iter().flat_map(|d| &d.profiles) {
        if p.retired_at.is_some() {
            continue;
        }
        let words = if p.draft {
            t_args("azctl-servers-profile-draft", &[("profile", Arg::from(&p.slug))])
        } else {
            p.slug.clone()
        };
        v.push((p.slug.clone(), words));
    }
    v
}

/// `server add` from the wizard's fields (details and costs).
///
/// # Errors
/// A missing name, datacenter or hardware profile, or a public address that is not one.
pub fn add_request(f: &Forms) -> Result<ActionRequest, String> {
    let name = f.get(Field::SrvName).trim();
    let dc = f.get(Field::SrvDc).trim();
    let profile = f.get(Field::SrvProfile).trim();
    if name.is_empty() {
        return Err(t("azctl-servers-err-name"));
    }
    if dc.is_empty() {
        return Err(t("azctl-servers-err-dc"));
    }
    if profile.is_empty() {
        return Err(t("azctl-servers-err-profile"));
    }
    let mut args = vec![
        "server".to_string(),
        "add".into(),
        "--name".into(),
        name.to_string(),
        "--dc".into(),
        dc.to_string(),
        "--profile".into(),
        profile.to_string(),
    ];
    for (flag, field) in [
        ("--metro", Field::SrvMetro),
        ("--provider", Field::SrvProvider),
        ("--provider-ref", Field::SrvProviderRef),
        ("--ipmi-addr", Field::SrvIpmiAddr),
        ("--ipmi-user", Field::SrvIpmiUser),
        ("--link-gbit", Field::SrvLinkGbit),
        ("--notes", Field::SrvNotes),
        ("--boot", Field::SrvBoot),
        ("--replace", Field::SrvReplace),
        ("--price", Field::CostPrice),
        ("--currency", Field::CostCurrency),
        ("--purchase-date", Field::CostDate),
        ("--invoice", Field::CostInvoice),
        ("--supplier", Field::CostSupplier),
        ("--rent", Field::CostRent),
        ("--contract-terms", Field::CostTerms),
        ("--depreciation", Field::CostDepreciation),
        ("--life-months", Field::CostLife),
        ("--vat", Field::CostVat),
    ] {
        push_opt(&mut args, flag, f.get(field));
    }
    for (flag, field) in [
        ("--public-ip", Field::SrvPublicIp),
        ("--private-ip", Field::SrvPrivateIp),
    ] {
        for a in f
            .get(field)
            .split([',', ' '])
            .map(str::trim)
            .filter(|a| !a.is_empty())
        {
            if a.parse::<std::net::IpAddr>().is_err() {
                return Err(t_args("azctl-servers-err-ip", &[("address", Arg::from(a))]));
            }
            args.push(flag.to_string());
            args.push(a.to_string());
        }
    }
    Ok(ActionRequest {
        kind: ActionKind::ServerAdd,
        args,
    })
}

/// The variable `server add` reads the IPMI password from (azctl stores it in the secrets repo
/// with the server's IPMI user).
pub const IPMI_PASSWORD_VAR: &str = "AZLIN_IPMI_PASSWORD";

/// The variables the plan and the run of `server add` get: the IPMI password typed in the
/// wizard, if any. A variable of the run, never an argument: AzCtl prints its jobs' arguments
/// (`AZCTL_RUN`), and a password must never be in them.
#[must_use]
pub fn add_vars(f: &Forms) -> Vec<(String, String)> {
    let password = f.get(Field::SrvIpmiPassword).trim();
    if password.is_empty() {
        return Vec::new();
    }
    vec![(IPMI_PASSWORD_VAR.to_string(), password.to_string())]
}

/// A disk's next step from what its row says, as a planned map change: a suspect disk gets the
/// weight the rules give it, a disk the rules want drained (or one in the map that this node
/// never burned in) drains, a drained one goes out. azctl's advice names the same as commands
/// to type; the row offers them as a button. `None`: no map change is next (Burn in, Replace and
/// the map's own plan have their buttons).
#[must_use]
pub fn disk_next(r: &LifeRowBody) -> Option<ActionRequest> {
    let disk = r.map_disk?.to_string();
    let in_map = matches!(r.map_state.as_deref(), Some("in" | "draining"));
    let args = |words: &[&str]| words.iter().map(|w| (*w).to_string()).collect::<Vec<String>>();
    match r.lifecycle.as_str() {
        "suspect" => {
            let weight = r.weight_milli?.to_string();
            Some(ActionRequest {
                kind: ActionKind::DiskWeight,
                args: args(&["disk", "weight", &disk, &weight]),
            })
        }
        "drain-advised" => Some(ActionRequest {
            kind: ActionKind::DiskState,
            args: args(&["disk", "state", &disk, "draining"]),
        }),
        "untested" if in_map => Some(ActionRequest {
            kind: ActionKind::DiskState,
            args: args(&["disk", "state", &disk, "draining"]),
        }),
        "drained" => Some(ActionRequest {
            kind: ActionKind::DiskState,
            args: args(&["disk", "state", &disk, "out"]),
        }),
        _ => None,
    }
}

/// The words of a disk's next-step button.
fn disk_next_label(r: &ActionRequest) -> &'static str {
    match (r.kind, r.args.last().map(String::as_str)) {
        (ActionKind::DiskWeight, _) => "azctl-servers-lower-weight",
        (_, Some("out")) => "azctl-servers-take-out",
        _ => "azctl-servers-drain-disk",
    }
}

/// `server drain <id>`.
#[must_use]
pub fn drain_request(server: u32) -> ActionRequest {
    ActionRequest {
        kind: ActionKind::ServerDrain,
        args: vec!["server".into(), "drain".into(), server.to_string()],
    }
}

/// `server remove <id>`.
#[must_use]
pub fn remove_request(server: u32) -> ActionRequest {
    ActionRequest {
        kind: ActionKind::ServerRemove,
        args: vec!["server".into(), "remove".into(), server.to_string()],
    }
}

/// `disk replace <serial> [--dead]` from the Replace field (`--dead` when the serial ends with
/// ` dead`).
///
/// # Errors
/// No serial.
pub fn replace_request(f: &Forms) -> Result<ActionRequest, String> {
    let serial = f.get(Field::DiskSerial).trim();
    if serial.is_empty() {
        return Err(t("azctl-servers-err-replace-serial"));
    }
    let mut args = vec!["disk".to_string(), "replace".into(), serial.to_string()];
    if f.replace_dead {
        args.push("--dead".into());
    }
    Ok(ActionRequest {
        kind: ActionKind::DiskReplace,
        args,
    })
}

/// The slot of `disk life`.
pub const LIFE_KEY: &str = "disk-life";

/// `disk burnin <node> <disk> --confirm <typed>`: runs only with the disk's serial (or tag)
/// typed into the page's field.
///
/// # Errors
/// Nothing typed.
pub fn burnin_request(node: &str, disk: &str, typed: &str) -> Result<ActionRequest, String> {
    let typed = typed.trim();
    if typed.is_empty() {
        return Err(t_args(
            "azctl-servers-err-burnin-serial",
            &[("disk", Arg::from(disk)), ("node", Arg::from(node))],
        ));
    }
    Ok(ActionRequest {
        kind: ActionKind::DiskBurnin,
        args: vec![
            "disk".into(),
            "burnin".into(),
            node.to_string(),
            disk.to_string(),
            "--confirm".into(),
            typed.to_string(),
        ],
    })
}

/// `disk burnin-abort <node> <disk>`.
#[must_use]
pub fn burnin_abort_request(node: &str, disk: &str) -> ActionRequest {
    ActionRequest {
        kind: ActionKind::DiskBurninAbort,
        args: vec![
            "disk".into(),
            "burnin-abort".into(),
            node.to_string(),
            disk.to_string(),
        ],
    }
}

/// The burn-in progress (permille) of the disk with `tag`, from its node's view.
#[must_use]
pub fn burnin_progress(life: Option<&LifeDoc>, tag: &str) -> Option<u32> {
    life?
        .disks
        .iter()
        .find(|r| r.tag == tag && r.unverified.is_none())?
        .burnin
        .as_ref()
        .filter(|b| b.result.is_none())
        .map(|b| b.permille)
}

/// `map apply`.
#[must_use]
pub fn apply_request() -> ActionRequest {
    ActionRequest {
        kind: ActionKind::MapApply,
        args: vec!["map".into(), "apply".into()],
    }
}

/// `server confirm <id>` (it only edits the draft; `map apply` publishes).
#[must_use]
pub fn confirm_args(server: &str) -> Vec<String> {
    vec!["server".into(), "confirm".into(), server.trim().to_string()]
}

/// The new server's id and its boot instructions from a `server add` run.
#[must_use]
pub fn added(result: &Value) -> Option<(String, String)> {
    let id = result.get("server")?.as_u64()?.to_string();
    let boot = result
        .get("boot")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    Some((id, boot))
}

/// A check row's tone by its level (`green`, `amber`, `red`).
pub(crate) fn level_tone(level: &str) -> Tone {
    match level {
        "green" => Tone::Ok,
        "amber" => Tone::Warn,
        "red" => Tone::Bad,
        _ => Tone::Muted,
    }
}

// ==== the view ====

/// The element ids of this page (the E2E scripts find them).
pub mod id {
    pub const WIZARD: &str = "servers-wizard";
    pub const STEPS: &str = "servers-steps";
    pub const REGISTER: &str = "servers-register";
    pub const WATCH: &str = "servers-watch";
    pub const CONFIRM: &str = "servers-confirm";
    pub const CHECK: &str = "servers-check";
    pub const REPLACE: &str = "servers-replace";
    /// The disks' life card, its table, the list of disks to pull, the burn-in field.
    pub const LIFE: &str = "servers-life";
    pub const LIFE_TABLE: &str = "servers-life-table";
    pub const PULL: &str = "servers-pull";
    pub const BURNIN_CONFIRM: &str = "servers-burnin-confirm";
}

/// `17.5 %` as the language writes it.
fn permille_text(p: u32) -> String {
    decimal(&format!("{}.{}", p / 10, p % 10))
}

/// Check rows as a table: the level, what was found and what it means, the fix. The Health page
/// shows `azctl check`'s rows the same way.
pub(crate) fn check_rows(body: &mut Dom, rows: &[CheckRow], table_id: &str, app: &RefAny) {
    let table_rows = rows
        .iter()
        .map(|r| Row {
            label: format!("{} {}", r.level, r.title),
            cells: vec![
                badge(crate::plain::check_level(&r.level), level_tone(&r.level)),
                vcol(
                    "min-width: 0px;",
                    vec![text(r.title.clone()), quiet(r.detail.clone())],
                ),
                text(r.fix.clone()),
            ],
            pick: None,
            picked: false,
            values: Vec::new(),
            menu: Vec::new(),
        })
        .collect();
    body.add_child(table(
        table_id,
        &[("", 10.0), ("azctl-servers-col-found", 55.0), ("azctl-servers-col-fix", 35.0)],
        table_rows,
        app,
    ));
}

/// The ways a new server starts the system image (`server add --boot`; the first is azctl's
/// default), with their words.
fn boot_choices() -> Vec<(String, String)> {
    vec![
        ("virtual-media".to_string(), t("azctl-servers-boot-virtual-media")),
        ("rescue".to_string(), t("azctl-servers-boot-rescue")),
    ]
}

/// How a server's price is written off (`--depreciation`; the first is azctl's default).
fn depreciation_choices() -> Vec<(String, String)> {
    vec![
        ("none".to_string(), t("azctl-servers-depreciation-none")),
        ("straight-line".to_string(), t("azctl-servers-depreciation-straight-line")),
        ("immediate".to_string(), t("azctl-servers-depreciation-immediate")),
    ]
}

/// The VAT on a server's invoice (`--vat`, German VAT law; the first is azctl's default).
fn vat_choices() -> Vec<(String, String)> {
    vec![
        ("reverse-charge".to_string(), t("azctl-servers-vat-reverse-charge")),
        ("domestic-19".to_string(), t("azctl-servers-vat-domestic-19")),
        ("domestic-7".to_string(), t("azctl-servers-vat-domestic-7")),
        ("none".to_string(), t("azctl-servers-vat-none")),
    ]
}

/// The Add-server wizard: the details, the costs, Register with the boot instructions, the
/// report with its check and the disks' confirm into burn-in.
fn wizard_card(col: &mut Dom, s: &AzCtl, app: &RefAny) {
    let step = s.filters.servers_step.min(STEPS.len() - 1);
    let mut body = vcol("min-width: 0px;", Vec::new());
    body.add_child(segmented(&STEPS, step, id::STEPS, app, Seg::ServersStep));
    let f =
        |label: &str, fl: Field, stem: &str, ph: &str| field(label, fl, s, app, stem, ph, 220.0);
    match step {
        0 => {
            body.add_child(form_row(vec![
                f("azctl-servers-name", Field::SrvName, "srv-name", "s2"),
                f("azctl-servers-dc", Field::SrvDc, "srv-dc", "dc1"),
                f("azctl-servers-metro", Field::SrvMetro, "srv-metro", "fra"),
            ]));
            let profiles = match s.doc(PROFILES_KEY).map(|d| &d.body) {
                Some(Body::Profiles(p)) => Some(p),
                _ => None,
            };
            body.add_child(form_row(vec![tip(
                crate::ui::pick(
                    "azctl-servers-profile",
                    Field::SrvProfile,
                    &profile_choices(profiles),
                    s,
                    app,
                    "srv-profile",
                    280.0,
                ),
                "azctl-servers-profile-tip",
            )]));
            body.add_child(form_row(vec![
                f("azctl-servers-provider", Field::SrvProvider, "srv-provider", "azctl-servers-provider-hint"),
                f("azctl-servers-provider-ref", Field::SrvProviderRef, "srv-provider-ref", ""),
                f("azctl-servers-link", Field::SrvLinkGbit, "srv-link", "10"),
            ]));
            body.add_child(form_row(vec![
                f("azctl-servers-public-ip", Field::SrvPublicIp, "srv-public-ip", "198.51.100.4"),
                f("azctl-servers-private-ip", Field::SrvPrivateIp, "srv-private-ip", "10.0.0.4"),
                crate::ui::pick("azctl-servers-boot", Field::SrvBoot, &boot_choices(), s, app, "srv-boot", 220.0),
            ]));
            body.add_child(form_row(vec![
                f("azctl-servers-ipmi-addr", Field::SrvIpmiAddr, "srv-ipmi-addr", "10.1.2.4"),
                f("azctl-servers-ipmi-user", Field::SrvIpmiUser, "srv-ipmi-user", "root"),
                f("azctl-servers-ipmi-password", Field::SrvIpmiPassword, "srv-ipmi-password", ""),
                f("azctl-servers-notes", Field::SrvNotes, "srv-notes", ""),
            ]));
            body.add_child(crate::ui::hrow(
                "gap: 4px;",
                vec![quiet(tr("azctl-servers-ipmi-note")), info("azctl-servers-ipmi-tip")],
            ));
            // a server taking a lost one's place (or the restore drill's stand-in) keeps its name
            body.add_child(form_row(vec![
                f("azctl-servers-takes-place", Field::SrvReplace, "srv-replace", "azctl-servers-takes-place-hint"),
                info("azctl-servers-takes-place-tip"),
            ]));
        }
        1 => {
            body.add_child(form_row(vec![
                f("azctl-servers-price", Field::CostPrice, "cost-price", "2499.00"),
                f("azctl-servers-currency", Field::CostCurrency, "cost-currency", "EUR"),
                f("azctl-servers-date", Field::CostDate, "cost-date", "2026-10-15"),
            ]));
            body.add_child(form_row(vec![
                f("azctl-servers-invoice", Field::CostInvoice, "cost-invoice", "INV-2026-0042"),
                f("azctl-servers-supplier", Field::CostSupplier, "cost-supplier", "azctl-servers-supplier-hint"),
                f("azctl-servers-rent", Field::CostRent, "cost-rent", "514.00"),
            ]));
            body.add_child(form_row(vec![
                f("azctl-servers-terms", Field::CostTerms, "cost-terms", "azctl-servers-terms-hint"),
                crate::ui::pick(
                    "azctl-servers-depreciation",
                    Field::CostDepreciation,
                    &depreciation_choices(),
                    s,
                    app,
                    "cost-depreciation",
                    220.0,
                ),
                f("azctl-servers-useful-life", Field::CostLife, "cost-life", "36"),
            ]));
            body.add_child(form_row(vec![crate::ui::pick(
                "azctl-servers-vat",
                Field::CostVat,
                &vat_choices(),
                s,
                app,
                "cost-vat",
                220.0,
            )]));
            body.add_child(crate::ui::hrow(
                "gap: 4px;",
                vec![quiet(tr("azctl-servers-costs-note")), info("azctl-servers-costs-tip")],
            ));
        }
        2 => {
            body.add_child(form_row(vec![primary("azctl-servers-register", id::REGISTER, app, Act::PlanServerAdd)]));
            if let Some(Body::Action(a)) = s.doc(ADDED_KEY).map(|d| &d.body) {
                if let Some((sid, _)) = added(&a.result) {
                    body.add_child(para(
                        t_args("azctl-servers-registered", &[("server", Arg::from(sid))]),
                        look::FIELD_LABEL,
                    ));
                    // its boot media, saved from here: no instructions for a terminal
                    crate::golive_boot::after_register(&mut body, s, app, s.forms.get(Field::SrvName).trim());
                }
            }
        }
        _ => {
            body.add_child(form_row(vec![
                f("azctl-servers-id", Field::SrvWatchId, "srv-watch-id", "4"),
                button("azctl-servers-watch", id::WATCH, app, Act::ServerWatch(String::new())),
            ]));
            match s.doc(SERVER_KEY).map(|d| &d.body) {
                Some(Body::Servers(b)) => {
                    if let ServersBody::Server(d) = &**b {
                        if d.waiting {
                            body.add_child(badge(
                                t_args(
                                    "azctl-servers-waiting-for",
                                    &[("name", Arg::from(&d.name)), ("server", Arg::from(d.server))],
                                ),
                                Tone::Warn,
                            ));
                        } else {
                            let n = d
                                .inventory
                                .as_ref()
                                .map(|i| i.disks.iter().filter(|x| x.role == "data").count())
                                .unwrap_or(0);
                            body.add_child(badge(
                                t_args(
                                    "azctl-servers-reported",
                                    &[("name", Arg::from(&d.name)), ("n", Arg::from(n))],
                                ),
                                Tone::Ok,
                            ));
                            check_rows(&mut body, &d.check, id::CHECK, app);
                            body.add_child(form_row(vec![primary(
                                "azctl-servers-confirm",
                                id::CONFIRM,
                                app,
                                Act::ServerConfirm(d.server.to_string()),
                            )]));
                        }
                    }
                }
                _ => body.add_child(quiet(tr("azctl-servers-id-note"))),
            }
            if let Some(Body::Servers(b)) = s.doc(CONFIRMED_KEY).map(|d| &d.body) {
                if let ServersBody::Server(d) = &**b {
                    if let Some(c) = &d.confirmed {
                        body.add_child(badge(
                            t_args(
                                "azctl-servers-confirmed",
                                &[
                                    ("added", Arg::from(c.added.len())),
                                    ("refused", Arg::from(c.refused.len())),
                                ],
                            ),
                            Tone::Ok,
                        ));
                        for r in &c.refused {
                            body.add_child(quiet(t_args(
                                "azctl-servers-refused",
                                &[
                                    ("dev", Arg::from(&r.dev)),
                                    ("model", Arg::from(&r.model)),
                                    ("why", Arg::from(&r.why)),
                                ],
                            )));
                        }
                    }
                }
            }
        }
    }
    col.add_child(
        card_help("azctl-servers-add", "azctl-servers-add-tip", Vec::new(), body)
            .with_id(ids::id(id::WIZARD)),
    );
}

pub(crate) fn life_tone(lifecycle: &str) -> Tone {
    match lifecycle {
        "serving" | "ready" => Tone::Ok,
        "burn-in" | "untested" | "draining" | "drained" | "out" | "suspect" => Tone::Warn,
        "burn-in-failed" | "drain-advised" | "safe-to-remove" | "unknown" => Tone::Bad,
        _ => Tone::Muted,
    }
}

/// A burn-in in words: its share and phase while it runs, its result once it ended.
pub(crate) fn burnin_text(b: &BurnInBody) -> String {
    match &b.result {
        None => {
            let mut words = t_args(
                "azctl-servers-burnin-phase",
                &[
                    ("percent", Arg::from(permille_text(b.permille))),
                    ("phase", Arg::from(crate::plain::burnin_phase(&b.phase))),
                ],
            );
            if let Some(s) = b.eta_secs {
                words.push_str(&t_args(
                    "azctl-servers-burnin-left",
                    &[("hours", Arg::from((s + 1800) / 3600))],
                ));
            }
            words
        }
        Some(r) if b.reason.is_empty() => crate::plain::burnin_result(r),
        Some(r) => format!("{}: {}", crate::plain::burnin_result(r), b.reason),
    }
}

/// A disk's SMART counters in words: the replaced, waiting and unreadable sectors, its
/// temperature and hours in use, and the verdict when it failed.
fn smart_text(m: &SmartBody) -> String {
    let n = |v: Option<u64>| Arg::from(v.map_or_else(|| "-".to_string(), |v| v.to_string()));
    let mut t = t_args(
        "azctl-servers-smart-counters",
        &[
            ("reallocated", n(m.reallocated)),
            ("pending", n(m.pending)),
            ("uncorrectable", n(m.uncorrectable)),
            ("offline", n(m.offline_uncorrectable)),
        ],
    );
    if let Some(c) = m.temp_c {
        t.push_str(", ");
        t.push_str(&t_args("azctl-servers-smart-temp", &[("c", Arg::from(c.to_string()))]));
    }
    if let Some(h) = m.power_on_hours {
        t.push_str(", ");
        t.push_str(&t_args("azctl-servers-smart-hours", &[("h", Arg::from(h.to_string()))]));
    }
    if m.passed == Some(false) {
        t.push_str(", ");
        t.push_str(&crate::l10n::t("azctl-servers-smart-failed"));
    }
    t
}

fn life_row(r: &LifeRowBody, app: &RefAny) -> Row {
    if let Some(why) = &r.unverified {
        return Row {
            label: t_args("azctl-servers-not-trusted-name", &[("node", Arg::from(&r.node))]),
            cells: vec![
                text(r.node.clone()),
                text("-".to_string()),
                badge(tr("azctl-servers-not-trusted"), Tone::Bad),
                quiet(why.clone()),
                text(String::new()),
                text(String::new()),
                text(String::new()),
            ],
            pick: None,
            picked: false,
            values: Vec::new(),
            menu: Vec::new(),
        };
    }
    let who = if r.serial.is_empty() {
        r.tag.clone()
    } else {
        r.serial.clone()
    };
    let in_use = matches!(r.map_state.as_deref(), Some("in" | "draining"));
    let stem = format!("disk-{}-{}", r.node, r.label);
    let next = match r.lifecycle.as_str() {
        "burn-in" => button(
            "azctl-servers-stop",
            &format!("{stem}-stop"),
            app,
            Act::PlanDiskBurninAbort {
                node: r.node.clone(),
                disk: r.label.clone(),
            },
        ),
        "untested" | "burn-in-failed" | "ready" if !in_use => button(
            "azctl-servers-burn-in",
            &format!("{stem}-burnin"),
            app,
            Act::PlanDiskBurnin {
                node: r.node.clone(),
                disk: r.label.clone(),
            },
        ),
        // the next map change as a button; else azctl's advice in words (its commands are
        // stripped when the document is read: "pull the disk from Slot 07" stays)
        _ => match disk_next(r) {
            Some(request) => button(
                disk_next_label(&request),
                &format!("{stem}-next"),
                app,
                Act::PlanRequest(request),
            ),
            None => quiet(r.advice.first().cloned().unwrap_or_default()),
        },
    };
    let mut health = vec![text(
        r.level
            .as_deref()
            .map_or_else(|| t("azctl-servers-not-read"), crate::plain::disk_health),
    )];
    if !r.reasons.is_empty() {
        health.push(quiet(r.reasons.join("; ")));
    }
    if r.hot {
        health.push(badge(tr("azctl-servers-hot"), Tone::Warn));
    }
    if let (Some(b), Some("draining" | "drained" | "out")) = (r.live_bytes, r.map_state.as_deref())
    {
        health.push(quiet(t_args(
            "azctl-servers-left-to-move",
            &[("gb", Arg::from(count(b / 1_000_000_000)))],
        )));
    }
    let mut smart = vec![text(
        r.smart
            .as_ref()
            .map(smart_text)
            .unwrap_or_else(|| "-".into()),
    )];
    if let Some(t) = r.smart.as_ref().and_then(|m| m.last_self_test.clone()) {
        smart.push(quiet(t_args("azctl-servers-self-test", &[("when", Arg::from(t))])));
    }
    let mut state = vec![badge(crate::plain::lifecycle(&r.lifecycle), life_tone(&r.lifecycle))];
    if r.stale {
        state.push(badge(tr("azctl-servers-stale"), Tone::Warn));
    }
    if let Some(p) = &r.safe_to_remove {
        state.push(quiet(p.clone()));
    }
    Row {
        label: format!("{} {} {}", r.node, r.label, r.lifecycle),
        cells: vec![
            vcol(
                "min-width: 0px;",
                vec![
                    text(format!("{} {}", r.node, r.label)),
                    quiet(if r.slot.is_empty() {
                        t("azctl-servers-bay-unknown")
                    } else {
                        r.slot.clone()
                    }),
                ],
            ),
            text(who),
            vcol("min-width: 0px;", state),
            text(r.burnin.as_ref().map(burnin_text).unwrap_or_default()),
            vcol("min-width: 0px;", smart),
            vcol("min-width: 0px;", health),
            next,
        ],
        pick: None,
        picked: false,
        values: Vec::new(),
        menu: Vec::new(),
    }
}

/// The disks' life on every node: burn-in, SMART, health, what to pull; Burn in with the
/// serial typed, Replace.
fn life_card(col: &mut Dom, s: &AzCtl, d: &LifeDoc, app: &RefAny) {
    let mut body = vcol("min-width: 0px;", Vec::new());
    let head = vec![if d.safe_to_remove.is_empty() {
        badge(tr("azctl-servers-nothing-to-pull"), Tone::Muted)
    } else {
        badge(
            t_args("azctl-servers-to-pull", &[("n", Arg::from(d.safe_to_remove.len()))]),
            Tone::Bad,
        )
    }];
    let mut pull = vcol("min-width: 0px;", Vec::new());
    for line in &d.safe_to_remove {
        pull.add_child(badge(line.clone(), Tone::Bad));
    }
    body.add_child(pull.with_id(ids::id(id::PULL)));
    let rows = d.disks.iter().map(|r| life_row(r, app)).collect();
    body.add_child(table(
        id::LIFE_TABLE,
        &[
            ("azctl-servers-col-disk", 16.0),
            ("azctl-servers-col-serial", 13.0),
            ("azctl-servers-col-state", 15.0),
            ("azctl-servers-col-burnin", 15.0),
            ("azctl-servers-col-smart", 17.0),
            ("azctl-servers-col-health", 14.0),
            ("azctl-servers-col-next", 10.0),
        ],
        rows,
        app,
    ));
    body.add_child(form_row(vec![
        field(
            "azctl-servers-burnin-serial",
            Field::BurninConfirm,
            s,
            app,
            id::BURNIN_CONFIRM,
            "ZL2ABC14",
            220.0,
        ),
        info("azctl-servers-burnin-serial-tip"),
    ]));
    body.add_child(form_row(vec![
        field(
            "azctl-servers-replace-serial",
            Field::DiskSerial,
            s,
            app,
            "servers-replace-serial",
            "ZL2ABC05",
            220.0,
        ),
        tip(
            crate::ui::toggle(
                "azctl-servers-replace-dead",
                s.forms.replace_dead,
                "servers-replace-dead",
                app,
                crate::forms::Toggle::ReplaceDead,
            ),
            "azctl-servers-replace-dead-tip",
        ),
        button("azctl-servers-replace", id::REPLACE, app, Act::PlanDiskReplace),
    ]));
    col.add_child(
        card_help("azctl-servers-life", "azctl-servers-life-tip", head, body)
            .with_id(ids::id(id::LIFE)),
    );
}

/// The `map show` document in slot `key`, when it arrived.
pub(crate) fn map_doc_at<'a>(s: &'a AzCtl, key: &str) -> Option<&'a MapDoc> {
    match s.doc(key).map(|d| &d.body) {
        Some(Body::Servers(b)) => match &**b {
            ServersBody::Map(d) => Some(d),
            _ => None,
        },
        _ => None,
    }
}

/// The `disk life` document, when it arrived.
pub(crate) fn life_doc(s: &AzCtl) -> Option<&LifeDoc> {
    match s.doc(LIFE_KEY).map(|d| &d.body) {
        Some(Body::Servers(b)) => match &**b {
            ServersBody::Life(d) => Some(d),
            _ => None,
        },
        _ => None,
    }
}

/// The Servers & disks page: its sub-page Map (the cluster-map editor, [`crate::mapedit`]),
/// Disks (the disks' life) or Add a server (the wizard).
pub fn view(s: &AzCtl, app: &RefAny) -> Dom {
    let mut col = vcol("min-width: 0px;", Vec::new());
    match s.filters.section(Page::Servers) {
        place::SERVERS_DISKS => {
            // every disk (the Disks page's list), then their tests, health and removals
            crate::view::disks_list(&mut col, s, app);
            if let Some(Body::Servers(b)) = slot(s, app, LIFE_KEY, "azctl-servers-life-slot", &mut col).map(|d| &d.body) {
                if let ServersBody::Life(d) = &**b {
                    life_card(&mut col, s, d, app);
                }
            } else {
                col.add_child(pending(s, LIFE_KEY, "azctl-servers-life-slot"));
            }
        }
        place::SERVERS_ADD => wizard_card(&mut col, s, app),
        _ => crate::mapedit::view(s, app, &mut col),
    }
    col
}

#[cfg(test)]
#[path = "tests/servers_tests.rs"]
mod tests;
