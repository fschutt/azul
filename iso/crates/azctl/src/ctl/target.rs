//! What a destructive command acts on, named in words a person reads (ARCH28 RF26, AR4-3 step 2;
//! REVIEW28 X-AR4-25).
//!
//! `Action.destructive` was a boolean set by hand at 35 sites, and a destructive plan could name
//! nothing it destroys: the confirm said "this deletes something". Now the field is private to
//! `out` (X-DELTA-OPS-CMD-32), [`Action::destructive`] is the only way to make a destructive
//! action, and it takes [`Targets`], a list that cannot be empty; the action document lists them (`targets`), so the confirm shows what is wiped,
//! revoked or blocked. A command that finds nothing to destroy (a load-balancer sync that deletes
//! no record) is not destructive: [`Action::destroying`] makes either from what it found.
//!
//! A target says whose it is ([`Claim`]): `Own` was read from this environment's registry,
//! `Free` is a place nothing lives at, `Foreign` belongs to somebody else, `Unknown` was named by
//! the command's own arguments and checked against nothing. The claim of a server, resolved
//! against the provider's list and the registry before anything is reset, rescued or formatted,
//! is made by [`check_server`] (the plan: pure, it refuses in words) and [`claim_server`] (the
//! run: it reads again and hands out a [`Claimed`] server, the only thing `boot_rescue` and
//! `flash` take; REVIEW28 C2-4).
//!
//! [`Action::destructive`]: super::out::Action::destructive
//! [`Action::destroying`]: super::out::Action::destroying

use azlin_proto::control::Node;
use serde::Serialize;

use super::control::Ctl;
use super::fleet::Server;
use super::out;
use super::providers::{self, Api, Configured, RentedServer};
use super::signed::Signed;

/// What kind of thing a target is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TargetKind {
    /// A rented server at a provider.
    Server,
    /// A node of the cluster.
    Node,
    /// A disk of a node.
    Disk,
    /// A bucket and what is in it.
    Bucket,
    /// A drive of the file service.
    Drive,
    /// An account of the storage.
    Account,
    /// A database: the control database, a restore into it.
    Database,
    /// A folder on this computer.
    Folder,
    /// A key: the cluster map's, a signing key.
    Key,
    /// A record at a DNS or load-balancer provider.
    Record,
    /// A name resolvers answer for.
    Name,
    /// A public link.
    Link,
    /// A provider's entry in the configuration.
    Provider,
}

/// Whose a target is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Claim {
    /// Read from this environment's own registry.
    Own,
    /// A place nothing lives at.
    Free,
    /// Somebody else's.
    Foreign,
    /// Named by the command's arguments; checked against nothing.
    Unknown,
}

/// One thing a destructive command acts on, as the confirm shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Target {
    pub kind: TargetKind,
    /// In the operator's words: which one, and where.
    pub words: String,
    pub claim: Claim,
}

impl Target {
    /// `words` of a `kind` the command's arguments named, checked against nothing.
    pub fn new(kind: TargetKind, words: impl Into<String>) -> Target {
        Target {
            kind,
            words: words.into(),
            claim: Claim::Unknown,
        }
    }

    /// `words` of a `kind` read from this environment's own registry.
    pub fn own(kind: TargetKind, words: impl Into<String>) -> Target {
        Target {
            claim: Claim::Own,
            ..Target::new(kind, words)
        }
    }

    /// The same target with `claim`.
    #[must_use]
    pub fn claimed(mut self, claim: Claim) -> Target {
        self.claim = claim;
        self
    }
}

/// A list of targets that is never empty: a destructive action cannot be built without one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Targets(Vec<Target>);

impl Targets {
    /// A list of this one target.
    #[must_use]
    pub fn one(target: Target) -> Targets {
        Targets(vec![target])
    }

    /// `first`, then `more`: never empty, whatever `more` holds (a replace names the node that
    /// leaves and then what its provisioning acts on).
    #[must_use]
    pub fn first_and(first: Target, more: impl IntoIterator<Item = Target>) -> Targets {
        let mut list = vec![first];
        list.extend(more);
        Targets(list)
    }

