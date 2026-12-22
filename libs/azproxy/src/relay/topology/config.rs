//! The file `topology.toml`: the servers behind one alias of a site, and the rules between them.
//!
//! ```toml
//! kind = "replicas"          # single, replicas, multi-primary, sharded
//! epoch = 3                  # goes up by one with every change; a file with a lower number is not taken
//! max_lag_s = 5              # a replica that is further behind is not read
//! own_writes_s = 10          # how long a visitor reads the primary after a write when the servers do not tell their position
//!
//! [[node]]
//! name = "db1"
//! role = "primary"           # primary, replica, member (multi-primary), router (the one endpoint of a sharded database)
//! address = "mysql://shop@db1.example.org:3306/shop"   # never with a password
//! secret_name = "DB1_PASSWORD"                         # the name of the secret that holds the password (libSQL: the token)
//! tls = "verify-system"
//! ```
//!
//! A sharded site adds `shard = "a"` to each server, `shard_claim = "tenant"` and/or `[[shard_arg]]` (handle, slot), and
//! `[[shard_map]]` (shard, from, to): the key is hashed to a bucket from 0 to 1023 and the map gives every bucket to one shard.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

use azdrive_cli::tools::perm;
use azlin_sdt::tomlite::{self, Table, Value};
use azul_crypto::hash::{self, HashRole};

use crate::{
    relay::{
        backend::{is_loopback_host, BackendKind, DbAddress, TlsMode},
        store::valid_secret_name,
    },
    sqlgate::allowlist::toml_string,
};

/// The name of the file in the relay folder of a site.
pub const FILE: &str = "topology.toml";
/// The highest epoch that is read, so that the next one always fits.
const MAX_EPOCH: u64 = 1_000_000_000_000;
/// The most servers of one site.
pub const MAX_NODES: usize = 16;
/// The fewest servers of a multi-primary cluster: with two, one cut link leaves no majority.
pub const MIN_MEMBERS: usize = 3;
/// The number of buckets that shard keys are hashed to.
pub const BUCKETS: u16 = 1024;
/// The most statements that name an argument as shard key.
pub const MAX_SHARD_ARGS: usize = 2_000;
/// The most ranges of the shard map.
pub const MAX_RANGES: usize = 1_024;
const MAX_FILE_BYTES: u64 = 512 * 1024;

/// How the servers of a site stand to each other.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kind {
    #[default]
    Single,
    Replicas,
    MultiPrimary,
    Sharded,
}

impl Kind {
    pub const ALL: [Kind; 4] = [Kind::Single, Kind::Replicas, Kind::MultiPrimary, Kind::Sharded];

    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Kind::Single => "single",
            Kind::Replicas => "replicas",
            Kind::MultiPrimary => "multi-primary",
            Kind::Sharded => "sharded",
        }
    }

    #[must_use]
    pub fn from_word(word: &str) -> Option<Kind> {
        Kind::ALL.into_iter().find(|kind| kind.word() == word)
    }
}

/// What one server is for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Role {
    /// Takes the writes (of its shard).
    #[default]
    Primary,
    /// Follows a primary and is read.
    Replica,
    /// One of the equal servers of a multi-primary cluster.
    Member,
    /// The endpoint of a sharded database that finds the shard itself (Vitess, a coordinator): statements without a key go there.
    Router,
}

impl Role {
    pub const ALL: [Role; 4] = [Role::Primary, Role::Replica, Role::Member, Role::Router];

    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Role::Primary => "primary",
            Role::Replica => "replica",
            Role::Member => "member",
            Role::Router => "router",
        }
    }

    #[must_use]
    pub fn from_word(word: &str) -> Option<Role> {
        Role::ALL.into_iter().find(|role| role.word() == word)
    }
}

/// One server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Node {
    pub name: String,
    pub role: Role,
    /// The shard it belongs to; empty when the site is not sharded, and for a router.
    pub shard: String,
    /// Where it is and who signs in, as `mysql://USER@HOST:PORT/DATABASE` or `libsql://HOST`; never the password.
    pub address: String,
    /// The name of the secret that holds the password, or the token of libSQL.
    pub secret_name: String,
    pub tls: TlsMode,
    /// For a replica that was the primary: the epoch of the switch that ended that; 0 for any other server.
    pub former: u64,
}

