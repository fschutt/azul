//! What a map changes against the one before it, as the operator reads it before he signs.
//!
//! There is one list. `azctl map plan` writes it in sentences ([`Change`] prints itself), and the window puts
//! the same values into its own language, so neither of them leaves out what the other one shows.
//!
//! Every server does what a signed map says. A field that changes without a line here is an order that
//! nobody has read: a draft that adds a disk and also names another payments key must not speak of the disk
//! alone. That is why each type of the map is taken apart here field by field and never with `..`: a new
//! field does not compile before somebody has decided what the operator reads. The test
//! `every_field_of_the_map_that_changes_has_a_line_in_the_plan` changes each value of a map alone and wants
//! its line.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::net::SocketAddr;

use azinit::s3d::cluster::roster::has_to_agree;
use azinit::s3d::raft::Voters;
use azlin_proto::placement::map::{
    ClusterMap, Dc, DcId, Disk, DiskId, DiskState, Founding, GroupKey, GroupNumbers, KeyNumbers,
    PaymentsKey, Rule, Server, ServerId, ServerState, StorageClass, STANDARD,
};
use azlin_proto::placement::names::SignerId;
use azlin_proto::time::rfc3339;
use azlin_proto::units::{ByteSize, OperatorClock, UnixSecs};
use serde::{Deserialize, Serialize};

use super::pay_at::pay_at_words;
use super::same_content;
use super::sign_up::sign_up_words;
use super::time_servers::words_beside;
use crate::ctl::mapedit::RuleChoice;

/// The share of a disk that takes as much as its size says.
const FULL_SHARE: u32 = 1000;

/// One change of the draft against the published map, as values: `azctl` prints them as a sentence, the
/// window has a sentence of its own for each ("Add server s2 in dc1 with 12 disks (192 TB)").
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "change")]
pub enum Change {
    /// Nothing is published yet: this is the cluster's first map, placing by `rule`.
    FirstMap {
        cluster: String,
        operator: String,
        /// The beginning of the root key's name.
        root: String,
        rule: RuleChoice,
    },
    /// Who runs the cluster, as an app shows it.
    Operator { from: String, to: String },
    /// The placement rule changes, by which every chunk is spread today.
    Rule { from: RuleChoice, to: RuleChoice },
    /// The rule of another storage class changes.
    ClassRule {
        class: String,
        from: RuleChoice,
        to: RuleChoice,
    },
    /// A new storage class: a chunk is cut into `data` pieces, and `spare` ones more may be lost.
    ClassJoins {
        class: String,
        data: u8,
        spare: u8,
        rule: RuleChoice,
    },
    /// A storage class is no longer there.
    ClassLeaves { class: String },
    /// Other servers vote on what the cluster stores (`servers`: their names).
    Voters { servers: Vec<String> },
    /// The operator chose which servers may vote. None: every server.
    MayVote { servers: Vec<String> },
    /// The servers that apps ask first are others now.
    Seeds { servers: Vec<String> },
    /// A datacenter joins.
    DcJoins { name: String, metro: String },
    /// A datacenter is no longer there.
    DcLeaves { name: String },
    /// A server joins `dc` with `disks` disks of `bytes` in all.
    ServerJoins {
        name: String,
        dc: String,
        disks: usize,
        /// So many of them take data at once, without a test in the map before.
        ready: usize,
        bytes: u64,
        /// The key its receipts are checked with.
        key: String,
        /// The beginning of the name of the key it proves itself with.
        link: String,
        /// The beginning of the name of the key that secrets for it are sealed to.
        seal: String,
        /// Where the other servers reach it.
        address: String,
        /// Where an app reaches it.
        apps: String,
    },
    /// Every disk of a server that took data starts being emptied.
    ServerDrains { name: String },
    /// A server leaves the cluster: its disks go out.
    ServerLeaves {
        name: String,
        /// The servers that stay cannot change who votes without it, so it has to run on until they did.
        still_votes: bool,
    },
    /// A server that was removed shall come back. No server takes such a map.
    ServerReturns { name: String },
    /// A server is listed as removed, and the published map does not have it: its key never joins.
    ServerBarred { name: String, link: String },
    /// A server is no longer listed at all. No server takes such a map.
    ServerDropped { name: String },
    /// A disk joins, in `state`, and not together with its server.
    DiskJoins {
        disk: DiskId,
        server: String,
        bytes: u64,
        state: DiskState,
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
    /// A disk is no longer listed at all. No server takes such a map.
    DiskDropped { disk: DiskId, server: String },
    /// A key is trusted that was not in the map before. `key` is the beginning of its name, the one that
    /// the registry and a certificate have for it.
    KeyJoins {
        of: KeyUse,
        key: String,
        trusted: TrustedFor,
    },
    /// A key is trusted for another time than before.
    KeyDates {
        of: KeyUse,
        key: String,
        was: TrustedFor,
        trusted: TrustedFor,
    },
    /// A key is no longer in the map.
    KeyLeaves { of: KeyUse, key: String },
    /// Any other value: what it belongs to, which one it is, and what it was. None: there is no value.
    Value {
        of: MapPart,
        field: MapField,
        from: Option<String>,
        to: Option<String>,
    },
    /// The map says the same in another order.
    Order,
}

/// What a key of the map is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "use")]
pub enum KeyUse {
    /// It certifies the keys that sign the credentials of this metadata group.
    Identity { group: u16 },
    /// It signs what a customer has paid for.
    Payments,
}

/// The time a key of the map counts for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrustedFor {
    /// The first second.
    pub from: UnixSecs<OperatorClock>,
    /// The first second after it; none while the key has no end.
    pub until: Option<UnixSecs<OperatorClock>>,
}