    /// The list of `items`, none for an empty one: a command that finds nothing to destroy is not
    /// destructive.
    pub fn of(items: impl IntoIterator<Item = Target>) -> Option<Targets> {
        let list: Vec<Target> = items.into_iter().collect();
        (!list.is_empty()).then_some(Targets(list))
    }

    /// The targets, at least one.
    #[must_use]
    pub fn as_slice(&self) -> &[Target] {
        &self.0
    }

    /// The targets, for the action document.
    pub(crate) fn into_vec(self) -> Vec<Target> {
        self.0
    }
}

// ---- a server the command may reset and format (REVIEW28 C2-4) --------------------------------------

/// Whose server a command acts on: the node the server becomes (`name`), and the node that may
/// already sit on it (`allowed`: the node a move moves, the one a replace replaces, the one a
/// provision that stopped halfway had registered).
#[derive(Debug, Clone, Copy)]
pub struct Intent<'a> {
    pub name: &'a str,
    pub allowed: Option<&'a str>,
}

/// What a server named on the command line is, from the provider's own list and the registry,
/// read before anything is reset, rescued or formatted. A refusal in [`ServerCheck::refuses`] is a
/// hard stop: `--yes` and the GUI's confirm do not pass it. A mistyped number used to power-cycle
/// another live node into the rescue system and format its disks, with every question repeating
/// the number the operator typed and none saying whose server it was.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerCheck {
    /// Why the run refuses this server, in the operator's words; empty: nothing stops it.
    pub refuses: Vec<String>,
    /// What the operator should look at and nothing stops: shown with the plan.
    pub notes: Vec<String>,
    /// The registered node whose server this is (none: no other node sits on it).
    pub held_by: Option<String>,
    /// The server is the one the allowed node already sits on (its own server).
    pub own: bool,
    /// The provider's name for it (empty: none, or the list was not read).
    pub provider_name: String,
    /// The server in words, for the plan, the question and the audit row.
    pub words: String,
    /// Whose it is, for the action document's `targets`.
    pub claim: Claim,
}

impl ServerCheck {
    /// The target the action document lists.
    #[must_use]
    pub fn target(&self) -> Target {
        Target::new(TargetKind::Server, self.words.clone()).claimed(self.claim)
    }
}

/// The host part of `host:port` (`203.0.113.11:7000`, `[2001:db8::1]:7000`).
fn host_of(addr: &str) -> &str {
    addr.rsplit_once(':')
        .map_or(addr, |(host, _)| host)
        .trim_matches(|c| c == '[' || c == ']')
}

