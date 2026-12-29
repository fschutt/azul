//! The cluster-map editor's side of azctl (AzCtl's Servers & disks / Map): the map as a picture
//! of datacenters, servers and disks with what the unpublished changes do to each, what a layout
//! survives under each placement rule, the space before and after, the changes as typed lines
//! the window puts into words, what stands in the way of publishing, the editing steps with who
//! made them and their undo, and the preview before Apply.
//!
//! Everything but the `async` functions at the end is pure: the window renders their answers and
//! the tests drive them without Turso. The window never builds a sentence from azctl's own
//! English: every line here is data (ids, names, numbers, states) it words in its language.
//!
//! What a layout survives comes from the rule and how many disks take data on each server, the
//! way the placement finds its limits: the fewest loosening steps under which a chunk's pieces
//! find room, then the most pieces one server or one datacenter can hold under those limits.
//! Over its 16,384 placement groups the placement reaches that bound, so it is what losing a
//! server or a datacenter costs. The preview checks it against the real placement.

use std::collections::BTreeMap;

use azlin_proto::placement::gate::{self, GateRefusal, Stopped};
use azlin_proto::placement::map::{
    ClusterMap, DcId, Disk, DiskId, DiskState, Founding, Rule, ServerId, ServerState, MAX_RELAX,
    MAX_TEXT, MAX_WEIGHT_MILLI,
};
use azlin_proto::placement::names::{MapHash, RootId, NAME_BYTES};
use azlin_proto::placement::sign::map_hash;
use azlin_proto::placement::{DATA_SHARDS, PARITY_SHARDS};
use serde::{Deserialize, Serialize};

use azinit::util::now;

use super::control::Ctl;
use super::map::{self, same_content, Draft};
use super::out::{self, Action};
use super::rebalance::RebalanceDoc;

/// A gigabyte as the map counts disk sizes (10^9 bytes).
const GB: u64 = 1_000_000_000;

// ---- the chunk's shape ----------------------------------------------------------------------------

/// A chunk's shape: the data pieces that together read it back, and the spare pieces it may
/// lose. The storage protocol fixes it for every cluster, so the editor shows it and says it is
/// fixed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Shape {
    pub data: u8,
    pub spare: u8,
}

impl Shape {
    /// The shape the storage protocol writes every chunk in.
    pub const PROTOCOL: Shape = Shape {
        data: DATA_SHARDS as u8,
        spare: PARITY_SHARDS as u8,
    };

    /// The pieces of one chunk in all.
    pub fn pieces(self) -> u8 {
        self.data.saturating_add(self.spare)
    }
}

impl Default for Shape {
    fn default() -> Self {
        Shape::PROTOCOL
    }
}

// ---- the placement rule as a choice -----------------------------------------------------------------

/// A placement rule as the editor offers it: one of the named starting points, or the operator's
/// own limits. None of them is the one to use: each says what it survives on the map at hand.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", tag = "kind")]
pub enum RuleChoice {
    /// The pieces spread over one server's disks.
    OneServer,
    /// Three servers or more, at most 2 pieces of a chunk on each.
    ThreeServers,
    /// Three datacenters with one server each.
    ThreeDcsOneServer,
    /// Three datacenters with two servers each.
    ThreeDcsTwoServers,
    /// Three datacenters with three or more servers each.
    ThreeDcs,
    /// Four or more datacenters, three of them chosen for each chunk.
    ManyDcs,
    /// At most `per_server` pieces of a chunk on one server and `per_dc` in one datacenter.
    Custom { per_server: u8, per_dc: u8 },
}

impl RuleChoice {
    /// The named starting points, in the order the editor lists them.
    pub const PRESETS: [RuleChoice; 6] = [
        RuleChoice::OneServer,
        RuleChoice::ThreeServers,
        RuleChoice::ThreeDcsOneServer,
        RuleChoice::ThreeDcsTwoServers,
        RuleChoice::ThreeDcs,
        RuleChoice::ManyDcs,
    ];

    /// The choice `rule` is: a starting point it equals, else Custom with its limits.
    pub fn of(rule: Rule) -> RuleChoice {
        Self::PRESETS
            .into_iter()
            .find(|c| c.rule() == rule)
            .unwrap_or(RuleChoice::Custom {
                per_server: rule.max_per_server,
                per_dc: rule.max_per_dc,
            })
    }

    /// The rule the map gets.
    pub fn rule(self) -> Rule {
        match self {
            RuleChoice::OneServer => Rule::ONE_SERVER,
            RuleChoice::ThreeServers => Rule::THREE_SERVERS,
            RuleChoice::ThreeDcsOneServer => Rule::THREE_DCS_ONE_SERVER,
            RuleChoice::ThreeDcsTwoServers => Rule::THREE_DCS_TWO_SERVERS,
            RuleChoice::ThreeDcs => Rule::THREE_DCS,
            RuleChoice::ManyDcs => Rule::MANY_DCS,
            RuleChoice::Custom { per_server, per_dc } => Rule {
                max_per_dc: per_dc,
                max_per_server: per_server,
                whole_dc: false,
                whole_server: false,
            },
        }
    }

    /// Its name, as `map rule` takes the named ones (`custom` for the operator's own).
    pub fn name(self) -> &'static str {
        match self {
            RuleChoice::Custom { .. } => "custom",
            named => named.rule().name(),
        }
    }

    /// Whether its limits make sense: a server holds at least one piece and no more than its
    /// datacenter, a datacenter no more than a chunk has.
    pub fn limits_ok(self) -> bool {
        let r = self.rule();
        let pieces = Shape::PROTOCOL.pieces();
        r.max_per_server >= 1 && r.max_per_server <= r.max_per_dc && r.max_per_dc <= pieces
    }
}

// ---- what a layout survives -----------------------------------------------------------------------

/// What a layout survives: whether losing one disk, one server or one datacenter keeps every
/// chunk readable, and the numbers behind it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Survives {
    /// A chunk can be placed at all: at least as many disks take data as it has pieces.
    pub placeable: bool,
    /// Losing a disk (any `spare` disks at once, since no disk holds two pieces of a chunk), a
    /// server, a datacenter keeps every chunk readable.
    pub disk: bool,
    pub server: bool,
    pub dc: bool,
    /// The most pieces of one chunk one server, and one datacenter, can hold under the rule.
    pub per_server: u8,
    pub per_dc: u8,
    /// The rule had to be loosened to find room for every piece: the layout lacks servers,
    /// datacenters or disks for it, and the pieces crowd onto fewer of them.
    pub loosened: bool,
    /// The disks, servers and datacenters that take data.
    pub disks: usize,
    pub servers: usize,
    pub dcs: usize,
}

impl Survives {
    /// Whether this survives everything `other` survives.
    pub fn at_least(&self, other: &Survives) -> bool {
        (self.disk || !other.disk) && (self.server || !other.server) && (self.dc || !other.dc)
    }