/// What a [`Change::Value`] belongs to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "part")]
pub enum MapPart {
    /// The map as a whole.
    Map,
    Class {
        name: String,
    },
    Dc {
        name: String,
    },
    Server {
        name: String,
    },
    Disk {
        disk: DiskId,
        server: String,
    },
    /// A metadata group.
    Group {
        group: u16,
    },
}

/// Which value a [`Change::Value`] is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MapField {
    /// The cluster's name.
    Cluster,
    /// The root key.
    Root,
    /// The formats that servers may write.
    Formats,
    /// The placement function.
    Placement,
    /// Into how many groups the chunks fall, as a power of two.
    GroupBits,
    /// How many servers vote.
    VoteCount,
    /// How many servers have to say that they hold their part before an app calls a file stored.
    Receipts,
    /// How somebody gets an account: `paid`, `invited`, or what a free account has.
    SignUp,
    /// Where somebody pays: a site, or `nobody`.
    PayAt,
    /// Whom the servers ask for the time. Of two lists: the servers that the other one lacks.
    TimeServers,
    /// Pieces with data and spare ones, `4 + 2`.
    Pieces,
    /// Whether every datacenter takes the same share, whatever its size (`yes`, `no`).
    EveryDc,
    /// The same for the servers of a datacenter.
    EveryServer,
    Name,
    /// The region a datacenter is in.
    Metro,
    /// The datacenter a server stands in.
    Datacenter,
    /// The key a server's receipts are checked with.
    Key,
    /// The key a server proves itself with on a connection.
    LinkKey,
    /// The key that secrets for a server are sealed to.
    BoxKey,
    /// Where the other servers reach it.
    Address,
    /// Where an app reaches it.
    AppAddress,
    /// The server a disk is in.
    Server,
    /// The mark by which a server finds its disk.
    Tag,
    Capacity,
    /// The highest number an identity key of the group got.
    IdentityGivenOut,
    /// The lowest number of an identity key that may still sign.
    IdentitySignsFrom,
    /// The same two for the keys that sign credentials.
    CredentialGivenOut,
    CredentialSignsFrom,
}

/// The changes of `draft` against `published`, a line each: what the whole cluster goes by first, then the
/// datacenters, the servers and the disks, then the keys. A new server's disks are in its own line, and so
/// are those of a server that is emptied or leaves as a whole.
pub fn changes(published: Option<&ClusterMap>, draft: &ClusterMap) -> Vec<Change> {
    if let Some(old) = published {
        return Diff::between(old, draft).lines(Vec::new());
    }
    // A first map is compared with an empty one, so whatever it says beyond its name is a line too.
    let rule = RuleChoice::of(draft.rule());
    let empty = ClusterMap::first(Founding {
        cluster: &draft.cluster,
        operator: &draft.operator,
        root: draft.root,
        rule: rule.rule(),
        created_at: draft.created_at,
    });
    Diff::between(&empty, draft).lines(vec![Change::FirstMap {
        cluster: draft.cluster.clone(),
        operator: draft.operator.clone(),
        root: short(&draft.root.to_string()),
        rule,
    }])
}

/// The first digits of a name of 96: enough to tell two keys apart, and to compare with what another
/// screen shows.
fn short(name: &str) -> String {
    name.chars().take(16).collect()
}

/// A text, and no value when it is empty.
fn text(value: &str) -> Option<String> {
    (!value.is_empty()).then(|| value.to_string())
}

fn shown(value: impl ToString) -> Option<String> {
    Some(value.to_string())
}

fn yes_or_no(value: bool) -> Option<String> {
    shown(if value { "yes" } else { "no" })
}

fn addresses(all: &[SocketAddr]) -> String {
    let all: Vec<String> = all.iter().map(SocketAddr::to_string).collect();
    all.join(", ")
}