/// The provider's own record of server `server` against the registry (`nodes`), by the rules of
/// REVIEW28 C2-4, in this order:
/// - the provider's list could not be read: refused, nothing is reset on a guess (a failed list is
///   not "no servers", and `--ip` does not stand in for it);
/// - the list has no such server: refused;
/// - `--ip` names another address than the provider's: refused (the reset would hit one machine
///   and the image go to the other);
/// - a registered node other than `intent.allowed` sits on the address: refused, and a dead
///   node's server is taken over with `node replace` (the dev stack's shared loopback address
///   names nobody);
/// - the provider names the server after a node that does not sit on it (a stale registry, a
///   second environment on one account): refused. Another name that is no node's is a note: a
///   fresh server may well be named something else.
#[must_use]
pub fn check_server(
    provider: &str,
    server: &str,
    listed: Result<&[RentedServer], &str>,
    nodes: &[Signed<Node>],
    ip_arg: Option<&str>,
    intent: Intent<'_>,
) -> ServerCheck {
    let unchecked = |why: String, words: String| ServerCheck {
        refuses: vec![why],
        notes: Vec::new(),
        held_by: None,
        own: false,
        provider_name: String::new(),
        words,
        claim: Claim::Unknown,
    };
    let rows = match listed {
        Ok(rows) => rows,
        Err(why) => {
            let refusal = format!(
                "{provider}'s server list could not be read ({why}): no server is reset on a guess"
            );
            let words = format!("server #{server} at {provider} (not read)");
            return unchecked(refusal, words);
        }
    };
    let Some(row) = rows.iter().find(|s| s.id == server) else {
        return unchecked(
            format!(
                "{provider} lists no server #{server} (`azctl providers status` shows what it has)"
            ),
            format!("server #{server} at {provider} (not listed)"),
        );
    };
    let mut refuses = Vec::new();
    let mut notes = Vec::new();
    let given = ip_arg.map(str::trim).filter(|i| !i.is_empty());
    let listed_ip = row.ip.trim();
    if let Some(a) = given {
        if !listed_ip.is_empty() && a != listed_ip {
            refuses.push(format!(
                "--ip {a} is not the address of server #{server} ({listed_ip}): the reset would hit one machine and the image go to the other"
            ));
        }
    }
    let ip = given.unwrap_or(listed_ip);
    let shared = ip
        .parse::<std::net::IpAddr>()
        .is_ok_and(|a| a.is_loopback());
    let sits_on = |n: &Node| n.ipv4.as_deref() == Some(ip) || host_of(&n.cluster_addr) == ip;
    let mut held_by = None;
    let mut own = false;
    if !ip.is_empty() && !shared {
        own = nodes
            .iter()
            .any(|n| Some(n.name.as_str()) == intent.allowed && sits_on(n));
        let other = |n: &&Signed<Node>| Some(n.name.as_str()) != intent.allowed && sits_on(n);
        if let Some(n) = nodes.iter().find(other) {
            held_by = Some(n.name.clone());
            refuses.push(format!(
                "server #{server} ({ip}) is node {}'s (slot {}): a dead node's server is taken over with `azctl node replace {} <server>`, a node is never provisioned or moved over another node",
                n.name, n.slot, n.name
            ));
        }
    }
    let named = row.name.trim();
    if !named.is_empty()
        && named != intent.name
        && Some(named) != intent.allowed
        && held_by.as_deref() != Some(named)
    {
        match nodes.iter().find(|n| n.name == named) {
            Some(n) => refuses.push(format!(
                "named \"{named}\" at {provider}, which is node {}'s name, and that node does not sit on it: a stale registry, or another environment's server",
                n.name
            )),
            None => notes.push(format!(
                "named \"{named}\" at {provider}, which is no node's name: check it is the server meant"
            )),
        }
    }
    let head = Server {
        provider: provider.to_string(),
        kind: row.kind,
        id: row.id.clone(),
    };
    let place = row
        .datacenter
        .as_deref()
        .filter(|d| !d.is_empty())
        .unwrap_or(row.location.as_str());
    let mut parts: Vec<String> = Vec::new();
    if !named.is_empty() {
        parts.push(format!("named \"{named}\""));
    }
    for part in [ip, row.product.as_str(), place, row.status.as_str()] {
        if !part.is_empty() {
            parts.push(part.to_string());
        }
    }
    parts.push(match (&held_by, own, intent.allowed) {
        (Some(n), _, _) => format!("node {n} sits on it"),
        (None, true, Some(n)) => format!("node {n} sits on it, its own server"),
        _ => "no node sits on it".to_string(),
    });
    let claim = match (&held_by, own) {
        (Some(_), _) => Claim::Foreign,
        (None, true) => Claim::Own,
        (None, false) if ip.is_empty() || shared => Claim::Unknown,
        (None, false) => Claim::Free,
    };
    ServerCheck {
        refuses,
        notes,
        held_by,
        own,
        provider_name: named.to_string(),
        words: format!("{head} ({})", parts.join(", ")),
        claim,
    }
}

/// The provider's server list for [`check_server`]: its rows, or why it could not be read (never
/// "no servers").
///
/// # Errors
/// The provider's type has no server list, or the list failed; the error is its words.
pub async fn list_for_check(api: &Api, p: &Configured) -> Result<Vec<RentedServer>, String> {
    let adapter = providers::adapter_of(p).map_err(|e| format!("{e:#}"))?;
    adapter.servers(api, p).await.map_err(|e| format!("{e:#}"))
}

/// A server this command may reset, boot into a rescue system and format: it was resolved against
/// the provider's list and the registry, or it is the one a registered node sits on, or this run
/// created it. Private fields, one constructor per way ([`claim_server`], [`claim_created`],
/// [`claim_of_node`]), no `Clone`, `Default` or `Deserialize`: a function that takes `&Claimed<..>`
/// cannot be handed a server nobody checked (`boot_rescue`, `flash`).
#[derive(Debug)]
pub struct Claimed<T> {
    what: T,
    ip: String,
    words: String,
    own: bool,
}