    /// What holds under both: the protection while data moves from one layout to the other (the
    /// old pieces stay until their new copies are written, so neither is ever worse than this).
    pub fn both(&self, other: &Survives) -> Survives {
        Survives {
            placeable: self.placeable && other.placeable,
            disk: self.disk && other.disk,
            server: self.server && other.server,
            dc: self.dc && other.dc,
            per_server: self.per_server.max(other.per_server),
            per_dc: self.per_dc.max(other.per_dc),
            loosened: self.loosened || other.loosened,
            disks: self.disks.min(other.disks),
            servers: self.servers.min(other.servers),
            dcs: self.dcs.min(other.dcs),
        }
    }
}

/// What the layout of `map` survives once its moves are done: from the disks that take data
/// (`In`, a share above 0), the rule's limits loosened as far as the placement must loosen them.
pub fn survival(map: &ClusterMap) -> Survives {
    let shape = Shape::PROTOCOL;
    let pieces = usize::from(shape.pieces());
    // the disks that take data, per server of the map
    let mut per_server: BTreeMap<ServerId, u8> = BTreeMap::new();
    for k in map.disks.iter().filter(|k| k.weight() > 0) {
        if map.server(k.server).is_some() {
            let n = per_server.entry(k.server).or_default();
            *n = n.saturating_add(1);
        }
    }
    // those servers per datacenter of the map
    let mut per_dc: BTreeMap<DcId, Vec<u8>> = BTreeMap::new();
    for s in &map.servers {
        if let (Some(n), Some(_)) = (per_server.get(&s.id), map.dc(s.dc)) {
            per_dc.entry(s.dc).or_default().push(*n);
        }
    }
    let mut out = Survives {
        disks: per_dc.values().flatten().map(|n| usize::from(*n)).sum(),
        servers: per_dc.values().map(Vec::len).sum(),
        dcs: per_dc.len(),
        ..Survives::default()
    };
    for relax in 0..=MAX_RELAX {
        let (dl, sl) = map.rule().limits(relax);
        let caps: Vec<u8> = per_dc
            .values()
            .map(|ns| {
                ns.iter()
                    .map(|n| (*n).min(sl))
                    .fold(0u8, u8::saturating_add)
                    .min(dl)
            })
            .collect();
        let room: usize = caps.iter().map(|c| usize::from(*c)).sum();
        if room < pieces {
            continue;
        }
        out.placeable = true;
        out.loosened = relax > 0;
        out.per_server = per_dc
            .values()
            .flatten()
            .map(|n| (*n).min(sl).min(dl))
            .max()
            .unwrap_or(0);
        out.per_dc = caps.iter().copied().max().unwrap_or(0);
        out.disk = shape.spare >= 1;
        out.server = out.per_server <= shape.spare;
        out.dc = out.per_dc <= shape.spare;
        return out;
    }
    out
}

/// How many servers, and datacenters, the rule as written spreads a chunk over: with fewer it
/// loosens.
pub fn rule_needs(rule: Rule) -> (usize, usize) {
    let pieces = usize::from(Shape::PROTOCOL.pieces());
    (
        pieces.div_ceil(usize::from(rule.max_per_server.max(1))),
        pieces.div_ceil(usize::from(rule.max_per_dc.max(1))),
    )
}

/// One rule the editor offers, and what the map at hand would survive under it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuleOption {
    pub choice: RuleChoice,
    pub survives: Survives,
    /// The servers and datacenters it spreads a chunk over (with fewer it loosens).
    pub needs_servers: usize,
    pub needs_dcs: usize,
    /// The map has this rule now.
    pub current: bool,
}

/// Every starting point (and the map's own rule when it is none of them) with what `map` would
/// survive under it: the editor's choice of rules, each with its consequence.
pub fn rule_options(map: &ClusterMap) -> Vec<RuleOption> {
    let current = RuleChoice::of(map.rule());
    let mut choices: Vec<RuleChoice> = RuleChoice::PRESETS.to_vec();
    if !choices.contains(&current) {
        choices.push(current);
    }
    choices
        .into_iter()
        .map(|choice| {
            let mut trial = map.clone();
            trial.set_rule(choice.rule());
            let (needs_servers, needs_dcs) = rule_needs(trial.rule());
            RuleOption {
                choice,
                survives: survival(&trial),
                needs_servers,
                needs_dcs,
                current: choice == current,
            }
        })
        .collect()
}

// ---- the space ------------------------------------------------------------------------------------

/// The space of a layout, bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Capacity {
    /// The disks that take data.
    pub raw: u64,
    /// What of it holds customers' data: the data pieces' share of every chunk.
    pub usable: u64,
    /// What the servers store now, spare pieces included, and the customers' data in it.
    pub used: u64,
    pub data: u64,
    /// Disks still waiting for or in their test (their space comes once they pass), and disks
    /// being emptied (their space goes).
    pub joining: u64,
    pub leaving: u64,
}

impl Capacity {
    /// How full the layout is, permille of its raw space (1000 when it has none and holds data).
    pub fn fill_permille(&self) -> u32 {
        if self.raw == 0 {
            return if self.used == 0 { 0 } else { 1000 };
        }
        u32::try_from(u128::from(self.used) * 1000 / u128::from(self.raw)).unwrap_or(u32::MAX)
    }
}

/// `bytes` times the data pieces' share of a chunk.
fn data_share(bytes: u64) -> u64 {
    let s = Shape::PROTOCOL;
    u64::try_from(u128::from(bytes) * u128::from(s.data) / u128::from(s.pieces().max(1)))
        .unwrap_or(u64::MAX)
}

/// The space of `map` while the servers store `used` bytes.
pub fn capacity(map: &ClusterMap, used: u64) -> Capacity {
    let bytes = |state: &dyn Fn(&Disk) -> bool| -> u64 {
        map.disks
            .iter()
            .filter(|k| state(k))
            .map(|k| u64::from(k.capacity_gb).saturating_mul(GB))
            .fold(0u64, u64::saturating_add)
    };
    let raw = bytes(&|k: &Disk| k.weight() > 0);
    Capacity {
        raw,
        usable: data_share(raw),
        used,
        data: data_share(used),
        joining: bytes(&|k: &Disk| matches!(k.state, DiskState::New | DiskState::BurnIn)),
        leaving: bytes(&|k: &Disk| k.state == DiskState::Draining),
    }
}

// ---- the picture ----------------------------------------------------------------------------------

/// What the unpublished changes do to a thing of the picture.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Mark {
    /// As published.
    #[default]
    Same,
    /// Not in the published map: it joins.
    New,
    /// Its state or share changes.
    Changed,
    /// It is being emptied: its data moves away.
    Leaving,
    /// It goes out of the map.
    Gone,
}

/// A datacenter of the picture.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct DcTile {
    pub id: DcId,
    pub name: String,
    /// The metro region (`ams`), empty when none was given.
    pub metro: String,
    pub mark: Mark,
    pub servers: Vec<ServerTile>,
}

/// A server of the picture.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ServerTile {
    pub id: ServerId,
    pub name: String,
    pub mark: Mark,
    /// Registered, but its first hardware report has not come yet.
    pub waiting: bool,
    /// It may be taken out of the map now: none of its disks takes data in the published map
    /// (Empty it first, publish, wait for the moves).
    pub removable: bool,
    /// Its disks' share of the new data, permille of the whole map's.
    pub share_permille: u32,
    /// Its hardware type, what its disks hold of what they have, and when it last reported
    /// (from the control database; none when it never said).
    pub profile: Option<String>,
    pub used: Option<u64>,
    pub total: Option<u64>,
    pub heard_at: Option<i64>,
    pub disks: Vec<DiskTile>,
}