fn bytes_of(capacity_gb: u32) -> u64 {
    ByteSize::gb(u64::from(capacity_gb)).get()
}

/// What each thing is called in the lines: its name, and its number as well when another one has the same.
fn labels<'n>(all: impl Iterator<Item = (u32, &'n str)>) -> BTreeMap<u32, String> {
    let names: BTreeMap<u32, &str> = all.collect();
    let mut times: BTreeMap<&str, usize> = BTreeMap::new();
    for name in names.values() {
        *times.entry(*name).or_insert(0) += 1;
    }
    names
        .into_iter()
        .map(|(id, name)| {
            let alone = !name.trim().is_empty() && times.get(name) == Some(&1);
            let label = if alone {
                name.to_string()
            } else {
                format!("{name} ({id})")
            };
            (id, label)
        })
        .collect()
}

/// Whether the servers that stay need `server`, which leaves with `new`, to change the Raft voters: they are
/// no majority of the voters that `old` names. The servers judge it by the same rule ([`has_to_agree`]) and
/// by the voters that Raft holds.
fn still_votes(old: &ClusterMap, new: &ClusterMap, server: ServerId) -> bool {
    let voted = old.voting().into_iter().map(u64::from).collect();
    let stay = new.members().map(|s| u64::from(s.id)).collect();
    has_to_agree(u64::from(server), &Voters::Are(vec![voted]), &stay)
}

/// A key of the map: what it is for, its name and its time.
#[derive(Clone, Copy, PartialEq, Eq)]
struct TrustedKey {
    of: KeyUse,
    key: SignerId,
    trusted: TrustedFor,
}

fn trusted_keys(groups: &[GroupKey], payments: &[PaymentsKey]) -> Vec<TrustedKey> {
    let identity = groups.iter().map(|one| {
        let GroupKey {
            group,
            key,
            from,
            until,
        } = one;
        TrustedKey {
            of: KeyUse::Identity { group: *group },
            key: key.signer_id(),
            trusted: TrustedFor {
                from: UnixSecs::new(*from),
                until: until.map(UnixSecs::new),
            },
        }
    });
    let paid = payments.iter().map(|one| {
        let PaymentsKey { key, from, until } = one;
        TrustedKey {
            of: KeyUse::Payments,
            key: key.signer_id(),
            trusted: TrustedFor {
                from: UnixSecs::new(*from),
                until: until.map(UnixSecs::new),
            },
        }
    });
    identity.chain(paid).collect()
}

/// The four numbers of a group; no value when the map has none for it.
fn numbers(of: Option<&GroupNumbers>) -> [(MapField, Option<String>); 4] {
    let two = |keys: &KeyNumbers| {
        let KeyNumbers {
            given_out,
            signs_from,
        } = keys;
        (shown(given_out), shown(signs_from))
    };
    let (identity, credential) = match of {
        None => ((None, None), (None, None)),
        Some(GroupNumbers {
            group: _,
            identity,
            credential,
        }) => (two(identity), two(credential)),
    };
    [
        (MapField::IdentityGivenOut, identity.0),
        (MapField::IdentitySignsFrom, identity.1),
        (MapField::CredentialGivenOut, credential.0),
        (MapField::CredentialSignsFrom, credential.1),
    ]
}

/// The servers whose own line speaks for their disks too.
#[derive(Default)]
struct SpokenFor {
    joined: BTreeSet<ServerId>,
    drained: BTreeSet<ServerId>,
    left: BTreeSet<ServerId>,
}

/// Whether the line of a server that joins counts a disk in this state.
fn is_counted(state: DiskState) -> bool {
    match state {
        DiskState::New | DiskState::BurnIn | DiskState::In => true,
        DiskState::Draining | DiskState::Out => false,
    }
}

/// The two maps, what things are called in them, and the lines so far.
struct Diff<'m> {
    old: &'m ClusterMap,
    new: &'m ClusterMap,
    old_disks: BTreeMap<DiskId, &'m Disk>,
    servers: BTreeMap<ServerId, String>,
    dcs: BTreeMap<DcId, String>,
    out: Vec<Change>,
}