impl Node {
    /// A primary with TLS that is checked against the roots of the system.
    #[must_use]
    pub fn new(name: &str, address: &str, secret_name: &str) -> Node {
        Node { name: name.to_string(), role: Role::Primary, shard: String::new(), address: address.to_string(), secret_name: secret_name.to_string(), tls: TlsMode::VerifySystem, former: 0 }
    }

    /// Whether `address` is the database of this server: the usual port can be left out, and a host is the same in capital letters.
    #[must_use]
    pub fn is_at(&self, address: &str) -> bool {
        match (DbAddress::parse(self.engine(), &self.address), DbAddress::parse(self.engine(), address)) {
            (Ok(mine), Ok(other)) => mine.host.eq_ignore_ascii_case(&other.host) && (mine.port, mine.user, mine.database) == (other.port, other.user, other.database),
            _ => self.address == address,
        }
    }

    /// The kind of database, by the scheme of the address.
    #[must_use]
    pub fn engine(&self) -> BackendKind {
        if self.address.starts_with("libsql:") {
            BackendKind::LibSql
        } else {
            BackendKind::MySql
        }
    }
}

/// The buckets from `from` to `to` (both included) belong to `shard`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Range {
    pub shard: String,
    pub from: u16,
    pub to: u16,
}

/// The servers of a site and their rules.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Topology {
    pub kind: Kind,
    pub epoch: u64,
    pub max_lag_s: u64,
    pub own_writes_s: u64,
    pub nodes: Vec<Node>,
    /// The claim of the visitor's token that holds the shard key.
    pub shard_claim: Option<String>,
    /// For the statement with this handle: which value (from 1) is the shard key.
    pub shard_args: BTreeMap<String, usize>,
    pub shard_map: Vec<Range>,
}

impl Default for Topology {
    fn default() -> Topology {
        Topology { kind: Kind::Single, epoch: 1, max_lag_s: 5, own_writes_s: 10, nodes: Vec::new(), shard_claim: None, shard_args: BTreeMap::new(), shard_map: Vec::new() }
    }
}

/// A name of a server or a shard: 1 to 40 letters, digits, `-`, `_` or `.`, and it starts with a letter or a digit.
#[must_use]
pub fn valid_name(name: &str) -> bool {
    name.len() <= 40 && name.bytes().next().is_some_and(|b| b.is_ascii_alphanumeric()) && name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

/// Whether an address can be used: a scheme this program speaks, a host, and no password in it.
fn check_address(node: &Node) -> Result<(), String> {
    #[cfg(test)]
    if node.address.starts_with("mock://") {
        return Ok(());
    }
    let address = DbAddress::parse(node.engine(), &node.address).map_err(|error| format!("server {}: {error}", node.name))?;
    if node.tls == TlsMode::Disabled && !is_loopback_host(&address.host) {
        return Err(format!("server {} is another machine: without TLS the password and every row cross the network unprotected", node.name));
    }
    if matches!(node.tls, TlsMode::Link(_)) && !is_loopback_host(&address.host) {
        return Err(format!("server {} is on another server of the network: its address is the loopback address of that server, 127.0.0.1", node.name));
    }
    Ok(())
}

/// The bucket of a shard key, from 0 to 1023: the first two bytes of a hash of it.
#[must_use]
pub fn bucket_of(key: &[u8]) -> u16 {
    let digest = hash::hash_parts(HashRole::Id.alg(), &[b"azproxy-shard-1", &[0u8], key]);
    let first = u16::from_be_bytes([digest.bytes.first().copied().unwrap_or(0), digest.bytes.get(1).copied().unwrap_or(0)]);
    first % BUCKETS
}

/// The map that gives each shard the same number of buckets, in the order of `shards`.
#[must_use]
pub fn even_map(shards: &[String]) -> Vec<Range> {
    let count = shards.len().clamp(1, usize::from(BUCKETS));
    let start = |at: usize| u16::try_from(at * usize::from(BUCKETS) / count).unwrap_or(BUCKETS);
    shards.iter().take(count).enumerate().map(|(at, shard)| Range { shard: shard.clone(), from: start(at), to: start(at + 1) - 1 }).collect()
}

fn text<'a>(table: &'a Table, key: &str) -> Result<Option<&'a str>, String> {
    match table.get(key) {
        None => Ok(None),
        Some(Value::Str(text)) => Ok(Some(text)),
        Some(_) => Err(format!("{key} must be a text")),
    }
}