/// A disk of the picture.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiskTile {
    pub id: DiskId,
    /// The server's name for the physical disk (no serial: the map carries none).
    pub tag: String,
    pub capacity_gb: u32,
    pub state: DiskState,
    /// Its state, and its share, in the published map when they differ.
    pub was: Option<DiskState>,
    pub weight_was: Option<u32>,
    /// 1000 is the full share for its size.
    pub weight_milli: u32,
    /// Its share of the new data, permille of the whole map's.
    pub share_permille: u32,
    pub mark: Mark,
    /// The states the operator may move it to from here.
    pub next: Vec<DiskState>,
}

/// Facts the control database holds of a server (not the map's): what the picture adds to its
/// tile.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ServerFacts {
    pub id: ServerId,
    pub profile: Option<String>,
    pub used: Option<u64>,
    pub total: Option<u64>,
    pub heard_at: Option<i64>,
}

/// Every state a disk can be in, in the order of its life.
const STATES: [DiskState; 5] = [
    DiskState::New,
    DiskState::BurnIn,
    DiskState::In,
    DiskState::Draining,
    DiskState::Out,
];

/// The states a disk in `state` may move to (not itself).
pub fn next_states(state: DiskState) -> Vec<DiskState> {
    STATES
        .into_iter()
        .filter(|s| *s != state && state.may_become(*s))
        .collect()
}

/// `part` of `whole` in permille.
fn permille(part: u64, whole: u64) -> u32 {
    if whole == 0 {
        return 0;
    }
    u32::try_from(u128::from(part) * 1000 / u128::from(whole)).unwrap_or(u32::MAX)
}

/// What the draft does to disk `k` against the published map.
fn disk_mark(published: Option<&ClusterMap>, k: &Disk) -> Mark {
    let Some(old) = published.and_then(|m| m.disk(k.id)) else {
        return Mark::New;
    };
    if old.state == k.state {
        return if old.weight_milli == k.weight_milli {
            Mark::Same
        } else {
            Mark::Changed
        };
    }
    match k.state {
        DiskState::Out => Mark::Gone,
        DiskState::Draining => Mark::Leaving,
        _ => Mark::Changed,
    }
}

/// Whether server `id` may leave the map now: none of its disks takes data in `published`.
pub fn removable(published: Option<&ClusterMap>, id: ServerId) -> bool {
    published.is_none_or(|m| !m.disks_of(id).any(|k| k.state == DiskState::In))
}

/// The picture of `shown` (the draft's map, else the published one): each datacenter with its
/// servers and their disks, each marked with what the draft does to it. A disk that was out
/// before the draft is history and left out; so is a server with no disk left.
pub fn layout(
    published: Option<&ClusterMap>,
    shown: &ClusterMap,
    waiting: &[ServerId],
    facts: &[ServerFacts],
) -> Vec<DcTile> {
    let total: u64 = shown.disks.iter().map(Disk::weight).sum();
    let was_out = |k: &Disk| {
        k.state == DiskState::Out
            && published
                .and_then(|m| m.disk(k.id))
                .is_some_and(|o| o.state == DiskState::Out)
    };
    shown
        .dcs
        .iter()
        .map(|d| {
            let servers = shown
                .servers
                .iter()
                .filter(|s| s.dc == d.id)
                .filter_map(|s| {
                    let disks: Vec<DiskTile> = shown
                        .disks_of(s.id)
                        .filter(|k| !was_out(k))
                        .map(|k| {
                            let old = published.and_then(|m| m.disk(k.id));
                            DiskTile {
                                id: k.id,
                                tag: k.tag.clone(),
                                capacity_gb: k.capacity_gb,
                                state: k.state,
                                was: old.map(|o| o.state).filter(|st| *st != k.state),
                                weight_was: old
                                    .map(|o| o.weight_milli)
                                    .filter(|w| *w != k.weight_milli),
                                weight_milli: k.weight_milli,
                                share_permille: permille(k.weight(), total),
                                mark: disk_mark(published, k),
                                next: next_states(k.state),
                            }
                        })
                        .collect();
                    let is_new = published.is_none_or(|m| m.server(s.id).is_none());
                    let waiting = waiting.contains(&s.id);
                    if disks.is_empty() && !is_new && !waiting {
                        return None;
                    }
                    let live: Vec<&DiskTile> =
                        disks.iter().filter(|k| k.mark != Mark::Gone).collect();
                    let mark = if is_new {
                        Mark::New
                    } else if !disks.is_empty() && live.is_empty() {
                        Mark::Gone
                    } else if !live.is_empty()
                        && live.iter().all(|k| k.state == DiskState::Draining)
                        && live.iter().any(|k| k.mark == Mark::Leaving)
                    {
                        Mark::Leaving
                    } else if disks.iter().any(|k| k.mark != Mark::Same) {
                        Mark::Changed
                    } else {
                        Mark::Same
                    };
                    let f = facts.iter().find(|f| f.id == s.id);
                    Some(ServerTile {
                        id: s.id,
                        name: s.name.clone(),
                        mark,
                        waiting,
                        removable: removable(published, s.id),
                        share_permille: permille(shown.server_weight(s.id), total),
                        profile: f.and_then(|f| f.profile.clone()),
                        used: f.and_then(|f| f.used),
                        total: f.and_then(|f| f.total),
                        heard_at: f.and_then(|f| f.heard_at),
                        disks,
                    })
                })
                .collect();
            DcTile {
                id: d.id,
                name: d.name.clone(),
                metro: d.metro.clone(),
                mark: if published.is_none_or(|m| m.dc(d.id).is_none()) {
                    Mark::New
                } else {
                    Mark::Same
                },
                servers,
            }
        })
        .collect()
}

// ---- the changes ----------------------------------------------------------------------------------

/// One change of the draft against the published map, as data the window words in a sentence
/// ("Add server s2 in dc1 with 12 disks (192 TB)", "Disk 7 on s1: share 100 % to 50 %").
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "change")]
pub enum Change {
    /// Nothing is published yet: this is the cluster's first map, placing by `rule`.
    FirstMap { cluster: String, rule: RuleChoice },
    /// Who runs the cluster, as an app shows it.
    Operator { from: String, to: String },
    /// The placement rule changes.
    Rule { from: RuleChoice, to: RuleChoice },
    /// Other servers vote on what the cluster stores (`servers`: their names).
    Voters { servers: Vec<String> },
    /// The servers that apps ask first are others now.
    Seeds { servers: Vec<String> },
    /// A server is called or reached in another way than before.
    ServerMoves { name: String },
    /// A datacenter joins.
    DcJoins { name: String, metro: String },
    /// A server joins `dc` with `disks` disks of `bytes` in all.
    ServerJoins {
        name: String,
        dc: String,
        disks: usize,
        bytes: u64,
    },
    /// Every disk of a server that took data starts being emptied.
    ServerDrains { name: String },
    /// A server leaves the map: its disks go out.
    ServerLeaves { name: String },
    /// A disk joins a server that is in the map already.
    DiskJoins {
        disk: DiskId,
        server: String,
        bytes: u64,
    },
    /// A disk's state changes.
    DiskState {
        disk: DiskId,
        server: String,
        from: DiskState,
        to: DiskState,
    },
    /// A disk's share changes (1000 is its full share).
    DiskShare {
        disk: DiskId,
        server: String,
        from: u32,
        to: u32,
    },
}