impl<'m> Diff<'m> {
    fn between(old: &'m ClusterMap, new: &'m ClusterMap) -> Diff<'m> {
        // the names of the new map; a thing that it does not have any more keeps its old one
        let servers = old.servers.iter().chain(&new.servers);
        let dcs = old.dcs.iter().chain(&new.dcs);
        Diff {
            old,
            new,
            old_disks: old.disks.iter().map(|k| (k.id, k)).collect(),
            servers: labels(servers.map(|s| (s.id, s.name.as_str()))),
            dcs: labels(dcs.map(|d| (d.id, d.name.as_str()))),
            out: Vec::new(),
        }
    }

    fn lines(mut self, first: Vec<Change>) -> Vec<Change> {
        let (old, new) = (self.old, self.new);
        self.out = first;
        let ClusterMap {
            cluster,
            operator,
            root,
            // these three are others in every map: the plan's first line has the number
            epoch: _,
            prev: _,
            created_at: _,
            cluster_version,
            placement_version,
            pg_bits,
            // [`Diff::classes`] takes these apart
            classes: _,
            dcs,
            servers,
            disks,
            // [`Diff::votes`]
            voters: _,
            receipts_needed,
            meta_eligible,
            groups,
            key_numbers,
            payments,
            sign_up,
            pay_at,
            time_servers,
            seeds,
        } = new;
        if old.operator != *operator {
            self.out.push(Change::Operator {
                from: old.operator.clone(),
                to: operator.clone(),
            });
        }
        self.classes();
        self.votes(meta_eligible);
        if old.seeds != *seeds {
            let servers = self.names(seeds);
            self.out.push(Change::Seeds { servers });
        }
        self.whole_map(&[
            (MapField::Cluster, text(&old.cluster), text(cluster)),
            (
                MapField::Formats,
                shown(old.cluster_version),
                shown(cluster_version),
            ),
            (
                MapField::Placement,
                shown(old.placement_version),
                shown(placement_version),
            ),
            (MapField::GroupBits, shown(old.pg_bits), shown(pg_bits)),
            (
                MapField::Receipts,
                shown(old.receipts_needed),
                shown(receipts_needed),
            ),
            (
                MapField::SignUp,
                Some(sign_up_words(&old.sign_up)),
                Some(sign_up_words(sign_up)),
            ),
            (
                MapField::PayAt,
                Some(pay_at_words(&old.pay_at)),
                Some(pay_at_words(pay_at)),
            ),
            (
                MapField::TimeServers,
                words_beside(&old.time_servers, time_servers),
                words_beside(time_servers, &old.time_servers),
            ),
        ]);
        self.name_of_a_key(
            &MapPart::Map,
            MapField::Root,
            &old.root.to_string(),
            &root.to_string(),
        );
        self.datacenters(dcs);
        let spoken_for = self.all_servers(servers);
        self.all_disks(disks, &spoken_for);
        self.keys(groups, payments);
        self.key_numbers(key_numbers);
        if self.out.is_empty() && !same_content(old, new) {
            self.out.push(Change::Order);
        }
        self.out
    }

    /// A line when the value is another one.
    fn value(&mut self, of: &MapPart, field: MapField, from: Option<String>, to: Option<String>) {
        if from != to {
            self.out.push(Change::Value {
                of: of.clone(),
                field,
                from,
                to,
            });
        }
    }

    fn whole_map(&mut self, values: &[(MapField, Option<String>, Option<String>)]) {
        for (field, from, to) in values {
            self.value(&MapPart::Map, *field, from.clone(), to.clone());
        }
    }

    /// The same for the name of a key: its beginning, and all of it when two names begin alike.
    fn name_of_a_key(&mut self, of: &MapPart, field: MapField, from: &str, to: &str) {
        let (mut was, mut is) = (short(from), short(to));
        if was == is {
            (was, is) = (from.to_string(), to.to_string());
        }
        self.value(of, field, Some(was), Some(is));
    }

    fn server_name(&self, id: ServerId) -> String {
        self.servers
            .get(&id)
            .cloned()
            .unwrap_or_else(|| id.to_string())
    }

    fn dc_name(&self, id: DcId) -> String {
        self.dcs.get(&id).cloned().unwrap_or_else(|| id.to_string())
    }

    fn names(&self, ids: &[ServerId]) -> Vec<String> {
        ids.iter().map(|id| self.server_name(*id)).collect()
    }

    fn classes(&mut self) {
        let (old, new) = (self.old, self.new);
        for class in new.classes.iter() {
            let StorageClass { name, k, m, rule } = class;
            let of = MapPart::Class { name: name.clone() };
            let Some(was) = old.classes.iter().find(|c| c.name == *name) else {
                let choice = RuleChoice::of(*rule);
                self.out.push(Change::ClassJoins {
                    class: name.clone(),
                    data: *k,
                    spare: *m,
                    rule: choice,
                });
                self.even_shares(&of, choice.rule(), *rule);
                continue;
            };
            let pieces = |k: u8, m: u8| shown(format!("{k} + {m}"));
            self.value(&of, MapField::Pieces, pieces(was.k, was.m), pieces(*k, *m));
            let (from, to) = (RuleChoice::of(was.rule), RuleChoice::of(*rule));
            if from != to {
                self.out.push(if name == STANDARD {
                    Change::Rule { from, to }
                } else {
                    Change::ClassRule {
                        class: name.clone(),
                        from,
                        to,
                    }
                });
            }
            self.even_shares(&of, was.rule, *rule);
        }
        for was in old.classes.iter() {
            if !new.classes.iter().any(|c| c.name == was.name) {
                self.out.push(Change::ClassLeaves {
                    class: was.name.clone(),
                });
            }
        }
    }

    /// The two switches of a rule that has no name. A named rule says them with its name.
    fn even_shares(&mut self, of: &MapPart, was: Rule, is: Rule) {
        let named = |rule: Rule| !matches!(RuleChoice::of(rule), RuleChoice::Custom { .. });
        if named(was) && named(is) {
            return;
        }
        let Rule {
            // the line about the rule has both limits
            max_per_dc: _,
            max_per_server: _,
            whole_dc,
            whole_server,
        } = is;
        self.value(
            of,
            MapField::EveryDc,
            yes_or_no(was.whole_dc),
            yes_or_no(whole_dc),
        );
        self.value(
            of,
            MapField::EveryServer,
            yes_or_no(was.whole_server),
            yes_or_no(whole_server),
        );
    }

    fn votes(&mut self, eligible: &[ServerId]) {
        let (old, new) = (self.old, self.new);
        let votes = new.voting();
        let others = votes != old.voting();
        if others {
            let servers = self.names(&votes);
            self.out.push(Change::Voters { servers });
        }
        let (was, is) = (old.voters.count(), new.voters.count());
        // "3 servers vote from now on" has the number as well
        if !(others && votes.len() == is) {
            self.value(&MapPart::Map, MapField::VoteCount, shown(was), shown(is));
        }
        if old.meta_eligible != eligible {
            let servers = self.names(eligible);
            self.out.push(Change::MayVote { servers });
        }
    }

    fn datacenters(&mut self, dcs: &[Dc]) {
        let old = self.old;
        for dc in dcs {
            let Dc { id, name, metro } = dc;
            let label = self.dc_name(*id);
            let Some(was) = old.dc(*id) else {
                self.out.push(Change::DcJoins {
                    name: label,
                    metro: metro.clone(),
                });
                continue;
            };
            let of = MapPart::Dc { name: label };
            self.value(&of, MapField::Name, text(&was.name), text(name));
            self.value(&of, MapField::Metro, text(&was.metro), text(metro));
        }
        for was in &old.dcs {
            if !dcs.iter().any(|d| d.id == was.id) {
                let name = self.dc_name(was.id);
                self.out.push(Change::DcLeaves { name });
            }
        }
    }

    fn all_servers(&mut self, servers: &[Server]) -> SpokenFor {
        let old = self.old;
        let mut spoken_for = SpokenFor::default();
        for server in servers {
            match old.server(server.id) {
                Some(was) => self.kept_server(was, server, &mut spoken_for),
                None => self.new_server(server, &mut spoken_for),
            }
        }
        for was in &old.servers {
            if !servers.iter().any(|s| s.id == was.id) {
                let name = self.server_name(was.id);
                self.out.push(Change::ServerDropped { name });
            }
        }
        spoken_for
    }

    fn new_server(&mut self, server: &Server, spoken_for: &mut SpokenFor) {
        let Server {
            id,
            dc,
            name: _,
            sign_pubkey,
            link,
            seal,
            state,
            cluster_addr,
            udp,
        } = server;
        let (name, link) = (self.server_name(*id), short(&link.to_string()));
        match state {
            ServerState::Removed => self.out.push(Change::ServerBarred { name, link }),
            ServerState::Member => {
                let disks: Vec<&Disk> = self
                    .new
                    .disks_of(*id)
                    .filter(|k| is_counted(k.state))
                    .collect();
                let line = Change::ServerJoins {
                    name,
                    dc: self.dc_name(*dc),
                    disks: disks.len(),
                    ready: disks.iter().filter(|k| k.state == DiskState::In).count(),
                    bytes: disks
                        .iter()
                        .map(|k| bytes_of(k.capacity_gb))
                        .fold(0, u64::saturating_add),
                    key: sign_pubkey.clone(),
                    link,
                    seal: short(&seal.to_string()),
                    address: cluster_addr.clone(),
                    apps: addresses(udp),
                };
                self.out.push(line);
                spoken_for.joined.insert(*id);
            }
        }
    }

    fn kept_server(&mut self, was: &Server, is: &Server, spoken_for: &mut SpokenFor) {
        let Server {
            id,
            dc,
            name,
            sign_pubkey,
            link,
            seal,
            state,
            cluster_addr,
            udp,
        } = is;
        let label = self.server_name(*id);
        match (was.state, state) {
            (ServerState::Member, ServerState::Removed) => {
                let line = Change::ServerLeaves {
                    name: label.clone(),
                    still_votes: still_votes(self.old, self.new, *id),
                };
                self.out.push(line);
                spoken_for.left.insert(*id);
            }
            (ServerState::Removed, ServerState::Member) => self.out.push(Change::ServerReturns {
                name: label.clone(),
            }),
            (ServerState::Member, ServerState::Member) => {
                if self.is_emptied(*id) {
                    self.out.push(Change::ServerDrains {
                        name: label.clone(),
                    });
                    spoken_for.drained.insert(*id);
                }
            }
            (ServerState::Removed, ServerState::Removed) => {}
        }
        let of = MapPart::Server { name: label };
        self.value(&of, MapField::Name, text(&was.name), text(name));
        let places = (self.dc_name(was.dc), self.dc_name(*dc));
        self.value(&of, MapField::Datacenter, Some(places.0), Some(places.1));
        self.value(
            &of,
            MapField::Key,
            text(&was.sign_pubkey),
            text(sign_pubkey),
        );
        self.name_of_a_key(
            &of,
            MapField::LinkKey,
            &was.link.to_string(),
            &link.to_string(),
        );
        self.name_of_a_key(
            &of,
            MapField::BoxKey,
            &was.seal.to_string(),
            &seal.to_string(),
        );
        self.value(
            &of,
            MapField::Address,
            text(&was.cluster_addr),
            text(cluster_addr),
        );
        self.value(
            &of,
            MapField::AppAddress,
            text(&addresses(&was.udp)),
            text(&addresses(udp)),
        );
    }

    /// Whether each disk of the server that is not out is emptied from now on, one that took data among them.
    fn is_emptied(&self, server: ServerId) -> bool {
        let live: Vec<&Disk> = self
            .new
            .disks_of(server)
            .filter(|k| k.state != DiskState::Out)
            .collect();
        let took_data = |k: &&Disk| {
            self.old_disks
                .get(&k.id)
                .is_some_and(|was| was.state == DiskState::In)
        };
        live.iter().all(|k| k.state == DiskState::Draining) && live.iter().any(took_data)
    }

    fn all_disks(&mut self, disks: &[Disk], spoken_for: &SpokenFor) {
        for disk in disks {
            match self.old_disks.get(&disk.id).copied() {
                Some(was) => self.kept_disk(was, disk, spoken_for),
                None => self.new_disk(disk, spoken_for),
            }
        }
        let listed: BTreeSet<DiskId> = disks.iter().map(|k| k.id).collect();
        for was in &self.old.disks {
            if !listed.contains(&was.id) {
                let server = self.server_name(was.server);
                self.out.push(Change::DiskDropped {
                    disk: was.id,
                    server,
                });
            }
        }
    }

    fn new_disk(&mut self, disk: &Disk, spoken_for: &SpokenFor) {
        let Disk {
            id,
            server,
            // its server made it from the serial, with a key that nobody else has: it says nothing to a reader
            tag: _,
            capacity_gb,
            state,
            weight_milli,
        } = disk;
        if !(spoken_for.joined.contains(server) && is_counted(*state)) {
            let line = Change::DiskJoins {
                disk: *id,
                server: self.server_name(*server),
                bytes: bytes_of(*capacity_gb),
                state: *state,
            };
            self.out.push(line);
        }
        self.share(*id, *server, FULL_SHARE, *weight_milli);
    }

    fn kept_disk(&mut self, was: &Disk, is: &Disk, spoken_for: &SpokenFor) {
        let Disk {
            id,
            server,
            tag,
            capacity_gb,
            state,
            weight_milli,
        } = is;
        let of = MapPart::Disk {
            disk: *id,
            server: self.server_name(*server),
        };
        let places = (self.server_name(was.server), self.server_name(*server));
        self.value(&of, MapField::Server, Some(places.0), Some(places.1));
        self.value(&of, MapField::Tag, text(&was.tag), text(tag));
        let size = |gb: u32| shown(format!("{gb} GB"));
        self.value(
            &of,
            MapField::Capacity,
            size(was.capacity_gb),
            size(*capacity_gb),
        );
        // a server that is emptied: its disks go to draining, and those without data go out
        let emptied = spoken_for.drained.contains(server)
            && matches!(
                (was.state, state),
                (DiskState::In, DiskState::Draining)
                    | (DiskState::New | DiskState::BurnIn, DiskState::Out)
            );
        let left = spoken_for.left.contains(server) && *state == DiskState::Out;
        if was.state != *state && !emptied && !left {
            let line = Change::DiskState {
                disk: *id,
                server: self.server_name(*server),
                from: was.state,
                to: *state,
            };
            self.out.push(line);
        }
        self.share(*id, *server, was.weight_milli, *weight_milli);
    }

    fn share(&mut self, disk: DiskId, server: ServerId, from: u32, to: u32) {
        if from != to {
            let server = self.server_name(server);
            self.out.push(Change::DiskShare {
                disk,
                server,
                from,
                to,
            });
        }
    }

    fn keys(&mut self, groups: &[GroupKey], payments: &[PaymentsKey]) {
        let was = trusted_keys(&self.old.groups, &self.old.payments);
        let is = trusted_keys(groups, payments);
        let same = |a: &TrustedKey, b: &TrustedKey| a.of == b.of && a.key == b.key;
        for now in &is {
            let TrustedKey { of, key, trusted } = *now;
            let key = short(&key.to_string());
            match was.iter().find(|before| same(before, now)) {
                None => self.out.push(Change::KeyJoins { of, key, trusted }),
                Some(before) if before.trusted != trusted => self.out.push(Change::KeyDates {
                    of,
                    key,
                    was: before.trusted,
                    trusted,
                }),
                Some(_) => {}
            }
        }
        for before in &was {
            if !is.iter().any(|now| same(before, now)) {
                self.out.push(Change::KeyLeaves {
                    of: before.of,
                    key: short(&before.key.to_string()),
                });
            }
        }
    }

    fn key_numbers(&mut self, is: &[GroupNumbers]) {
        let was = &self.old.key_numbers;
        let groups: BTreeSet<u16> = was.iter().chain(is).map(|n| n.group).collect();
        for group in groups {
            let of = MapPart::Group { group };
            let find = |all: &[GroupNumbers]| numbers(all.iter().find(|n| n.group == group));
            for ((field, from), (_, to)) in find(was).into_iter().zip(find(is)) {
                self.value(&of, field, from, to);
            }
        }
    }
}