impl<T> Claimed<T> {
    /// The thing claimed.
    #[must_use]
    pub fn get(&self) -> &T {
        &self.what
    }

    /// The address the run reaches it at.
    #[must_use]
    pub fn ip(&self) -> &str {
        &self.ip
    }

    /// It in words: the question, the plan and the audit row say this, not the number typed.
    #[must_use]
    pub fn words(&self) -> &str {
        &self.words
    }

    /// A registered node sat on it when it was claimed and the command may act on that node
    /// ([`Intent::allowed`]): the disks it formats are that node's own, so the provisioning script's
    /// wall for disks that carry a node's labels is let through (`WIPE_LABELLED`, REVIEW28 C2-4).
    #[must_use]
    pub fn own(&self) -> bool {
        self.own
    }
}

/// Server `server` at `p`, claimed for `intent`: the provider's list and the registry are read
/// now, on the data the destructive call acts on (a plan's read may be minutes old), and the same
/// rules as [`check_server`] refuse.
///
/// # Errors
/// A refusal of [`check_server`] (kind `refused`, the words of each), or a registry that cannot be
/// read.
pub async fn claim_server(
    api: &Api,
    ctl: &Ctl,
    p: &Configured,
    server: &str,
    ip_arg: Option<&str>,
    intent: Intent<'_>,
) -> anyhow::Result<Claimed<Server>> {
    let listed = list_for_check(api, p).await;
    let nodes = ctl.all_nodes(None).await?;
    let check = check_server(
        &p.name,
        server,
        listed.as_deref().map_err(String::as_str),
        &nodes,
        ip_arg,
        intent,
    );
    if !check.refuses.is_empty() {
        return Err(out::err(
            out::REFUSED,
            format!("{}: {}", check.words, check.refuses.join("; ")),
        ));
    }
    let row = listed
        .ok()
        .and_then(|rows| rows.into_iter().find(|s| s.id == server))
        .ok_or_else(|| anyhow::anyhow!("server {server} vanished from {}'s list", p.name))?;
    let ip = ip_arg
        .map(str::trim)
        .filter(|i| !i.is_empty())
        .unwrap_or(row.ip.trim())
        .to_string();
    anyhow::ensure!(
        !ip.is_empty(),
        "no IP for server {server} at {} (pass --ip)",
        p.name
    );
    Ok(Claimed {
        what: Server::of(p, &row),
        ip,
        words: check.words,
        own: check.own,
    })
}

/// The virtual server this run created: it did not exist before, so there is nothing to check.
#[must_use]
pub fn claim_created(p: &Configured, made: &RentedServer, ip: String) -> Claimed<Server> {
    let what = Server::of(p, made);
    Claimed {
        words: format!("{what} (created by this run)"),
        what,
        ip,
        own: false,
    }
}

/// The server a registered node sits on, found by the node's own address: right by construction,
/// the node's row names it (`node reset`, `node rescue`).
#[must_use]
pub fn claim_of_node(node: &Signed<Node>, server: Server, ip: String) -> Claimed<Server> {
    Claimed {
        words: format!("{server} (node {}'s own)", node.name),
        what: server,
        ip,
        own: true,
    }
}

/// A claim for a test that drives `flash` or `boot_rescue` itself.
#[cfg(test)]
#[must_use]
pub(crate) fn claimed_for_test(what: Server, ip: &str) -> Claimed<Server> {
    Claimed {
        words: format!("{what} (a test's)"),
        what,
        ip: ip.to_string(),
        own: false,
    }
}

/// [`claimed_for_test`] for a server a node sits on and the command may act on.
#[cfg(test)]
#[must_use]
pub(crate) fn claimed_own_for_test(what: Server, ip: &str) -> Claimed<Server> {
    Claimed {
        own: true,
        ..claimed_for_test(what, ip)
    }
}

#[cfg(test)]
#[path = "target_tests.rs"]
mod tests;