/// The changes of `draft` against `published`, a line each: the rule first, then what joins,
/// then per server. A new server's disks are in its own line, so is a server that is emptied or
/// leaves as a whole.
pub fn changes(published: Option<&ClusterMap>, draft: &ClusterMap) -> Vec<Change> {
    let mut out = Vec::new();
    match published {
        None => out.push(Change::FirstMap {
            cluster: draft.cluster.clone(),
            rule: RuleChoice::of(draft.rule()),
        }),
        Some(old) => {
            if old.operator != draft.operator {
                out.push(Change::Operator {
                    from: old.operator.clone(),
                    to: draft.operator.clone(),
                });
            }
            if old.rule() != draft.rule() {
                out.push(Change::Rule {
                    from: RuleChoice::of(old.rule()),
                    to: RuleChoice::of(draft.rule()),
                });
            }
        }
    }
    let names = |ids: &[ServerId]| ids.iter().map(|id| server_name(draft, *id)).collect();
    let votes = draft.voting();
    if !votes.is_empty() && published.is_none_or(|m| m.voting() != votes) {
        out.push(Change::Voters {
            servers: names(&votes),
        });
    }
    if published.is_some_and(|m| m.seeds != draft.seeds) {
        out.push(Change::Seeds {
            servers: names(&draft.seeds),
        });
    }
    for d in &draft.dcs {
        if published.is_none_or(|m| m.dc(d.id).is_none()) {
            out.push(Change::DcJoins {
                name: d.name.clone(),
                metro: d.metro.clone(),
            });
        }
    }
    let dc_name = |id: DcId| draft.dc(id).map(|d| d.name.clone()).unwrap_or_default();
    for s in &draft.servers {
        let disks: Vec<&Disk> = draft.disks_of(s.id).collect();
        let was = published.and_then(|m| Some((m, m.server(s.id)?)));
        let Some((old, before_it)) = was else {
            let joining: Vec<&&Disk> = disks.iter().filter(|k| k.state != DiskState::Out).collect();
            out.push(Change::ServerJoins {
                name: s.name.clone(),
                dc: dc_name(s.dc),
                disks: joining.len(),
                bytes: joining
                    .iter()
                    .map(|k| u64::from(k.capacity_gb).saturating_mul(GB))
                    .fold(0u64, u64::saturating_add),
            });
            continue;
        };
        match (before_it.state, s.state) {
            (ServerState::Member, ServerState::Removed) => {
                out.push(Change::ServerLeaves {
                    name: s.name.clone(),
                });
                continue;
            }
            (ServerState::Removed, ServerState::Removed) => continue,
            // no server takes a map in which a removed one is back: the plan refuses it
            (_, ServerState::Member) => {}
        }
        if (
            &before_it.name,
            &before_it.cluster_addr,
            &before_it.udp,
            before_it.dc,
        ) != (&s.name, &s.cluster_addr, &s.udp, s.dc)
        {
            out.push(Change::ServerMoves {
                name: s.name.clone(),
            });
        }
        let before: Vec<&Disk> = old
            .disks_of(s.id)
            .filter(|k| k.state != DiskState::Out)
            .collect();
        let after_live: Vec<&&Disk> = disks.iter().filter(|k| k.state != DiskState::Out).collect();
        let drains = before.iter().any(|k| k.state == DiskState::In)
            && !after_live.is_empty()
            && after_live.iter().all(|k| k.state == DiskState::Draining)
            && after_live
                .iter()
                .any(|k| old.disk(k.id).is_some_and(|o| o.state == DiskState::In));
        if drains {
            out.push(Change::ServerDrains {
                name: s.name.clone(),
            });
        }
        for k in &disks {
            let Some(o) = old.disk(k.id) else {
                out.push(Change::DiskJoins {
                    disk: k.id,
                    server: s.name.clone(),
                    bytes: u64::from(k.capacity_gb).saturating_mul(GB),
                });
                continue;
            };
            // the server's own line says it is emptied: its disks' moves to draining and its
            // untested disks going out are in it
            let in_drain_line = drains
                && ((o.state == DiskState::In && k.state == DiskState::Draining)
                    || (matches!(o.state, DiskState::New | DiskState::BurnIn)
                        && k.state == DiskState::Out));
            if o.state != k.state && !in_drain_line {
                out.push(Change::DiskState {
                    disk: k.id,
                    server: s.name.clone(),
                    from: o.state,
                    to: k.state,
                });
            }
            if o.weight_milli != k.weight_milli {
                out.push(Change::DiskShare {
                    disk: k.id,
                    server: s.name.clone(),
                    from: o.weight_milli,
                    to: k.weight_milli,
                });
            }
        }
    }
    out
}

// ---- what stands in the way ------------------------------------------------------------------------

/// Why a test does not let a disk take data, in the window's words.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TestGap {
    /// Its server has not reported a test of it.
    NoTest,
    /// Its test did not pass (it failed or was stopped).
    Failed,
    /// The test its server reported was of another disk.
    OtherDisk,
    /// This computer does not know its serial, so no test can be matched to it.
    NoSerial,
    /// The test's record is not signed by its server.
    NotSigned,
}

impl TestGap {
    /// The gap of a refusal of the burn-in gate.
    pub fn of(refusal: &GateRefusal) -> TestGap {
        match refusal {
            GateRefusal::NoRecord => TestGap::NoTest,
            GateRefusal::UnknownSerial => TestGap::NoSerial,
            GateRefusal::OtherSerial { .. } => TestGap::OtherDisk,
            GateRefusal::NotPassed { .. } => TestGap::Failed,
            GateRefusal::BadSignature => TestGap::NotSigned,
        }
    }
}