// ---- the lines in words -----------------------------------------------------------------------------

/// A rule as a plan names it; one without a name says its limits.
fn rule_words(rule: RuleChoice) -> String {
    match rule {
        RuleChoice::Custom { per_server, per_dc } => {
            format!("custom (at most {per_server} pieces on a server, {per_dc} in a datacenter)")
        }
        RuleChoice::OneServer
        | RuleChoice::ThreeServers
        | RuleChoice::ThreeDcsOneServer
        | RuleChoice::ThreeDcsTwoServers
        | RuleChoice::ThreeDcs
        | RuleChoice::ManyDcs => rule.name().to_string(),
    }
}

fn value_words(value: Option<&String>) -> &str {
    value.map_or("none", String::as_str)
}

impl fmt::Display for TrustedFor {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        let from = rfc3339(self.from.get());
        match self.until {
            None => write!(out, "from {from} on"),
            Some(until) => write!(out, "from {from} until {}", rfc3339(until.get())),
        }
    }
}

impl fmt::Display for KeyUse {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            KeyUse::Identity { group } => write!(out, "identity key of metadata group {group}"),
            KeyUse::Payments => out.write_str("payments key"),
        }
    }
}

impl fmt::Display for MapPart {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            MapPart::Map => out.write_str("the cluster"),
            MapPart::Class { name } => write!(out, "storage class {name}"),
            MapPart::Dc { name } => write!(out, "datacenter {name}"),
            MapPart::Server { name } => write!(out, "server {name}"),
            MapPart::Disk { disk, server } => write!(out, "disk {disk} on {server}"),
            MapPart::Group { group } => write!(out, "metadata group {group}"),
        }
    }
}