fn number(table: &Table, key: &str, most: u64) -> Result<Option<u64>, String> {
    match table.get(key) {
        None => Ok(None),
        Some(Value::Int(value)) => u64::try_from(*value).ok().filter(|value| *value <= most).map(Some).ok_or_else(|| format!("{key} must be from 0 to {most}")),
        Some(_) => Err(format!("{key} must be a whole number")),
    }
}

fn rows<'a>(table: &'a Table, key: &str, most: usize) -> Result<Vec<&'a Table>, String> {
    match table.get(key) {
        None => Ok(Vec::new()),
        Some(Value::Arr(items)) if items.len() <= most => items.iter().map(|item| if let Value::Table(row) = item { Ok(row) } else { Err(format!("{key} must be written [[{key}]]")) }).collect(),
        Some(Value::Arr(_)) => Err(format!("at most {most} entries [[{key}]]")),
        Some(_) => Err(format!("{key} must be written [[{key}]]")),
    }
}

impl Topology {
    /// The names of the shards, in the order of the file.
    #[must_use]
    pub fn shards(&self) -> Vec<String> {
        let mut seen = BTreeSet::new();
        self.nodes.iter().filter(|node| !node.shard.is_empty() && seen.insert(node.shard.clone())).map(|node| node.shard.clone()).collect()
    }

    /// The server with this name.
    #[must_use]
    pub fn node(&self, name: &str) -> Option<&Node> {
        self.nodes.iter().find(|node| node.name == name)
    }

    /// The shard of a bucket.
    #[must_use]
    pub fn shard_of(&self, bucket: u16) -> Option<&str> {
        self.shard_map.iter().find(|range| (range.from..=range.to).contains(&bucket)).map(|range| range.shard.as_str())
    }

    /// Whether the servers and the rules fit together.
    ///
    /// # Errors
    ///
    /// A sentence that says what does not fit.
    pub fn check(&self) -> Result<(), String> {
        if self.nodes.is_empty() || self.nodes.len() > MAX_NODES {
            return Err(format!("a topology has from 1 to {MAX_NODES} servers"));
        }
        let mut names = BTreeSet::new();
        for node in &self.nodes {
            if !valid_name(&node.name) {
                return Err("the name of a server is 1 to 40 letters, digits, - _ or .".to_string());
            }
            if !names.insert(node.name.as_str()) {
                return Err(format!("two servers are called {}", node.name));
            }
            if !valid_secret_name(&node.secret_name) {
                return Err(format!("server {} needs the name of a secret (letters, digits, _ or -)", node.name));
            }
            check_address(node)?;
            if !node.shard.is_empty() && !valid_name(&node.shard) {
                return Err(format!("the shard of server {} is 1 to 40 letters, digits, - _ or .", node.name));
            }
        }
        if self.nodes.iter().enumerate().any(|(at, node)| self.nodes.iter().skip(at + 1).any(|other| node.is_at(&other.address))) {
            return Err("two servers have the same address, so they are the same server".to_string());
        }
        let count = |shard: &str, role: Role| self.nodes.iter().filter(|node| node.shard == shard && node.role == role).count();
        let only = |roles: &[Role]| self.nodes.iter().find(|node| !roles.contains(&node.role)).map(|node| format!("server {} cannot be a {} in a {} topology", node.name, node.role.word(), self.kind.word()));
        if self.kind != Kind::Sharded && (self.nodes.iter().any(|node| !node.shard.is_empty()) || !self.shard_map.is_empty() || !self.shard_args.is_empty() || self.shard_claim.is_some()) {
            return Err(format!("a {} topology has no shards", self.kind.word()));
        }
        match self.kind {
            Kind::Single => {
                if self.nodes.len() != 1 || self.nodes[0].role != Role::Primary {
                    return Err("a single topology has one server, and it is the primary".to_string());
                }
            }
            Kind::Replicas => {
                if let Some(wrong) = only(&[Role::Primary, Role::Replica]) {
                    return Err(wrong);
                }
                if count("", Role::Primary) != 1 {
                    return Err("there must be exactly one primary".to_string());
                }
            }
            Kind::MultiPrimary => {
                if let Some(wrong) = only(&[Role::Member]) {
                    return Err(wrong);
                }
                if self.nodes.len() < MIN_MEMBERS {
                    return Err(format!("a multi-primary cluster needs at least {MIN_MEMBERS} servers"));
                }
            }
            Kind::Sharded => {
                if let Some(wrong) = only(&[Role::Primary, Role::Replica, Role::Router]) {
                    return Err(wrong);
                }
                if self.nodes.iter().filter(|node| node.role == Role::Router).count() > 1 {
                    return Err("there is at most one router".to_string());
                }
                if let Some(node) = self.nodes.iter().find(|node| node.shard.is_empty() != (node.role == Role::Router)) {
                    return Err(format!("server {} needs a shard, and a router has none", node.name));
                }
                let shards = self.shards();
                if let Some(shard) = shards.iter().find(|shard| count(shard, Role::Primary) != 1) {
                    return Err(format!("shard {shard} must have exactly one primary"));
                }
                if !shards.is_empty() {
                    self.check_map(&shards)?;
                    if self.shard_claim.is_none() && self.shard_args.is_empty() {
                        return Err("shards need a key: a claim of the token, or an argument of an approved statement".to_string());
                    }
                }
            }
        }
        Ok(())
    }