/// Something the operator should know before Apply, as data the window words. Some stop the
/// Apply ([`Problem::blocks`]); the others say what the change costs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "problem")]
pub enum Problem {
    /// The draft builds on map version `base`, but `published` is out now: discard and redo.
    Outdated { base: u64, published: u64 },
    /// Fewer disks take data than a chunk has pieces: nothing can be placed.
    TooFewDisks { have: usize, need: u8 },
    /// The rule wants a chunk on `need` servers; with `have`, one holds up to `per` pieces and
    /// losing it leaves `left` of the `data` a chunk needs.
    RuleNeedsServers {
        need: usize,
        have: usize,
        per: u8,
        left: u8,
        data: u8,
    },
    /// The same for datacenters.
    RuleNeedsDcs {
        need: usize,
        have: usize,
        per: u8,
        left: u8,
        data: u8,
    },
    /// The servers are there, but some have fewer disks taking data than the rule puts pieces
    /// on them (`per`): the pieces crowd onto the others.
    RuleNeedsDisks { per: u8 },
    /// A disk is to take data before its test let it: in the editor a reminder, in the preview
    /// (with `gap` known) a stop.
    Untested {
        disk: DiskId,
        server: String,
        gap: Option<TestGap>,
    },
    /// A server is registered but has not reported its hardware yet: it takes no data.
    Waiting { server: String },
    /// A disk goes out without being emptied first: its pieces are rebuilt from the others, and
    /// until then those chunks can lose one disk less.
    Rebuild { disk: DiskId, server: String },
    /// A datacenter has no server that takes data.
    EmptyDc { name: String },
    /// Data still moves for map versions `epochs`: wait until they settle.
    StillMoving { epochs: Vec<u64> },
    /// The draft changes nothing.
    NoChange,
    /// The map cannot be placed or is invalid (azctl's reason, which names ids only).
    Invalid { why: String },
}

impl Problem {
    /// Whether it stops the Apply.
    pub fn blocks(&self) -> bool {
        match self {
            Problem::Outdated { .. }
            | Problem::TooFewDisks { .. }
            | Problem::StillMoving { .. }
            | Problem::NoChange
            | Problem::Invalid { .. } => true,
            Problem::Untested { gap, .. } => gap.is_some(),
            _ => false,
        }
    }
}

/// The disks of `draft` that go out without being emptied first: `In` in the published map and
/// `Out` now.
pub fn rebuilds(published: Option<&ClusterMap>, draft: &ClusterMap) -> Vec<DiskId> {
    draft
        .disks
        .iter()
        .filter(|k| k.state == DiskState::Out)
        .filter(|k| {
            published
                .and_then(|m| m.disk(k.id))
                .is_some_and(|o| o.state == DiskState::In)
        })
        .map(|k| k.id)
        .collect()
}

/// What stands in the way of publishing `draft` (none: `published` is what is out), and what
/// the change costs. `stopped` are the disks the burn-in gate refused (the preview's; the
/// editor has none and reminds of every disk that would take data untested).
pub fn problems(
    published: Option<&ClusterMap>,
    draft: Option<&Draft>,
    stopped: Option<&[Stopped]>,
) -> Vec<Problem> {
    let mut out = Vec::new();
    let Some(d) = draft else {
        return out;
    };
    let map = &d.map;
    let name_of = |id: ServerId| map.server(id).map(|s| s.name.clone()).unwrap_or_default();
    let published_epoch = published.map(|m| m.epoch).unwrap_or(0);
    if d.base_epoch != published_epoch {
        out.push(Problem::Outdated {
            base: d.base_epoch,
            published: published_epoch,
        });
    }
    let s = survival(map);
    let shape = Shape::PROTOCOL;
    if !s.placeable {
        out.push(Problem::TooFewDisks {
            have: s.disks,
            need: shape.pieces(),
        });
    } else if s.loosened {
        let (need_servers, need_dcs) = rule_needs(map.rule());
        let left = |per: u8| shape.pieces().saturating_sub(per);
        if s.servers < need_servers {
            out.push(Problem::RuleNeedsServers {
                need: need_servers,
                have: s.servers,
                per: s.per_server,
                left: left(s.per_server),
                data: shape.data,
            });
        } else if s.dcs < need_dcs {
            out.push(Problem::RuleNeedsDcs {
                need: need_dcs,
                have: s.dcs,
                per: s.per_dc,
                left: left(s.per_dc),
                data: shape.data,
            });
        } else {
            out.push(Problem::RuleNeedsDisks {
                per: map.rule().max_per_server,
            });
        }
    }
    match stopped {
        Some(stopped) => {
            for st in stopped {
                let server = map
                    .disk(st.disk)
                    .map(|k| name_of(k.server))
                    .unwrap_or_default();
                out.push(Problem::Untested {
                    disk: st.disk,
                    server,
                    gap: Some(TestGap::of(&st.refusal)),
                });
            }
        }
        None => {
            for k in map.disks.iter().filter(|k| k.state == DiskState::In) {
                let was_in = published
                    .and_then(|m| m.disk(k.id))
                    .is_some_and(|o| o.state == DiskState::In);
                if !was_in {
                    out.push(Problem::Untested {
                        disk: k.id,
                        server: name_of(k.server),
                        gap: None,
                    });
                }
            }
        }
    }
    for p in &d.pending {
        out.push(Problem::Waiting {
            server: p.name.clone(),
        });
    }
    for id in rebuilds(published, map) {
        let server = map.disk(id).map(|k| name_of(k.server)).unwrap_or_default();
        out.push(Problem::Rebuild { disk: id, server });
    }
    for dc in &map.dcs {
        if map.dc_weight(dc.id) == 0 {
            out.push(Problem::EmptyDc {
                name: dc.name.clone(),
            });
        }
    }
    if published.is_some_and(|m| same_content(m, map)) && d.pending.is_empty() {
        out.push(Problem::NoChange);
    }
    if let Err(e) = map.validate() {
        out.push(Problem::Invalid { why: e.to_string() });
    }
    out
}

// ---- editing the draft ------------------------------------------------------------------------------

/// One step the editor takes on the draft. Adding a server goes through its registration (the
/// Add-server wizard, or Add server in the local environment), so it is no step here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "edit")]
pub enum Edit {
    /// A new datacenter (`metro`: its metro region, may be empty).
    AddDc { name: String, metro: String },
    /// Another placement rule.
    SetRule { rule: RuleChoice },
    /// A disk's share of new data (1000 is the full share for its size, 0 takes none).
    SetDiskShare { disk: DiskId, weight_milli: u32 },
    /// A disk's state (the moves a disk's life allows).
    SetDiskState { disk: DiskId, state: DiskState },
    /// Empty a server: its disks that take data start draining.
    DrainServer { server: ServerId },
    /// Take a server out of the map; `dead`: it is gone, its pieces are rebuilt from the others.
    RemoveServer { server: ServerId, dead: bool },
    /// Drop every unpublished change.
    Discard,
    /// Take back the newest step.
    Undo,
}

/// A step of the draft: who made it, when, what, and the map before it (Undo puts it back).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DraftStep {
    /// Unix seconds.
    pub at: i64,
    /// The operator's name (`AZLIN_OPERATOR`, else the login name).
    pub by: String,
    pub edit: Edit,
    /// The draft's map before the step.
    pub before: ClusterMap,
    /// The hash of the map after it: Undo takes a step back only while the draft still is what
    /// the step left (the wizard or the command line may have changed it since).
    pub after_hash: MapHash,
}

/// A step as the editor lists it: who, when, what, and the server it concerns.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StepLine {
    pub at: i64,
    pub by: String,
    pub edit: Edit,
    /// The name of the server the step concerns (a disk's server), when it concerns one.
    pub server: Option<String>,
}