impl fmt::Display for MapField {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(match self {
            MapField::Cluster | MapField::Name => "name",
            MapField::Root => "root key",
            MapField::Formats => "version of the formats",
            MapField::Placement => "version of the placement",
            MapField::GroupBits => "number of placement groups, as a power of two,",
            MapField::VoteCount => "number of votes",
            MapField::Receipts => "servers that confirm a file",
            MapField::SignUp => "way to an account",
            MapField::PayAt => "site for paying",
            MapField::TimeServers => "list of time servers",
            MapField::Pieces => "pieces with data and spare ones",
            MapField::EveryDc => "even share for each datacenter",
            MapField::EveryServer => "even share for each server of a datacenter",
            MapField::Metro => "region",
            MapField::Datacenter => "datacenter",
            MapField::Key => "key",
            MapField::LinkKey => "key for links",
            MapField::BoxKey => "key for secrets",
            MapField::Address => "address",
            MapField::AppAddress => "address for apps",
            MapField::Server => "server",
            MapField::Tag => "tag",
            MapField::Capacity => "size",
            MapField::IdentityGivenOut => "highest number of an identity key",
            MapField::IdentitySignsFrom => "lowest identity key that may sign",
            MapField::CredentialGivenOut => "highest number of a credential key",
            MapField::CredentialSignsFrom => "lowest credential key that may sign",
        })
    }
}