    fn check_map(&self, shards: &[String]) -> Result<(), String> {
        let mut sorted: Vec<&Range> = self.shard_map.iter().collect();
        sorted.sort_by_key(|range| range.from);
        let mut next = 0u16;
        for range in sorted {
            if !shards.contains(&range.shard) {
                return Err(format!("the map names the shard {}, which has no server", range.shard));
            }
            if range.from != next || range.to < range.from || range.to >= BUCKETS {
                return Err(format!("the map must give each bucket from 0 to {} to one shard; bucket {next} is wrong", BUCKETS - 1));
            }
            next = range.to + 1;
        }
        if next == BUCKETS {
            Ok(())
        } else {
            Err(format!("the map must give each bucket from 0 to {} to one shard; bucket {next} is wrong", BUCKETS - 1))
        }
    }

    /// The primary of a shard (of the site, when it has none).
    #[must_use]
    pub fn primary(&self, shard: &str) -> Option<&Node> {
        self.nodes.iter().find(|node| node.role == Role::Primary && node.shard == shard)
    }

    /// Whether this topology can take the place of `have` without a switch and without rows that move: each shard keeps its primary, and
    /// each bucket its shard.
    ///
    /// # Errors
    ///
    /// A sentence that says what would be left behind.
    pub fn keeps_the_data_of(&self, have: &Topology) -> Result<(), String> {
        let moved = |what: String| Err(format!("{what}. Use relay promote to switch the primary; if you moved the rows yourself, say so with --moved"));
        let same = |one: &Node, other: &Node| one.is_at(&other.address);
        // The servers of before that go on as a primary.
        let homes: Vec<&Node> = self.nodes.iter().filter(|new| new.role != Role::Replica && have.nodes.iter().any(|old| old.role != Role::Replica && same(old, new))).collect();
        if have.kind == Kind::MultiPrimary && homes.is_empty() {
            return moved("no server of the cluster is in the new topology".to_string());
        }
        if have.kind != Kind::Sharded && self.kind == Kind::Sharded && self.shard_map.iter().any(|range| !homes.iter().any(|home| home.shard == range.shard)) {
            // All rows are on the servers of before, so every key has to be with one of them. Other shards get theirs when the rows were moved.
            // A database that coordinates its own shards becomes the router with --moved: nobody can see here that it is one.
            return moved("the rows of every key are on the servers of before, and the map gives some of the keys to another shard".to_string());
        }
        if have.kind == Kind::MultiPrimary {
            // Every member has every row: any of them can go on.
            return Ok(());
        }
        for old in have.nodes.iter().filter(|node| node.role != Role::Replica) {
            let new = self.nodes.iter().find(|new| same(old, new));
            // One database can become a shard: its rows are there already, and the map is looked at below.
            let fits = new.is_some_and(|new| new.role != Role::Replica && (new.shard == old.shard || have.kind != Kind::Sharded));
            if !fits {
                return moved(format!("{} has the rows of {} and would not be a primary any more", old.name, if old.shard.is_empty() { "the site".to_string() } else { format!("shard {}", old.shard) }));
            }
        }
        if have.kind == Kind::Sharded && (self.shard_map != have.shard_map || self.shard_claim != have.shard_claim || have.shard_args.iter().any(|(handle, slot)| self.shard_args.get(handle).is_some_and(|new| new != slot))) {
            return moved("the shard key or the map is another one, and the rows stay where they are".to_string());
        }
        Ok(())
    }