/// Why the editor refused a step, as data the window words.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "refused")]
pub enum EditError {
    /// A datacenter needs a name of letters, digits, dots and dashes, at most 64 of them.
    DcName,
    /// The map has a datacenter of that name already.
    DcExists {
        name: String,
    },
    NoDisk {
        disk: DiskId,
    },
    NoServer {
        server: ServerId,
    },
    /// A disk's life does not go from `from` to `to`.
    StateNotAllowed {
        disk: DiskId,
        from: DiskState,
        to: DiskState,
    },
    /// A share above ten times the full one.
    ShareTooHigh,
    /// The custom rule's limits do not make sense.
    RuleLimits,
    /// The server still holds data in the published map: empty it, publish, wait.
    StillHoldsData {
        server: String,
    },
    /// The server has no disk that takes data.
    NothingToEmpty {
        server: String,
    },
    NothingToUndo,
    /// The draft changed elsewhere since the newest step (the Add-server wizard, the command
    /// line): Undo would take that back too.
    ChangedElsewhere,
}

/// The longest datacenter name the editor takes.
pub const MAX_DC_NAME: usize = 64;

/// Whether `name` makes a datacenter's name.
pub fn dc_name_ok(name: &str) -> bool {
    let n = name.trim();
    !n.is_empty()
        && n.len() <= MAX_DC_NAME.min(MAX_TEXT)
        && n.chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.' | ' '))
}

/// The name of server `id` of `m`, else its id.
fn server_name(m: &ClusterMap, id: ServerId) -> String {
    m.server(id)
        .map(|s| s.name.clone())
        .unwrap_or_else(|| id.to_string())
}

/// Takes `edit` on `draft` (built on `published`) as `by` at `now`. `Ok(true)`: the draft
/// changed (a step was recorded, or Undo took one back); `Ok(false)`: the edit changed nothing.
/// [`Edit::Discard`] is the caller's (it deletes the draft's file).
pub fn apply_edit(
    draft: &mut Draft,
    published: Option<&ClusterMap>,
    edit: &Edit,
    by: &str,
    now: i64,
) -> Result<bool, EditError> {
    if *edit == Edit::Undo {
        let step = draft.steps.last().ok_or(EditError::NothingToUndo)?;
        if step.after_hash != map_hash(&draft.map) {
            return Err(EditError::ChangedElsewhere);
        }
        draft.map = step.before.clone();
        draft.steps.pop();
        return Ok(true);
    }
    let before = draft.map.clone();
    let m = &mut draft.map;
    match edit {
        Edit::AddDc { name, metro } => {
            let (name, metro) = (name.trim(), metro.trim());
            if !dc_name_ok(name) || (!metro.is_empty() && !dc_name_ok(metro)) {
                return Err(EditError::DcName);
            }
            if m.dcs.iter().any(|d| d.name.eq_ignore_ascii_case(name)) {
                return Err(EditError::DcExists {
                    name: name.to_string(),
                });
            }
            map::ensure_dc(m, name, metro);
        }
        Edit::SetRule { rule } => {
            if !rule.limits_ok() {
                return Err(EditError::RuleLimits);
            }
            m.set_rule(rule.rule());
        }
        Edit::SetDiskShare { disk, weight_milli } => {
            if *weight_milli > MAX_WEIGHT_MILLI {
                return Err(EditError::ShareTooHigh);
            }
            if m.disk(*disk).is_none() {
                return Err(EditError::NoDisk { disk: *disk });
            }
            map::set_disk_weight(m, *disk, *weight_milli).map_err(|_| EditError::ShareTooHigh)?;
        }
        Edit::SetDiskState { disk, state } => {
            let from = m
                .disk(*disk)
                .map(|k| k.state)
                .ok_or(EditError::NoDisk { disk: *disk })?;
            if !from.may_become(*state) {
                return Err(EditError::StateNotAllowed {
                    disk: *disk,
                    from,
                    to: *state,
                });
            }
            map::set_disk_state(m, *disk, *state).map_err(|_| EditError::StateNotAllowed {
                disk: *disk,
                from,
                to: *state,
            })?;
        }
        Edit::DrainServer { server } => {
            if m.server(*server).is_none() {
                return Err(EditError::NoServer { server: *server });
            }
            if !m
                .disks_of(*server)
                .any(|k| matches!(k.state, DiskState::In | DiskState::New | DiskState::BurnIn))
            {
                return Err(EditError::NothingToEmpty {
                    server: server_name(m, *server),
                });
            }
            map::drain_server(m, *server).map_err(|_| EditError::NoServer { server: *server })?;
        }
        Edit::RemoveServer { server, dead } => {
            if m.server(*server).is_none() {
                return Err(EditError::NoServer { server: *server });
            }
            if !dead && !removable(published, *server) {
                return Err(EditError::StillHoldsData {
                    server: server_name(m, *server),
                });
            }
            let name = server_name(m, *server);
            map::remove_server(published, m, *server, *dead)
                .map_err(|_| EditError::StillHoldsData { server: name })?;
        }
        Edit::Discard | Edit::Undo => return Ok(false),
    }
    if same_content(&before, &draft.map) {
        return Ok(false);
    }
    let after_hash = map_hash(&draft.map);
    draft.steps.push(DraftStep {
        at: now,
        by: by.to_string(),
        edit: edit.clone(),
        before,
        after_hash,
    });
    Ok(true)
}

/// Whether `draft` holds nothing to publish: no step, nothing waiting, its map the published one.
pub fn is_empty(published: Option<&ClusterMap>, draft: &Draft) -> bool {
    draft.steps.is_empty()
        && draft.pending.is_empty()
        && draft.refused.is_empty()
        && published.is_some_and(|m| same_content(m, &draft.map))
}

/// The server a step concerns, by name.
fn step_server(map: &ClusterMap, edit: &Edit) -> Option<String> {
    let id = match edit {
        Edit::SetDiskShare { disk, .. } | Edit::SetDiskState { disk, .. } => {
            map.disk(*disk)?.server
        }
        Edit::DrainServer { server } | Edit::RemoveServer { server, .. } => *server,
        _ => return None,
    };
    map.server(id).map(|s| s.name.clone())
}

// ---- what the editor shows ---------------------------------------------------------------------------

/// Everything the cluster-map editor shows of an environment.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct EditorDoc {
    pub env: String,
    pub cluster: String,
    /// A chunk's shape (fixed by the storage protocol).
    pub shape: Shape,
    /// The published map's version, and the draft's when there are unpublished changes.
    pub published_epoch: Option<u64>,
    pub draft_epoch: Option<u64>,
    /// The picture: the draft's map over the published one.
    pub layout: Vec<DcTile>,
    /// The rule the picture places by, and every rule with what it would survive.
    pub rule: Option<RuleChoice>,
    pub rules: Vec<RuleOption>,
    /// What the published layout survives, and the draft's.
    pub before: Option<Survives>,
    pub after: Survives,
    /// The space now and after the change.
    pub capacity_before: Option<Capacity>,
    pub capacity_after: Capacity,
    /// The unpublished changes.
    pub changes: Vec<Change>,
    /// The editor's steps on the draft, oldest first, and whether Undo can take the newest back.
    pub steps: Vec<StepLine>,
    pub can_undo: bool,
    pub problems: Vec<Problem>,
    /// The step the editor just refused, and why.
    pub refused: Option<EditError>,
    /// The environment is the local test environment: its servers and disks are added there.
    pub local: bool,
}