impl fmt::Display for Change {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        let size = |bytes: &u64| ByteSize::new(*bytes).si();
        match self {
            Change::FirstMap {
                cluster,
                operator,
                root,
                rule,
            } => write!(
                out,
                "the first epoch of cluster {cluster}, run by {operator}, root key {root}, rule {}",
                rule_words(*rule)
            ),
            Change::Operator { from, to } => write!(out, "run by {from} -> {to}"),
            Change::Rule { from, to } => {
                write!(out, "rule {} -> {}", rule_words(*from), rule_words(*to))
            }
            Change::ClassRule { class, from, to } => write!(
                out,
                "storage class {class}: rule {} -> {}",
                rule_words(*from),
                rule_words(*to)
            ),
            Change::ClassJoins {
                class,
                data,
                spare,
                rule,
            } => write!(
                out,
                "storage class {class} joins: {data} + {spare} pieces, rule {}",
                rule_words(*rule)
            ),
            Change::ClassLeaves { class } => {
                write!(out, "storage class {class} is no longer there")
            }
            Change::Voters { servers } => match servers.as_slice() {
                [] => out.write_str("no server votes from now on"),
                [one] => write!(out, "server {one} votes from now on, alone"),
                more => write!(
                    out,
                    "{} servers vote from now on: {}",
                    more.len(),
                    more.join(", ")
                ),
            },
            Change::MayVote { servers } => match servers.as_slice() {
                [] => out.write_str("every server may be chosen to vote"),
                some => write!(out, "only these may be chosen to vote: {}", some.join(", ")),
            },
            Change::Seeds { servers } => match servers.as_slice() {
                [] => out.write_str("apps are told no server to ask first"),
                some => write!(out, "apps ask first: server {}", some.join(", ")),
            },
            Change::DcJoins { name, metro } if metro.is_empty() => {
                write!(out, "datacenter {name} joins")
            }
            Change::DcJoins { name, metro } => {
                write!(out, "datacenter {name} joins, region {metro}")
            }
            Change::DcLeaves { name } => write!(out, "datacenter {name} is no longer there"),
            Change::ServerJoins {
                name,
                dc,
                disks,
                ready,
                bytes,
                key,
                link,
                seal,
                address,
                apps,
            } => {
                write!(
                    out,
                    "server {name} joins in {dc} with {disks} disks ({})",
                    size(bytes)
                )?;
                if *ready > 0 {
                    write!(out, ", {ready} of them take data at once")?;
                }
                write!(
                    out,
                    "; its key is {key}, its key for links {link}, its key for secrets {seal}, its address {address}, for apps {apps}"
                )
            }
            Change::ServerDrains { name } => {
                write!(out, "server {name} is emptied: all its disks are draining")
            }
            Change::ServerLeaves { name, still_votes } => write!(
                out,
                "server {name} is removed: {}",
                if *still_votes {
                    "if it still runs and was not replaced, leave it on until the Raft voters are changed, the servers that stay are no majority without it"
                } else {
                    "the others let it in no more"
                }
            ),
            Change::ServerReturns { name } => {
                write!(out, "server {name} was removed and shall come back")
            }
            Change::ServerBarred { name, link } => write!(
                out,
                "server {name} is listed as removed: its key for links {link} is never let in"
            ),
            Change::ServerDropped { name } => write!(out, "server {name} is no longer listed"),
            Change::DiskJoins {
                disk,
                server,
                bytes,
                state,
            } => write!(
                out,
                "disk {disk} on {server} ({}) joins as {}",
                size(bytes),
                state.as_str()
            ),
            Change::DiskState {
                disk,
                server,
                from,
                to,
            } => write!(
                out,
                "disk {disk} on {server}: {} -> {}",
                from.as_str(),
                to.as_str()
            ),
            Change::DiskShare {
                disk,
                server,
                from,
                to,
            } => write!(out, "disk {disk} on {server}: weight {from} -> {to}"),
            Change::DiskDropped { disk, server } => {
                write!(out, "disk {disk} on {server} is no longer listed")
            }
            Change::KeyJoins { of, key, trusted } => {
                write!(out, "a new {of} ({key}), trusted {trusted}")
            }
            Change::KeyDates {
                of,
                key,
                was,
                trusted,
            } => write!(out, "{of} ({key}): trusted {was} -> {trusted}"),
            Change::KeyLeaves { of, key } => {
                write!(out, "{of} ({key}) is no longer in the map")
            }
            Change::Value {
                of,
                field,
                from,
                to,
            } => write!(
                out,
                "{of}: its {field} changes from {} to {}",
                value_words(from.as_ref()),
                value_words(to.as_ref())
            ),
            Change::Order => out.write_str("the same as before, in another order"),
        }
    }
}

#[cfg(test)]
#[path = "changes_tests.rs"]
mod tests;