    /// The text of the file.
    #[must_use]
    pub fn to_toml(&self) -> String {
        let mut out = format!("kind = {}\nepoch = {}\nmax_lag_s = {}\nown_writes_s = {}\n", toml_string(self.kind.word()), self.epoch, self.max_lag_s, self.own_writes_s);
        if let Some(claim) = &self.shard_claim {
            out.push_str(&format!("shard_claim = {}\n", toml_string(claim)));
        }
        for node in &self.nodes {
            out.push_str(&format!("\n[[node]]\nname = {}\nrole = {}\n", toml_string(&node.name), toml_string(node.role.word())));
            if !node.shard.is_empty() {
                out.push_str(&format!("shard = {}\n", toml_string(&node.shard)));
            }
            out.push_str(&format!("address = {}\nsecret_name = {}\n", toml_string(&node.address), toml_string(&node.secret_name)));
            out.push_str(&format!("tls = {}\n", toml_string(&node.tls.word())));
            if node.former > 0 && node.role == Role::Replica {
                out.push_str(&format!("former = {}\n", node.former));
            }
        }
        for (handle, slot) in &self.shard_args {
            out.push_str(&format!("\n[[shard_arg]]\nhandle = {}\nslot = {slot}\n", toml_string(handle)));
        }
        for range in &self.shard_map {
            out.push_str(&format!("\n[[shard_map]]\nshard = {}\nfrom = {}\nto = {}\n", toml_string(&range.shard), range.from, range.to));
        }
        out
    }