/// What the editor draws before there is a draft: no servers, and every rule with what it would need.
/// It is only looked at. A draft that gets signed names the cluster's own root key ([`map::draft`]),
/// and no key signs this one.
fn nothing_yet(cluster: &str) -> ClusterMap {
    ClusterMap::first(Founding {
        cluster,
        operator: "",
        root: RootId::from_bytes([0; NAME_BYTES]),
        rule: Rule::ONE_SERVER,
        created_at: 0,
    })
}

/// The editor's view of `env`: `published` (none before the first map), the `draft` on this
/// computer (none without unpublished changes), the servers' `facts`, what they store (`used`),
/// and the step it just refused.
pub fn editor_doc(
    env: &str,
    cluster: &str,
    published: Option<&ClusterMap>,
    draft: Option<&Draft>,
    facts: &[ServerFacts],
    used: u64,
    refused: Option<EditError>,
) -> EditorDoc {
    let empty = nothing_yet(cluster);
    let shown = draft.map(|d| &d.map).or(published).unwrap_or(&empty);
    let waiting: Vec<ServerId> = draft
        .map(|d| d.pending.iter().map(|p| p.id).collect())
        .unwrap_or_default();
    let can_undo = draft.is_some_and(|d| {
        d.steps
            .last()
            .is_some_and(|s| s.after_hash == map_hash(&d.map))
    });
    EditorDoc {
        env: env.to_string(),
        cluster: cluster.to_string(),
        shape: Shape::PROTOCOL,
        published_epoch: published.map(|m| m.epoch),
        draft_epoch: draft.map(|d| d.map.epoch),
        layout: layout(published, shown, &waiting, facts),
        rule: (draft.is_some() || published.is_some()).then(|| RuleChoice::of(shown.rule())),
        rules: rule_options(shown),
        before: published.map(survival),
        after: survival(shown),
        capacity_before: published.map(|m| capacity(m, used)),
        capacity_after: capacity(shown, used),
        changes: draft
            .map(|d| changes(published, &d.map))
            .unwrap_or_default(),
        steps: draft
            .map(|d| {
                d.steps
                    .iter()
                    .map(|s| StepLine {
                        at: s.at,
                        by: s.by.clone(),
                        edit: s.edit.clone(),
                        server: step_server(&d.map, &s.edit)
                            .or_else(|| step_server(&s.before, &s.edit)),
                    })
                    .collect()
            })
            .unwrap_or_default(),
        can_undo,
        problems: problems(published, draft, None),
        refused,
        local: super::env::Env::of(env).is_dev(),
    }
}

// ---- the preview before Apply ---------------------------------------------------------------------

/// What publishing the draft does, read before Apply: the changes, the data that moves and how
/// long that takes, the protection before, during and after, what stops it, and the word to type
/// when it lowers protection.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Preview {
    pub cluster: String,
    /// The published map's version and the one Apply publishes.
    pub from_epoch: u64,
    pub to_epoch: u64,
    pub changes: Vec<Change>,
    /// Disks whose test passed since the draft was saved: they take data with this change.
    pub promoted: Vec<DiskId>,
    /// What the servers store, what the change copies, and that share of it in permille.
    pub stored_bytes: u64,
    pub bytes_to_move: u64,
    pub moved_permille: u32,
    /// The speed the time is estimated at, bytes a second, and the time.
    pub link_bytes_per_sec: u64,
    pub seconds: u64,
    /// What the layout survives now, after the change, and while the data moves.
    pub before: Option<Survives>,
    pub after: Survives,
    pub during: Survives,
    /// Disks that go out without being emptied first: their pieces are rebuilt from the others.
    pub rebuilds: Vec<DiskId>,
    /// Chunks the real placement puts under a loosened rule.
    pub loosened_groups: u32,
    /// The change lowers what the layout survives, or rebuilds pieces.
    pub drops: bool,
    pub problems: Vec<Problem>,
    /// Apply may run.
    pub ok: bool,
    /// What the operator types to apply a change that lowers protection (the cluster's name);
    /// none when it does not.
    pub confirm_word: Option<String>,
    /// The fingerprint of the draft this preview shows ([`map::draft_hash`]): Apply publishes
    /// that draft or nothing (TESTREVIEW27 mapedit_tests.rs:516).
    pub draft_hash: String,
}

/// The preview of `draft` against `published`: `plan` is `map plan`'s dry run of it, `stopped`
/// the disks the burn-in gate refuses, `promoted` the disks it let in, `unsettled` the map
/// versions whose moves have not settled.
pub fn preview(
    published: Option<&ClusterMap>,
    draft: &Draft,
    plan: &map::PlanDoc,
    stopped: &[Stopped],
    promoted: &[DiskId],
    unsettled: &[u64],
) -> Preview {
    let mut after = survival(&draft.map);
    let mut loosened_groups = 0;
    if let Some(p) = &plan.plan {
        // the real placement has the last word where it is worse than the bound
        let s = &p.survival;
        after.disk &= s.survives_disk;
        after.server &= s.survives_server;
        after.dc &= s.survives_dc;
        after.per_server = after.per_server.max(s.max_per_server);
        after.per_dc = after.per_dc.max(s.max_per_dc);
        loosened_groups = s.relaxed_groups;
    }
    let before = published.map(survival);
    let during = before.as_ref().map_or(after, |b| b.both(&after));
    let rebuilds = rebuilds(published, &draft.map);
    let drops = before.as_ref().is_some_and(|b| !after.at_least(b)) || !rebuilds.is_empty();
    let mut problems = problems(published, Some(draft), Some(stopped));
    // Apply's own rule: a change that moves data waits while two versions are unsettled, and a
    // draining disk goes out only once its drain has settled (that moves nothing itself)
    let moves = plan.plan.as_ref().is_some_and(|p| p.moved > 0);
    let drained = map::drained_out(published, &draft.map);
    if let Some(epochs) = map::settle_wait(moves, &drained, unsettled) {
        problems.push(Problem::StillMoving { epochs });
    }
    if let Some(e) = &plan.error {
        if !problems
            .iter()
            .any(|p| matches!(p, Problem::Invalid { .. } | Problem::TooFewDisks { .. }))
        {
            problems.push(Problem::Invalid { why: e.clone() });
        }
    }
    let ok = !problems.iter().any(Problem::blocks);
    Preview {
        cluster: draft.map.cluster.clone(),
        from_epoch: plan.from_epoch,
        to_epoch: plan.to_epoch,
        changes: changes(published, &draft.map),
        promoted: promoted.to_vec(),
        stored_bytes: plan.stored_bytes,
        bytes_to_move: plan.bytes_to_move,
        moved_permille: permille(plan.bytes_to_move, plan.stored_bytes),
        link_bytes_per_sec: plan.link_bytes_per_sec,
        seconds: plan.seconds,
        before,
        after,
        during,
        rebuilds,
        loosened_groups,
        drops,
        problems,
        ok,
        confirm_word: drops.then(|| draft.map.cluster.clone()),
        draft_hash: String::new(),
    }
}