    /// Reads the text of the file and checks it. A key that is not known is refused, so that a rule with a typing error is not left out in silence.
    ///
    /// # Errors
    ///
    /// A sentence that says what is wrong.
    pub fn parse(source: &str) -> Result<Topology, String> {
        let table = tomlite::parse(source).map_err(|error| format!("{FILE} line {}: {}", error.line, error.what))?;
        let known = |table: &Table, keys: &[&str]| table.entries.iter().find(|entry| !keys.contains(&entry.key.as_str())).map_or(Ok(()), |entry| Err(format!("{FILE}: {} is not a known key", entry.key)));
        known(&table, &["kind", "epoch", "max_lag_s", "own_writes_s", "shard_claim", "node", "shard_arg", "shard_map"])?;
        let mut topology = Topology::default();
        let word = text(&table, "kind")?.ok_or_else(|| format!("{FILE} names no kind"))?;
        topology.kind = Kind::from_word(word).ok_or("kind is single, replicas, multi-primary or sharded")?;
        topology.epoch = number(&table, "epoch", MAX_EPOCH)?.filter(|epoch| *epoch > 0).ok_or_else(|| format!("{FILE} needs an epoch of 1 or more"))?;
        topology.max_lag_s = number(&table, "max_lag_s", 3_600)?.unwrap_or(topology.max_lag_s).max(1);
        topology.own_writes_s = number(&table, "own_writes_s", 3_600)?.unwrap_or(topology.own_writes_s).max(1);
        topology.shard_claim = text(&table, "shard_claim")?.map(str::to_string);
        if topology.shard_claim.as_deref().is_some_and(|claim| claim.is_empty() || claim.len() > 64 || claim.chars().any(char::is_control)) {
            return Err("shard_claim is the name of a claim, 1 to 64 characters".to_string());
        }
        for row in rows(&table, "node", MAX_NODES)? {
            known(row, &["name", "role", "shard", "address", "secret_name", "tls", "former"])?;
            let name = text(row, "name")?.ok_or("a server has no name")?;
            let word = |key: &str| text(row, key)?.ok_or_else(|| format!("server {name} has no {key}"));
            let mut node = Node::new(name, word("address")?, word("secret_name")?);
            node.role = Role::from_word(word("role")?).ok_or("role is primary, replica, member or router")?;
            node.shard = text(row, "shard")?.unwrap_or("").to_string();
            if let Some(tls) = text(row, "tls")? {
                node.tls = TlsMode::parse(tls).map_err(|error| error.to_string())?;
            }
            node.former = number(row, "former", MAX_EPOCH)?.filter(|_| node.role == Role::Replica).unwrap_or(0);
            topology.nodes.push(node);
        }
        for row in rows(&table, "shard_arg", MAX_SHARD_ARGS)? {
            known(row, &["handle", "slot"])?;
            let handle = text(row, "handle")?.filter(|handle| !handle.is_empty() && handle.len() <= 128).ok_or("a [[shard_arg]] has no handle")?;
            let slot = number(row, "slot", 1_024)?.filter(|slot| *slot > 0).ok_or("a [[shard_arg]] needs a slot from 1")?;
            topology.shard_args.insert(handle.to_string(), usize::try_from(slot).unwrap_or(1));
        }
        for row in rows(&table, "shard_map", MAX_RANGES)? {
            known(row, &["shard", "from", "to"])?;
            let edge = |key: &str| -> Result<u16, String> { number(row, key, u64::from(BUCKETS - 1))?.and_then(|value| u16::try_from(value).ok()).ok_or_else(|| format!("a [[shard_map]] needs {key}")) };
            topology.shard_map.push(Range { shard: text(row, "shard")?.ok_or("a [[shard_map]] has no shard")?.to_string(), from: edge("from")?, to: edge("to")? });
        }
        topology.check()?;
        Ok(topology)
    }

    /// The topology of a site; `None` when it has no such file (one database).
    ///
    /// # Errors
    ///
    /// A sentence when the file cannot be read or is wrong. The site must not fall back to one database then: its writes could go to the wrong server.
    pub fn load(relay_dir: &Path) -> Result<Option<Topology>, String> {
        let path = relay_dir.join(FILE);
        if !path.exists() {
            return Ok(None);
        }
        let bytes = perm::read_capped(&path, MAX_FILE_BYTES).map_err(|failure| failure.message)?;
        Topology::parse(std::str::from_utf8(&bytes).map_err(|_| format!("{FILE} is not text"))?).map(Some)
    }

    /// Writes the file (mode 0600, beside and renamed). The epoch must be above the one of the file that is there.
    ///
    /// # Errors
    ///
    /// A sentence when the topology is wrong, when its epoch is not higher, or when the disk fails.
    pub fn save(&self, relay_dir: &Path) -> Result<(), String> {
        self.check()?;
        perm::make_private_dir(relay_dir).map_err(|failure| failure.message)?;
        let _held = azlin_sdt::filelock::hold(&azlin_sdt::filelock::beside(&relay_dir.join(FILE))).map_err(|error| error.detail.clone())?;
        // A file that is damaged can be replaced: its epoch is not known, so the new one is taken as it is.
        if let Ok(Some(have)) = Topology::load(relay_dir) {
            if have == *self {
                return Ok(());
            }
            if self.epoch <= have.epoch {
                return Err(format!("this topology has epoch {} and the server has epoch {} already: look at it again before you change it", self.epoch, have.epoch));
            }
        }
        perm::write_file(&relay_dir.join(FILE), self.to_toml().as_bytes(), 0o600, true).map_err(|failure| failure.message)
    }
}

#[cfg(test)]
#[path = "config_test.rs"]
mod tests;