/// Whether `typed` confirms `preview`: anything does when it lowers nothing, else exactly the
/// confirm word (spaces around it aside).
pub fn confirmed(preview: &Preview, typed: &str) -> bool {
    preview
        .confirm_word
        .as_deref()
        .is_none_or(|w| typed.trim() == w)
}

// ---- the environment ---------------------------------------------------------------------------------

/// The cluster the editor works on: the draft's, else the one `map` commands take by default.
pub fn cluster_of(draft: Option<&Draft>) -> String {
    draft
        .map(|d| d.map.cluster.clone())
        .unwrap_or_else(|| map::DEFAULT_CLUSTER.to_string())
}

/// The operator's name the steps record.
pub fn operator() -> String {
    super::alerts::silence_author(None)
}

/// What the control database says of the servers: hardware type, fill, last report. A database
/// that does not answer leaves the picture without them.
async fn server_facts(ctl: &Ctl) -> Vec<ServerFacts> {
    let nodes = ctl.nodes(None).await.unwrap_or_default();
    let statuses = ctl.statuses().await.unwrap_or_default();
    nodes
        .iter()
        .map(|n| {
            let st = statuses.iter().find(|s| s.node_id == n.id);
            let bytes = |v: Option<i64>| v.and_then(|b| u64::try_from(b).ok());
            ServerFacts {
                id: u32::try_from(n.id).unwrap_or(u32::MAX),
                profile: n.profile.clone(),
                used: st.and_then(|s| bytes(s.disk_used)),
                total: st.and_then(|s| bytes(s.disk_total)),
                heard_at: st.and_then(|s| s.reported_at),
            }
        })
        .collect()
}

/// The editor's view of `env` from Turso and the draft on this computer.
pub async fn load(ctl: &Ctl, env: &str, refused: Option<EditError>) -> anyhow::Result<EditorDoc> {
    let draft = map::load_draft(env)?;
    let cluster = cluster_of(draft.as_ref());
    let published = map::published(ctl, env, &cluster).await?.map(|(_, m)| m);
    let facts = server_facts(ctl).await;
    let used = map::stored_bytes(ctl).await?;
    Ok(editor_doc(
        env,
        &cluster,
        published.as_ref(),
        draft.as_ref(),
        &facts,
        used,
        refused,
    ))
}

/// Takes `edit` on `env`'s draft and saves it (a draft left with nothing to publish is
/// deleted); the editor's view after it, with the refusal when the edit was refused.
pub async fn edit(ctl: &Ctl, env: &str, edit: &Edit) -> anyhow::Result<EditorDoc> {
    if *edit == Edit::Discard {
        map::discard_draft(env)?;
        return load(ctl, env, None).await;
    }
    let cluster = cluster_of(map::load_draft(env)?.as_ref());
    let (mut d, published) = map::draft(ctl, env, &cluster).await?;
    let refused = match apply_edit(&mut d, published.as_ref(), edit, &operator(), now()) {
        Ok(true) if is_empty(published.as_ref(), &d) => {
            map::discard_draft(env)?;
            None
        }
        Ok(true) => {
            map::save_draft(env, &d)?;
            None
        }
        Ok(false) => None,
        Err(e) => Some(e),
    };
    load(ctl, env, refused).await
}

/// The preview of `env`'s draft at `link` bytes a second: `map plan` with the burn-in gate
/// typed. The local environment's disks are folders, so there it skips the gate as its Apply
/// does.
pub async fn preview_of(ctl: &Ctl, env: &str, link: u64) -> anyhow::Result<Preview> {
    let cluster = cluster_of(map::load_draft(env)?.as_ref());
    let (mut d, published) = map::draft(ctl, env, &cluster).await?;
    let fingerprint = map::draft_hash(&d);
    let local = super::env::Env::of(env).is_dev();
    let (ev, mut promoted, _) = map::promote_waiting(ctl, env, &mut d).await?;
    if local {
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
    let plan = map::plan_doc(
        published.as_ref(),
        &d,
        &ev,
        map::stored_bytes(ctl).await?,
        link,
    );
    let stopped = if local {
        Vec::new()
    } else {
        gate::check(published.as_ref(), &d.map, &ev, &d.serials)
    };
    // apply's own reading: a drain no server reported on counts as unsettled
    let drained = map::drained_out(published.as_ref(), &d.map);
    let unsettled = match &published {
        Some(base) => map::settling(ctl, base).await?.for_change(&drained),
        None => Vec::new(),
    };
    let mut p = preview(
        published.as_ref(),
        &d,
        &plan,
        &stopped,
        &promoted,
        &unsettled,
    );
    p.draft_hash = fingerprint;
    Ok(p)
}

/// Signs and publishes `env`'s draft (the operator confirmed its preview): `map apply --yes`.
/// `planned` is the preview's [`Preview::draft_hash`] and is not optional: a window shows a
/// preview, waits for a person, and runs later, and the draft can change in between (another
/// window, a second operator). The run applies what was confirmed or nothing, and a request that
/// names no draft is no confirmation of one (REVIEW28 X-AR1-18, R14).
pub async fn apply(
    ctl: &Ctl,
    env: &str,
    link: u64,
    planned: Option<&str>,
) -> anyhow::Result<Action> {
    let Some(planned) = planned.filter(|h| !h.is_empty()) else {
        return Err(out::err(
            out::REFUSED,
            "map apply names no draft_hash: it publishes the draft its preview showed, so the request carries the preview's fingerprint",
        ));
    };
    let planned = Some(planned);
    let cluster = cluster_of(map::load_draft(env)?.as_ref());
    map::apply(
        ctl,
        env,
        &cluster,
        link,
        true,
        false,
        super::env::Env::of(env).is_dev(),
        planned,
    )
    .await
}

/// This computer's cluster-map key, which Apply signs with: whether there is one and its
/// generation, and whether it was just made.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct KeyState {
    pub present: bool,
    pub generation: Option<u32>,
    pub made: bool,
}

/// `env`'s cluster-map key in this computer's key store; with `create`, one is made when there
/// is none (`map key init`: the key, and its row in Turso the servers trust it by). That works for the
/// local cluster; for another one the answer is that the root key is needed and how to name its file.
/// Making a key may ask the operator (Touch ID, a password), so only a button does that.
pub async fn key(ctl: &Ctl, env: &str, create: bool) -> anyhow::Result<KeyState> {
    if create {
        let (k, made) = map::key_init(ctl, env).await?;
        return Ok(KeyState {
            present: true,
            generation: Some(k.gen),
            made,
        });
    }
    Ok(match map::own_card_checked(env)? {
        Some(card) => KeyState {
            present: true,
            generation: Some(card.gen),
            made: false,
        },
        None => KeyState::default(),
    })
}

/// How the data of `env` moves after a change: the local environment asks its nodes, any other
/// reads its servers' heartbeats.
pub async fn progress(ctl: &Ctl, env: &str) -> anyhow::Result<RebalanceDoc> {
    let cluster = cluster_of(map::load_draft(env)?.as_ref());
    super::rebalance::of_heartbeats(ctl, env, &cluster).await
}

#[cfg(test)]
#[path = "mapedit_tests.rs"]
mod tests;
