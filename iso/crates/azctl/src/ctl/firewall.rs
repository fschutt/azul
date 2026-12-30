//! `azctl firewall sync` (§7.1: "7000 internal mTLS (the provider's firewall: block peers only),
//! 9100 admin (token auth)"): the server providers' firewalls in front of every node, besides the
//! node firewall in the image (`firewall set`, node.toml `[firewall]`).
//!
//! What a node's firewall lets in is the same at every provider ([`Inputs`]): open to everyone 443
//! (S3 over TLS), 7001/udp (S3 over iroh), 12611/udp (the door for `azlin/1`) and, while the block has no certificate and a node runs
//! the first-boot fallback, 9000; port 7000 only from the block's other nodes (as ranges once a
//! provider's rule limit is reached, [`cover`]); 9100 (admin) and 22 (the rescue system: the
//! firewall stays in force there) only from `--admin-from`. How a provider takes it (rules per
//! server, one firewall per block, its limits) is its type's adapter's
//! ([`super::providers::Adapter::firewall_plan`]).

use azlin_proto::admin_doc::FirewallState;
use serde::Serialize;
use serde_json::json;

use azlin_proto::netops::Refusal;

use super::config::CtlConfig;
use super::control::Ctl;
use super::env::Env;
use super::out::{self, Action};
use super::providers::adapter::FirewallNode;
use super::providers::{self, Api};
use super::target::{Target, TargetKind, Targets};

/// What a node's firewall is made of.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Inputs {
    /// The other nodes of the block (IPv4).
    pub peers: Vec<String>,
    /// Where the operator works from (CIDR): the admin port and SSH to the rescue system.
    pub admin_from: Vec<String>,
    /// The first-boot plain-HTTP port, while the block has no certificate.
    pub plain_port: Option<u16>,
    /// S3 over iroh: the node's fixed UDP port (node.toml `[iroh] port`), open to everyone.
    pub iroh_port: Option<u16>,
    /// The door for `azlin/1`: the node's UDP port of node.toml `[native]`, open to everyone.
    pub door_port: Option<u16>,
}

/// `peers` as at most `budget` IPv4 ranges (CIDR) that hold every one of them: a /32 each when
/// they fit, else the two closest merged into their common prefix, again, until they fit. None
/// when `budget` is 0 and there are peers, or a peer is no IPv4 address.
pub fn cover(peers: &[String], budget: usize) -> Option<Vec<String>> {
    // (network, prefix length)
    let mut nets: Vec<(u32, u32)> = Vec::new();
    for p in peers {
        let ip: std::net::Ipv4Addr = p.split('/').next().unwrap_or("").trim().parse().ok()?;
        let net = (u32::from(ip), 32);
        if !nets.contains(&net) {
            nets.push(net);
        }
    }
    if nets.is_empty() {
        return Some(Vec::new());
    }
    if budget == 0 {
        return None;
    }
    let mask = |len: u32| u32::MAX.checked_shl(32 - len).unwrap_or(0);
    // the common prefix of two networks: their shared leading bits, no longer than either
    let merged = |a: (u32, u32), b: (u32, u32)| {
        let len = (a.0 ^ b.0).leading_zeros().min(a.1).min(b.1);
        (a.0 & mask(len), len)
    };
    while nets.len() > budget {
        let mut best: Option<(usize, usize, (u32, u32))> = None;
        for i in 0..nets.len() {
            for j in (i + 1)..nets.len() {
                let (Some(a), Some(b)) = (nets.get(i), nets.get(j)) else {
                    continue;
                };
                let m = merged(*a, *b);
                if best.is_none_or(|(_, _, bm)| m.1 > bm.1) {
                    best = Some((i, j, m));
                }
            }
        }
        let (i, j, m) = best?;
        // j > i: remove j first so i stays where it is
        nets.remove(j);
        nets.remove(i);
        // a merged range swallows any other it holds
        nets.retain(|n| !(n.1 >= m.1 && n.0 & mask(m.1) == m.0));
        nets.push(m);
    }
    Some(
        nets.iter()
            .map(|(net, len)| format!("{}/{len}", std::net::Ipv4Addr::from(*net)))
            .collect(),
    )
}

/// `a.b.c.d` as a /32; a CIDR as it is.
pub fn cidr(ip: &str) -> String {
    if ip.contains('/') {
        ip.to_string()
    } else {
        format!("{ip}/32")
    }
}

/// `firewall sync`: every node of the blocks (or of `--block`) behind its server provider's
/// firewall, as that provider's adapter lays it out (rules per server, or one firewall per
/// block). A node no provider lists, or whose provider has no firewall azctl sets, is warned
/// about.
pub async fn sync(
    cfg: &CtlConfig,
    env: &str,
    ctl: &Ctl,
    api: &Api,
    only_block: Option<&str>,
    admin_from: Vec<String>,
    dry_run: bool,
) -> anyhow::Result<Action> {
    let (admin_from, given) = if admin_from.is_empty() {
        (
            cfg.env_config(env).admin_from,
            format!("envs.{env}.admin_from"),
        )
    } else {
        (admin_from, "--admin-from".to_string())
    };
    // IPv4 ranges, written as the nodes write them: an IPv6 address or a name was `x/32` and went
    // to the provider's API as it was (REVIEW28 C2-6). Read by the rule of the build the
    // environment's nodes run: a release environment refuses half the internet or more, which its
    // nodes would clear (B2-4). No range at all is not refused here: the plan says "nobody" and
    // the run refuses below.
    let admin_from = match Env::of(env).admin_from(&admin_from) {
        Ok(from) => from.to_strings(),
        Err(Refusal::Empty) => Vec::new(),
        Err(e) => return Err(out::err(out::USAGE, format!("{given}: {e}"))),
    };
    let blocks: Vec<_> = ctl
        .blocks()
        .await?
        .into_iter()
        .filter(|b| only_block.is_none_or(|n| n == b.name))
        .collect();
    let nodes = ctl.all_nodes(None).await?;
    let listed = providers::servers_by_provider(api).await;
    let mut a = Action::new(
        "firewall sync",
        dry_run,
        format!(
            "The providers' firewalls for the nodes of {} block(s): 443, 7001/udp and 12611/udp open, 7000 to the block, 9100 and 22 to {}",
            blocks.len(),
            if admin_from.is_empty() { "nobody".to_string() } else { admin_from.join(", ") }
        ),
    );
    // (provider index in `listed`, the change)
    let mut changes: Vec<(usize, providers::adapter::FirewallChange)> = Vec::new();
    for b in &blocks {
        let block_nodes: Vec<_> = nodes.iter().filter(|n| n.block_id == b.id).collect();
        let mut ips: Vec<String> = block_nodes.iter().filter_map(|n| n.ipv4.clone()).collect();
        ips.sort();
        ips.dedup();
        let plain_port = if super::fleet::has_cert(ctl, b).await {
            None
        } else {
            a.warnings.push(format!(
                "{} has no certificate: 9000 stays open for the first-boot fallback (`azctl cert issue`, then sync again)",
                b.name
            ));
            Some(super::fleet::PLAIN_PORT)
        };
        let all = Inputs {
            peers: ips.clone(),
            admin_from: admin_from.clone(),
            plain_port,
            iroh_port: Some(azlin_proto::node_toml::DEFAULT_IROH_PORT),
            // open for a node without `[native]` too: its own firewall drops what comes to the port
            door_port: Some(azlin_proto::node_toml::NATIVE_PORT),
        };
        // the block's nodes by the provider that lists their server
        let mut by_provider: Vec<Vec<FirewallNode>> = vec![Vec::new(); listed.len()];
        for n in &block_nodes {
            let Some(ip) = n.ipv4.clone() else {
                a.warnings
                    .push(format!("{} has no IPv4: no firewall", n.name));
                continue;
            };
            let found = listed.iter().enumerate().find_map(|(i, (_, r))| {
                r.as_ref()
                    .ok()?
                    .iter()
                    .find(|s| s.ip == ip)
                    .map(|s| (i, s.clone()))
            });
            let Some((i, server)) = found else {
                a.warnings.push(format!(
                    "{} ({ip}) is no server of a provider with an API: no provider firewall (its own node firewall stands)",
                    n.name
                ));
                continue;
            };
            if let Some(list) = by_provider.get_mut(i) {
                list.push(FirewallNode {
                    node: n.name.clone(),
                    server,
                    inputs: Inputs {
                        peers: ips.iter().filter(|p| **p != ip).cloned().collect(),
                        ..all.clone()
                    },
                });
            }
        }
        for (i, members) in by_provider.iter().enumerate() {
            if members.is_empty() {
                continue;
            }
            let Some((p, _)) = listed.get(i) else {
                continue;
            };
            if !p.can(providers::Capability::Firewall) {
                let names: Vec<&str> = members.iter().map(|m| m.node.as_str()).collect();
                a.warnings.push(format!(
                    "{}: provider {} has no firewall azctl sets (its own node firewall stands)",
                    names.join(", "),
                    p.name
                ));
                continue;
            }
            let planned = providers::adapter_of(p)?
                .firewall_plan(p, env, &b.name, members, &all)
                .map_err(|e| out::err(out::REFUSED, e))?;
            for c in planned {
                a.steps.push(format!("{}: {}", p.name, c.step));
                a.warnings.extend(c.warnings.iter().cloned());
                changes.push((i, c));
            }
        }
    }
    a.details = json!({
        "admin_from": admin_from,
        "calls": changes.iter().map(|(i, c)| json!({
            "provider": listed.get(*i).map(|(p, _)| p.name.clone()),
            "method": c.method,
            "path": c.path,
        })).collect::<Vec<_>>(),
    });
    if dry_run {
        return Ok(a);
    }
    if admin_from.is_empty() {
        return Err(out::err(
            out::REFUSED,
            "no --admin-from (or envs.<env>.admin_from): the admin port would be closed to the operator too",
        ));
    }
    let mut applied = 0;
    for (i, c) in &changes {
        let Some((p, _)) = listed.get(*i) else {
            continue;
        };
        providers::adapter_of(p)?.firewall_apply(api, p, c).await?;
        applied += 1;
    }
    ctl.log_done(
        "ctl",
        "firewall-sync",
        Some(&format!("{applied} firewalls")),
    )
    .await;
    a.finish(json!({ "applied": applied }));
    Ok(a)
}

// ---- `azctl firewall status`: the provider's firewall, the node's own, or neither ------------------

/// What stands in front of a node.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Protection {
    /// The provider's firewall and the node's own.
    Both,
    /// The server provider's firewall.
    Provider,
    /// The node's own (node.toml `[firewall]`).
    Node,
    /// Neither: only mutual TLS on the cluster port and the token on the admin port.
    Neither,
    /// Not known (the provider's answer or the node's missing).
    Unknown,
}

/// The protection from whether the provider's firewall is active (none: not known) and whether
/// the node's own is on (none: not known).
pub fn protection(provider: Option<bool>, node: Option<bool>) -> Protection {
    match (provider, node) {
        (Some(true), Some(true)) => Protection::Both,
        (Some(true), _) => Protection::Provider,
        (_, Some(true)) => Protection::Node,
        (Some(false), Some(false)) => Protection::Neither,
        _ => Protection::Unknown,
    }
}

/// The warning of a block whose nodes have neither (none: every node has one).
pub fn block_warning(block: &str, rows: &[(String, Protection)]) -> Option<String> {
    let bare: Vec<&str> = rows
        .iter()
        .filter(|(_, p)| *p == Protection::Neither)
        .map(|(n, _)| n.as_str())
        .collect();
    if bare.is_empty() {
        return None;
    }
    Some(format!(
        "{} of {} nodes of {block} ({}) have neither the provider's firewall nor the node firewall: \
         only mutual TLS on the cluster port and the token on the admin port stand in front of \
         them (node.toml [firewall] enabled = true: the default, unless \
         envs.<env>.node_firewall = false turned it off at `azctl node provision`)",
        bare.len(),
        rows.len(),
        bare.join(", ")
    ))
}

/// One node's line of `firewall status`.
#[derive(Debug, Clone, Serialize)]
pub struct NodeFirewall {
    /// The node's name.
    pub node: String,
    /// Its block (the warning is per block).
    pub block: String,
    /// Its public IPv4: how the providers' servers are matched to it.
    pub ip: Option<String>,
    /// The provider whose server it is (its name in the environment), or `none` (no provider
    /// with an API lists it).
    pub provider: String,
    /// The provider's firewall in words, as its adapter reads it (`active`, `disabled`,
    /// `applied`, `not applied`, `unavailable (...)`, `none`), or `unknown`.
    pub provider_state: String,
    /// The provider's firewall is in front of it (none: not known).
    pub provider_active: Option<bool>,
    /// node.toml `[firewall] enabled` in azctl's copy (none: no copy).
    pub node_configured: Option<bool>,
    /// What the node says (`/admin/status` `net.firewall.state`: `on`, `off`, `failed`; none: no
    /// answer or a release from before).
    pub node_state: Option<String>,
    /// Why the node firewall is not on, or why the node did not answer.
    pub node_error: Option<String>,
    /// What stands in front of the node: the GUI's badge.
    pub protection: Protection,
}

/// One block's line of `firewall status`.
#[derive(Debug, Clone, Serialize)]
pub struct BlockFirewall {
    /// The block's name.
    pub block: String,
    /// How many nodes it has.
    pub nodes: usize,
    /// How many have neither.
    pub neither: usize,
    /// The warning naming the nodes with neither (none: every node has one).
    pub warning: Option<String>,
}

/// `azctl firewall status --json`.
#[derive(Debug, Clone, Serialize)]
pub struct StatusDoc {
    /// One line per node.
    pub nodes: Vec<NodeFirewall>,
    /// One line per block.
    pub blocks: Vec<BlockFirewall>,
    /// Every node has the provider's firewall or its own.
    pub ok: bool,
}

/// The node firewall as azctl's copy of a node's node.toml says it (`<config dir>/nodes/<name>.toml`).
pub fn configured(node: &str) -> Option<bool> {
    copied(node).map(|f| f.enabled)
}

/// The `[firewall]` section of azctl's copy of a node's node.toml (none: no copy, or one that
/// does not parse).
pub fn copied(node: &str) -> Option<azlin_proto::node_toml::Firewall> {
    let p = super::config::config_dir()
        .join("nodes")
        .join(format!("{node}.toml"));
    let text = std::fs::read_to_string(p).ok()?;
    azlin_proto::node_toml::NodeToml::parse(&text)
        .ok()
        .map(|n| n.firewall)
}

/// `azctl firewall status [--block]`: per node its provider's firewall (as the provider's
/// adapter reads it), the node's own, and what stands in front of it; per block a warning when a
/// node has neither. Read-only.
pub async fn status_doc(
    ops: &super::ops::Ops,
    api: &Api,
    only_block: Option<&str>,
) -> anyhow::Result<StatusDoc> {
    let env = ops.env.clone();
    let blocks: Vec<_> = ops
        .ctl
        .blocks()
        .await?
        .into_iter()
        .filter(|b| only_block.is_none_or(|n| n == b.name))
        .collect();
    let nodes = ops.ctl.nodes(None).await?;
    let listed = providers::servers_by_provider(api).await;
    let mut rows = Vec::new();
    let mut out_blocks = Vec::new();
    for b in &blocks {
        let mut per_block = Vec::new();
        for n in nodes.iter().filter(|n| n.block_id == b.id) {
            let ip = n.ipv4.clone();
            let (provider, state, active) =
                match providers::server_at(&listed, ip.as_deref().unwrap_or("")) {
                    Some((p, server)) => {
                        let (state, active) = match p.adapter() {
                            Some(a) if p.can(providers::Capability::Firewall) => {
                                a.firewall_state(api, p, &env, &b.name, server).await
                            }
                            _ => ("none".to_string(), Some(false)),
                        };
                        (p.name.clone(), state, active)
                    }
                    None => ("none".to_string(), "none".to_string(), Some(false)),
                };
            let configured = configured(&n.name);
            let (fw_state, node_error) = match ops.node_status(n).await {
                Ok(v) => match v.net {
                    Some(net) => (Some(net.firewall.state), net.firewall.error),
                    // no init reports a firewall there (process mode)
                    None => (None, None),
                },
                Err(e) => (None, Some(format!("not reachable: {e}"))),
            };
            let node_state = fw_state.map(|s| firewall_state_name(s).to_string());
            let node_on = match fw_state {
                Some(FirewallState::On) => Some(true),
                Some(FirewallState::Off | FirewallState::Failed) => Some(false),
                None => configured,
            };
            let p = protection(active, node_on);
            per_block.push((n.name.clone(), p));
            rows.push(NodeFirewall {
                node: n.name.clone(),
                block: b.name.clone(),
                ip,
                provider,
                provider_state: state,
                provider_active: active,
                node_configured: configured,
                node_state,
                node_error,
                protection: p,
            });
        }
        let neither = per_block
            .iter()
            .filter(|(_, p)| *p == Protection::Neither)
            .count();
        out_blocks.push(BlockFirewall {
            block: b.name.clone(),
            nodes: per_block.len(),
            neither,
            warning: block_warning(&b.name, &per_block),
        });
    }
    let ok = rows
        .iter()
        .all(|r| !matches!(r.protection, Protection::Neither | Protection::Unknown));
    Ok(StatusDoc {
        nodes: rows,
        blocks: out_blocks,
        ok,
    })
}

// ---- `azctl firewall set`: the node firewall on a running node ----------------------------

/// What `firewall set` is asked.
#[derive(Debug, Clone, Default)]
pub struct SetOpts {
    /// One node (`n3` or `3`); `block` names a block instead, one of them is needed.
    pub node: Option<String>,
    /// Every node of this block.
    pub block: Option<String>,
    /// node.toml `[firewall] enabled` after the change (needed).
    pub enabled: Option<bool>,
    /// The new `admin_from`; none: each node keeps its own.
    pub admin_from: Option<Vec<String>>,
    /// Apply an `admin_from` that holds no range with this machine's address: the node refuses
    /// such a list otherwise, for the admin port would close to the one who sets it (REVIEW28 C2-7).
    pub lock_out: bool,
    /// Only the plan.
    pub dry_run: bool,
    /// The answer to the question before the run (`--yes`).
    pub yes: bool,
}

/// `o` checked: on or off, and the `admin_from` ranges as the nodes write them (none: each node
/// keeps its own). A usage error names what is missing or wrong.
pub fn set_usage(env: &str, o: &SetOpts) -> anyhow::Result<(bool, Option<Vec<String>>)> {
    match (&o.node, &o.block) {
        (Some(_), Some(_)) => {
            return Err(out::err(out::USAGE, "--node <n> or --block <b>, not both"));
        }
        (None, None) => {
            let what = "--node <n> (one node) or --block <b> (every node of it)";
            return Err(out::err(out::USAGE, what));
        }
        _ => {}
    }
    let enabled = o
        .enabled
        .ok_or_else(|| out::err(out::USAGE, "--enabled true (on) or --enabled false (off)"))?;
    // by the rule of the build the environment's nodes run: a release node refuses an empty list
    // and one of half the internet or more, so it is refused here, not after the request (B2-4)
    let admin_from = match &o.admin_from {
        Some(list) => Some(
            Env::of(env)
                .admin_from(list)
                .map(|from| from.to_strings())
                .map_err(|e| out::err(out::USAGE, format!("--admin-from: {e}")))?,
        ),
        None => None,
    };
    Ok((enabled, admin_from))
}

/// The plan of `firewall set`: per node (with azctl's copy of its `[firewall]`, none without a
/// copy) the change through its admin port, then the wait for the node's own word, one node
/// after the other; the warnings say what the change opens or takes away.
pub fn set_plan(
    nodes: &[(String, Option<azlin_proto::node_toml::Firewall>)],
    enabled: bool,
    admin_from: Option<&[String]>,
    lock_out: bool,
) -> anyhow::Result<Action> {
    if nodes.is_empty() {
        return Err(out::err(out::NOT_FOUND, "no node to change"));
    }
    let names: Vec<&str> = nodes.iter().map(|(n, _)| n.as_str()).collect();
    let state = if enabled { "on" } else { "off" };
    let summary = format!("turn the node firewall {state}: {}", names.join(", "));
    // off takes a protection away: the confirm wears the danger face and names the nodes
    let unprotected =
        (!enabled)
            .then(|| {
                Targets::of(nodes.iter().map(|(name, _)| {
                    Target::own(TargetKind::Node, format!("the firewall of {name}"))
                }))
            })
            .flatten();
    let mut a = Action::destroying("firewall set", true, summary, unprotected);
    let ranges = |list: &[String]| match list.is_empty() {
        true => "anyone (the token guards it)".to_string(),
        false => list.join(", "),
    };
    let mut per_node = Vec::new();
    for (name, copy) in nodes {
        // where the admin port answers from afterwards: the new list, else the node's own
        let after: Option<Vec<String>> = admin_from
            .map(|l| l.to_vec())
            .or_else(|| copy.as_ref().map(|c| c.admin_from.clone()));
        let from = match (admin_from, &after) {
            (Some(list), _) => format!("the admin port from {}", ranges(list)),
            (None, Some(list)) => format!(
                "the admin port from {} (its own, from azctl's copy)",
                ranges(list)
            ),
            (None, None) => "the admin port from its own admin_from".to_string(),
        };
        a.steps.push(format!(
            "{name}: POST /admin/firewall with its admin token: node.toml [firewall] enabled = \
             {enabled}, {from}; init applies it within seconds"
        ));
        a.steps.push(format!(
            "{name}: wait until its /admin/status says the node firewall is {state} (60 s), \
             then the next node"
        ));
        // a list that covers half the internet or more is cleared by a release node (REVIEW28
        // B2-4): nobody then reaches its admin port. A warning, not a refusal: azctl does not know
        // the node's build.
        if let Some(list) = after.as_ref().filter(|_| enabled) {
            let nets: Vec<_> = list
                .iter()
                .filter_map(|c| azlin_proto::netops::parse_cidr4(c))
                .collect();
            if azlin_proto::netops::covers_half(&nets) {
                a.warnings.push(format!(
                    "{name}: {} covers half the internet or more: a release node opens its admin \
                     port to none of it (name your own ranges, or only the rescue system reaches \
                     the node's settings again)",
                    list.join(", ")
                ));
            }
        }
        if enabled {
            a.warnings.push(match &after {
                Some(list) if list.is_empty() => format!(
                    "{name}'s admin port stays open to anyone: only its token guards it \
                     (--admin-from <your range> closes it to the rest)"
                ),
                Some(list) => format!(
                    "once it is on, {name}'s admin port answers only from {}: run azctl from \
                     there, or only the rescue system (node.toml on the ESP) reaches the node's \
                     settings again",
                    list.join(", ")
                ),
                None => format!(
                    "{name} keeps its own admin_from, and there is no copy of its node.toml here \
                     to say which: if this machine is not in it, the admin port closes to azctl \
                     (give --admin-from)"
                ),
            });
        }
        let was = copy.as_ref().map(|c| c.enabled);
        per_node.push(json!({ "node": name, "was": was, "admin_from": after }));
    }
    // a new list is held to the one who sets it: the node refuses one with no range that holds
    // the address it sees the request from (REVIEW28 C2-7)
    if let Some(list) = admin_from.filter(|l| !l.is_empty()) {
        a.warnings.push(if lock_out {
            format!(
                "--lock-out: the nodes take {} even if this machine is not in it, and the admin port then closes to azctl",
                list.join(", ")
            )
        } else {
            format!(
                "a node refuses {} unless it holds the address the node sees this machine at (behind a router that is the router's); --lock-out applies it anyway",
                list.join(", ")
            )
        });
    }
    if enabled {
        a.warnings.push(
            "the cluster port then answers only the block's other nodes (s3d keeps the list \
             current from Turso)"
                .to_string(),
        );
    } else {
        a.warnings.push(format!(
            "{} without the node firewall: unless the provider's firewall stands in front (azctl \
             firewall status), only mutual TLS on the cluster port and the token on the admin \
             port protect them",
            names.join(", ")
        ));
    }
    a.details = json!({ "enabled": enabled, "admin_from": admin_from, "nodes": per_node });
    Ok(a)
}

/// `azctl firewall set`: the plan (`--dry-run`), else node by node the change and the wait,
/// stopping at the first node whose firewall does not say it is on (or off).
pub async fn set(ops: &super::ops::Ops, o: &SetOpts) -> anyhow::Result<Action> {
    let (enabled, admin_from) = set_usage(&ops.env, o)?;
    let nodes = match &o.node {
        Some(which) => {
            let all = ops.ctl.nodes(None).await?;
            let n = super::netops::find_node(&all, which)
                .cloned()
                .ok_or_else(|| out::err(out::NOT_FOUND, format!("no node {which}")))?;
            vec![n]
        }
        None => super::netops::block_nodes(ops, o.block.as_deref()).await?,
    };
    let copies: Vec<(String, Option<azlin_proto::node_toml::Firewall>)> = nodes
        .iter()
        .map(|n| (n.name.clone(), copied(&n.name)))
        .collect();
    let mut a = set_plan(&copies, enabled, admin_from.as_deref(), o.lock_out)?;
    a.dry_run = o.dry_run;
    if o.dry_run {
        return Ok(a);
    }
    if !super::config::confirm(&format!("{}?", a.summary), o.yes)? {
        anyhow::bail!("not changed");
    }
    let want = if enabled {
        FirewallState::On
    } else {
        FirewallState::Off
    };
    let want_name = firewall_state_name(want);
    let mut body = json!({ "enabled": enabled });
    if let Some(list) = &admin_from {
        body["admin_from"] = json!(list);
    }
    // only when asked: the GUI never asks
    if o.lock_out {
        body["lock_out"] = json!(true);
    }
    let mut done: Vec<String> = Vec::new();
    let mut states = Vec::new();
    for n in &nodes {
        super::sites::admin_post(ops, n, "/admin/firewall", body.clone())
            .await
            .map_err(|e| anyhow::anyhow!("{}: {e} (done so far: {done:?})", n.name))?;
        copy_firewall(&n.name, enabled, admin_from.as_deref())?;
        done.push(format!("{}: node.toml", n.name));
        let net = super::netops::wait_net_state(ops, n, super::netops::NetWant::Firewall(want))
            .await
            .map_err(|e| {
                // on: an admin port that stops answering may be the firewall keeping azctl out
                let hint = match enabled {
                    true => " (if this machine is not in its admin_from, the firewall keeps azctl out now)",
                    false => "",
                };
                anyhow::anyhow!("{}: the node firewall is not {want_name}: {e}{hint} (done so far: {done:?})", n.name)
            })?;
        done.push(format!("{}: {want_name}", n.name));
        let fw = net.firewall;
        states.push(json!({
            "node": n.name,
            "state": fw.state,
            "admin_from": fw.admin_from,
            "peers": fw.peers,
            "error": fw.error,
        }));
    }
    // the nodes changed already: a log row that fails is a warning, not the command's error
    let summary = a.summary.clone();
    if let Some(w) = ops
        .ctl
        .log_done("ctl", "firewall-set", Some(&summary))
        .await
    {
        a.warnings.push(w);
    }
    a.finish(json!({ "done": done, "nodes": states }));
    Ok(a)
}

/// azctl's copy of node `name`'s node.toml with the change: `enabled`, and `admin_from` when
/// given; its boot peers stay (no copy: nothing to do).
fn copy_firewall(name: &str, enabled: bool, admin_from: Option<&[String]>) -> anyhow::Result<()> {
    let Some(mut fw) = copied(name) else {
        return Ok(());
    };
    fw.enabled = enabled;
    if let Some(list) = admin_from {
        fw.admin_from = list.to_vec();
    }
    let value = toml::Value::try_from(&fw).map_err(|e| anyhow::anyhow!(e.to_string()))?;
    super::netops::copy_key(name, "firewall", Some(value))
}

/// `firewall status` as text.
/// The wire word of a firewall state (`on`), as `firewall status` shows it.
pub fn firewall_state_name(s: FirewallState) -> &'static str {
    match s {
        FirewallState::Off => "off",
        FirewallState::On => "on",
        FirewallState::Failed => "failed",
    }
}

pub fn status_text(d: &StatusDoc) -> String {
    let mut out = String::new();
    for n in &d.nodes {
        out.push_str(&format!(
            "{:<6} {:<4} {:<16} provider {:<10} {:<24} node {:<8}{} -> {}\n",
            n.node,
            n.block,
            n.ip.as_deref().unwrap_or("-"),
            n.provider,
            n.provider_state,
            n.node_state.as_deref().unwrap_or("unknown"),
            match n.node_configured {
                Some(true) => " (configured on)",
                Some(false) => " (configured off)",
                None => "",
            },
            match n.protection {
                Protection::Both => "both",
                Protection::Provider => "the provider's firewall",
                Protection::Node => "the node firewall",
                Protection::Neither => "NEITHER (mutual TLS and the admin token only)",
                Protection::Unknown => "unknown",
            }
        ));
        if let Some(e) = &n.node_error {
            out.push_str(&format!("       node: {e}\n"));
        }
    }
    for b in &d.blocks {
        if let Some(w) = &b.warning {
            out.push_str(&format!("warning: {w}\n"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set_opts(
        node: Option<&str>,
        block: Option<&str>,
        enabled: Option<bool>,
        from: Option<&[&str]>,
    ) -> SetOpts {
        SetOpts {
            node: node.map(String::from),
            block: block.map(String::from),
            enabled,
            admin_from: from.map(|f| f.iter().map(|s| s.to_string()).collect()),
            lock_out: false,
            dry_run: true,
            yes: false,
        }
    }

    #[test]
    fn firewall_set_names_one_node_or_one_block_on_or_off_and_takes_only_ipv4_ranges() {
        let one = set_opts(Some("n3"), None, Some(true), Some(&["198.51.100.7"]));
        let (on, from) = set_usage("trial", &one).unwrap();
        assert!(on);
        assert_eq!(from, Some(vec!["198.51.100.7/32".to_string()]));
        let block = set_opts(None, Some("b1"), Some(false), None);
        assert_eq!(set_usage("trial", &block).unwrap(), (false, None));
        let both =
            set_usage("trial", &set_opts(Some("n3"), Some("b1"), Some(true), None)).unwrap_err();
        assert!(both.to_string().contains("--node"), "{both}");
        assert_eq!(out::kind_of(&both), out::USAGE);
        let neither = set_usage("trial", &set_opts(None, None, Some(true), None));
        assert!(neither.is_err(), "which nodes?");
        let unsaid = set_usage("trial", &set_opts(Some("n3"), None, None, None)).unwrap_err();
        assert!(unsaid.to_string().contains("--enabled"), "{unsaid}");
        let named = set_opts(Some("n3"), None, Some(true), Some(&["office"]));
        let bad = set_usage("trial", &named).unwrap_err().to_string();
        assert!(bad.contains("office"), "{bad}");
    }

    /// REVIEW28 C2-6: `firewall sync --admin-from 2001:db8:1::5` became `2001:db8:1::5/32` and a
    /// name `office/32` at the provider; the list is IPv4 ranges, written as the nodes write them,
    /// whether it comes from the flag or from `envs.<env>.admin_from`.
    #[test]
    fn c2_6_firewall_sync_takes_ipv4_ranges_only_and_writes_them_as_networks() {
        let dir = tempfile::tempdir().unwrap();
        crate::ctl::schema::tests::with_db(dir.path(), "trial", |ctl| async move {
            ctl.client
                .apply_schema(crate::ctl::control::SCHEMA_SQL)
                .await
                .unwrap();
            let cfg = CtlConfig::default();
            let api = Api::new(cfg.clone(), "trial".into(), true);
            for bad in ["2001:db8:1::5", "office", "10.0.0.0/33"] {
                let e = sync(&cfg, "trial", &ctl, &api, None, vec![bad.to_string()], true)
                    .await
                    .expect_err(bad);
                assert_eq!(out::kind_of(&e), out::USAGE, "{bad}: {e:#}");
                assert!(format!("{e:#}").contains("--admin-from"), "{e:#}");
            }
            let a = sync(
                &cfg,
                "trial",
                &ctl,
                &api,
                None,
                vec!["192.0.2.77/24".into(), "198.51.100.7".into()],
                true,
            )
            .await
            .expect("a plan");
            assert_eq!(
                a.details["admin_from"],
                json!(["192.0.2.0/24", "198.51.100.7/32"]),
                "networks, not the strings given"
            );
            // and the configured list is held to the same rule
            let mut cfg = CtlConfig::default();
            cfg.envs.entry("trial".into()).or_default().admin_from = vec!["office".into()];
            let e = sync(&cfg, "trial", &ctl, &api, None, vec![], true)
                .await
                .expect_err("a name in the configuration");
            assert!(format!("{e:#}").contains("envs.trial.admin_from"), "{e:#}");
        });
    }

    /// REVIEW28 C2-6: `config set envs.<env>.admin_from` keeps IPv4 ranges only.
    #[test]
    fn c2_6_config_set_admin_from_keeps_ipv4_ranges_only() {
        let mut cfg = CtlConfig::default();
        cfg.set("envs.trial.admin_from", "192.0.2.77/24, 198.51.100.7")
            .expect("ranges");
        assert_eq!(
            cfg.env_config("trial").admin_from,
            vec!["192.0.2.0/24".to_string(), "198.51.100.7/32".to_string()]
        );
        for bad in ["office", "2001:db8::1", "10.0.0.0/33"] {
            let e = cfg.set("envs.trial.admin_from", bad).expect_err(bad);
            assert_eq!(out::kind_of(&e), out::USAGE, "{bad}");
        }
        assert_eq!(
            cfg.env_config("trial").admin_from.len(),
            2,
            "a refused list changes nothing"
        );
    }

    /// REVIEW28 B2-4 (delta NODE-DATA 19), `config set`: a release environment refuses an
    /// `admin_from` of half the internet or more when it is set, where its nodes would clear it
    /// and close the admin port to everyone; the local stack takes it; an empty value unsets it
    /// in both; a refused value changes nothing.
    #[test]
    fn x_delta_node_data_19_config_set_holds_admin_from_to_the_rule_of_the_environments_build() {
        let mut cfg = CtlConfig::default();
        cfg.set("envs.trial.admin_from", "198.51.100.0/24").unwrap();
        for wide in ["0.0.0.0/0", "0.0.0.0/1", "198.51.100.0/24, 128.0.0.0/1"] {
            let e = cfg.set("envs.trial.admin_from", wide).expect_err(wide);
            assert_eq!(out::kind_of(&e), out::USAGE, "{wide}");
            let said = format!("{e:#}");
            assert!(
                said.contains("envs.trial.admin_from") && said.contains("half"),
                "{wide}: {said}"
            );
        }
        assert_eq!(
            cfg.env_config("trial").admin_from,
            ["198.51.100.0/24"],
            "a refused list changes nothing"
        );
        cfg.set("envs.live.admin_from", "203.0.113.0/24").unwrap();
        assert!(cfg.set("envs.live.admin_from", "0.0.0.0/0").is_err());
        // the local stack's nodes are dev builds
        cfg.set("envs.dev.admin_from", "0.0.0.0/0").unwrap();
        assert_eq!(cfg.env_config("dev").admin_from, ["0.0.0.0/0"]);
        // an empty value unsets, in a release environment too
        cfg.set("envs.trial.admin_from", "").unwrap();
        assert!(cfg.env_config("trial").admin_from.is_empty());
    }

    /// The same for `firewall sync`: the flag and the configured list are held to the rule of the
    /// environment's build before a provider's API is asked; the plan of an unset list still says
    /// "nobody" and the run refuses it (as before).
    #[test]
    fn x_delta_node_data_19_firewall_sync_refuses_half_the_internet_in_a_release_environment() {
        let dir = tempfile::tempdir().unwrap();
        crate::ctl::schema::tests::with_db(dir.path(), "trial", |ctl| async move {
            ctl.client
                .apply_schema(crate::ctl::control::SCHEMA_SQL)
                .await
                .unwrap();
            let cfg = CtlConfig::default();
            let api = Api::new(cfg.clone(), "trial".into(), true);
            for (env, from) in [("trial", "0.0.0.0/0"), ("live", "128.0.0.0/1")] {
                let e = sync(&cfg, env, &ctl, &api, None, vec![from.into()], true)
                    .await
                    .expect_err(from);
                assert_eq!(out::kind_of(&e), out::USAGE, "{from}");
                assert!(format!("{e:#}").contains("half"), "{e:#}");
            }
            // the configured list is held to it too
            let mut cfg = CtlConfig::default();
            cfg.envs.entry("trial".into()).or_default().admin_from = vec!["0.0.0.0/0".into()];
            let e = sync(&cfg, "trial", &ctl, &api, None, vec![], true)
                .await
                .expect_err("half the internet in the configuration");
            let said = format!("{e:#}");
            assert!(
                said.contains("envs.trial.admin_from") && said.contains("half"),
                "{said}"
            );
            // the local stack takes it; a narrow list is a plan
            let dev = sync(
                &cfg,
                "dev",
                &ctl,
                &api,
                None,
                vec!["0.0.0.0/0".into()],
                true,
            )
            .await
            .expect("a dev build takes it");
            assert_eq!(dev.details["admin_from"], json!(["0.0.0.0/0"]));
            let plan = sync(
                &cfg,
                "trial",
                &ctl,
                &api,
                None,
                vec!["198.51.100.0/24".into()],
                true,
            )
            .await
            .expect("a narrow list");
            assert_eq!(plan.details["admin_from"], json!(["198.51.100.0/24"]));
            // no list at all: a plan that says nobody, as before
            let none = sync(
                &CtlConfig::default(),
                "trial",
                &ctl,
                &api,
                None,
                vec![],
                true,
            )
            .await
            .expect("a plan");
            assert_eq!(none.details["admin_from"], json!([]));
        });
    }

    /// And `firewall set --admin-from`: a release environment refuses the empty list ("anyone")
    /// and half the internet, before the request; the local stack takes both.
    #[test]
    fn x_delta_node_data_19_firewall_set_holds_its_list_to_the_rule_of_the_environments_build() {
        let wide = set_opts(Some("n3"), None, Some(true), Some(&["0.0.0.0/0"]));
        let anyone = set_opts(Some("n3"), None, Some(true), Some(&[]));
        for (what, o) in [("half the internet", &wide), ("anyone", &anyone)] {
            let e = set_usage("trial", o).expect_err(what);
            assert_eq!(out::kind_of(&e), out::USAGE, "{what}");
            assert!(format!("{e:#}").contains("--admin-from"), "{what}: {e:#}");
            assert!(set_usage("live", o).is_err(), "{what}: live is a release");
            assert!(set_usage("dev", o).is_ok(), "{what}: a dev build takes it");
        }
        // no --admin-from keeps each node's own
        let keep = set_opts(Some("n3"), None, Some(true), None);
        assert_eq!(set_usage("trial", &keep).unwrap(), (true, None));
    }

    /// The class: no site of azctl applies the dev rule by hand. `netops::admin_from()` is the
    /// dev rule for callers that hold no `AdminFrom` yet; azctl's callers read a list for the
    /// environment's build ([`Env::admin_from`]).
    #[test]
    fn x_delta_node_data_19_no_azctl_site_applies_the_dev_rule_by_hand() {
        use azlin_proto::pins::gate::{Gate, Needle, Root};
        Gate {
            name: "netops::admin_from (the dev rule) in azctl",
            roots: &[Root {
                dir: "iso/crates/azctl/src",
                min_files: 100,
            }],
            needles: vec![Needle::text(
                "netops::admin_from(",
                &["    let from = azlin_proto::netops::admin_from(&list)?;"],
                &["    let from = Env::of(env).admin_from(&list)?;"],
            )],
            allows: &[],
        }
        .run();
    }

    /// REVIEW28 C2-7: a new list is held to the one who sets it. The plan says the node refuses a
    /// list without this machine's address, and what `--lock-out` changes; the flag goes into the
    /// request body, and a plan without a list says nothing of it.
    #[test]
    fn c2_7_the_plan_says_the_node_refuses_a_list_without_this_machine_and_what_lock_out_changes() {
        let nodes = vec![("n1".to_string(), None)];
        let list = ["198.51.100.0/24".to_string()];
        let plain = set_plan(&nodes, true, Some(&list), false).unwrap();
        let w = plain.warnings.join("\n");
        assert!(w.contains("refuses") && w.contains("--lock-out"), "{w}");
        let forced = set_plan(&nodes, true, Some(&list), true).unwrap();
        let w = forced.warnings.join("\n");
        assert!(w.contains("--lock-out: the nodes take"), "{w}");
        let kept = set_plan(&nodes, true, None, false).unwrap();
        assert!(!kept.warnings.join("\n").contains("--lock-out"));
        let anyone = set_plan(&nodes, true, Some(&[]), false).unwrap();
        assert!(!anyone.warnings.join("\n").contains("--lock-out"));
        assert!(!SetOpts::default().lock_out);
    }

    #[test]
    fn the_firewall_set_plan_goes_node_by_node_and_warns_what_it_opens_or_takes_away() {
        let fw = |enabled: bool, from: &[&str]| azlin_proto::node_toml::Firewall {
            enabled,
            admin_from: from.iter().map(|s| s.to_string()).collect(),
            peers: vec![],
        };
        let nodes = vec![
            ("n1".to_string(), Some(fw(false, &["198.51.100.7/32"]))),
            ("n2".to_string(), None),
        ];
        let on = set_plan(&nodes, true, None, false).unwrap();
        assert_eq!(on.action, "firewall set");
        assert!(on.dry_run && !on.done);
        let said = &on.summary;
        assert!(said.contains(" on") && said.contains("n1, n2"), "{said}");
        let steps = &on.steps;
        assert_eq!(steps.len(), 4, "{steps:?}");
        let post = "POST /admin/firewall";
        assert!(steps[0].starts_with(&format!("n1: {post}")), "{steps:?}");
        assert!(steps[1].starts_with("n1: wait"), "{steps:?}");
        assert!(steps[2].starts_with(&format!("n2: {post}")), "{steps:?}");
        let range = "198.51.100.7/32";
        assert!(steps[0].contains(range), "n1 keeps its own: {steps:?}");
        let w = on.warnings.join("\n");
        assert!(w.contains("n1") && w.contains(range), "only there: {w}");
        assert!(w.contains("n2") && w.contains("no copy"), "unknown: {w}");
        assert!(!on.is_destructive());
        let anyone = set_plan(&nodes, true, Some(&[]), false).unwrap();
        let w = anyone.warnings.join("\n");
        assert!(w.contains("anyone"), "{w}");
        let off = set_plan(&nodes, false, None, false).unwrap();
        assert!(off.summary.contains(" off"), "{}", off.summary);
        assert!(off.is_destructive(), "it takes a protection away");
        let w = off.warnings.join("\n");
        assert!(w.contains("mutual TLS"), "{w}");
        assert_eq!(off.details["enabled"], false);
        assert!(set_plan(&[], true, None, false).is_err(), "no node");
        // REVIEW28 B2-4: a range that covers half the internet is warned about, a narrow one is not
        let wide = ["0.0.0.0/0".to_string()];
        let w = set_plan(&nodes, true, Some(&wide), false)
            .unwrap()
            .warnings
            .join("\n");
        assert!(w.contains("covers half the internet"), "{w}");
        let narrow = ["198.51.100.0/24".to_string()];
        let w = set_plan(&nodes, true, Some(&narrow), false)
            .unwrap()
            .warnings
            .join("\n");
        assert!(!w.contains("half the internet"), "{w}");
    }

    #[test]
    fn firewall_set_reads_its_switches_from_the_command_line() {
        use clap::Parser;
        let argv = [
            "azctl",
            "firewall",
            "set",
            "--node",
            "n3",
            "--enabled",
            "false",
            "--admin-from",
            "198.51.100.7/32,192.0.2.0/24",
            "--dry-run",
        ];
        let cli = super::super::Cli::try_parse_from(argv).unwrap();
        let super::super::Cmd::Firewall {
            cmd:
                super::super::FirewallCmd::Set {
                    node,
                    block,
                    enabled,
                    admin_from,
                    lock_out,
                    dry_run,
                },
        } = cli.cmd
        else {
            panic!("firewall set");
        };
        assert_eq!(node.as_deref(), Some("n3"));
        assert_eq!((block, enabled, dry_run), (None, Some(false), true));
        let ranges = vec!["198.51.100.7/32".to_string(), "192.0.2.0/24".to_string()];
        assert_eq!(admin_from, Some(ranges));
        assert!(!lock_out, "asked for only on request");
        // REVIEW28 C2-7: the flag that applies a list without this machine in it
        let forced = [
            "azctl",
            "firewall",
            "set",
            "--node",
            "n3",
            "--enabled",
            "true",
            "--admin-from",
            "198.51.100.0/24",
            "--lock-out",
        ];
        let cli = super::super::Cli::try_parse_from(forced).unwrap();
        let super::super::Cmd::Firewall {
            cmd: super::super::FirewallCmd::Set { lock_out, .. },
        } = cli.cmd
        else {
            panic!("firewall set --lock-out");
        };
        assert!(lock_out);
    }

    /// Whether `ip` is inside `cidr` (IPv4).
    fn holds(cidr: &str, ip: &str) -> bool {
        let (net, len) = cidr.split_once('/').unwrap();
        let len: u32 = len.parse().unwrap();
        let net: u32 = net.parse::<std::net::Ipv4Addr>().unwrap().into();
        let ip: u32 = ip.parse::<std::net::Ipv4Addr>().unwrap().into();
        let mask = if len == 0 { 0 } else { u32::MAX << (32 - len) };
        net & mask == ip & mask
    }

    #[test]
    fn peers_that_do_not_fit_share_the_narrowest_covering_ranges() {
        let peers: Vec<String> = ["203.0.113.11", "203.0.113.12", "198.51.100.20"]
            .map(String::from)
            .to_vec();
        assert_eq!(
            cover(&peers, 3),
            Some(vec![
                "203.0.113.11/32".to_string(),
                "203.0.113.12/32".to_string(),
                "198.51.100.20/32".to_string()
            ]),
            "a /32 each when they fit"
        );
        let two = cover(&peers, 2).unwrap();
        assert_eq!(two.len(), 2, "{two:?}");
        assert!(
            two.contains(&"203.0.113.8/29".to_string()),
            "the two closest merged into their common prefix: {two:?}"
        );
        assert!(two.contains(&"198.51.100.20/32".to_string()), "{two:?}");
        let one = cover(&peers, 1).unwrap();
        assert_eq!(one.len(), 1);
        assert!(peers.iter().all(|p| holds(&one[0], p)), "{one:?}");
        assert_eq!(cover(&peers, 0), None);
        assert_eq!(cover(&[], 0), Some(vec![]));
        assert_eq!(cover(&["not an ip".to_string()], 1), None);
    }

    #[test]
    fn a_node_is_protected_by_its_provider_by_its_own_firewall_by_both_or_by_neither() {
        assert_eq!(protection(Some(true), Some(true)), Protection::Both);
        assert_eq!(protection(Some(true), Some(false)), Protection::Provider);
        assert_eq!(protection(Some(true), None), Protection::Provider);
        assert_eq!(protection(Some(false), Some(true)), Protection::Node);
        assert_eq!(protection(None, Some(true)), Protection::Node);
        assert_eq!(protection(Some(false), Some(false)), Protection::Neither);
        assert_eq!(protection(None, Some(false)), Protection::Unknown);
        assert_eq!(protection(Some(false), None), Protection::Unknown);
        let rows = vec![
            ("n1".to_string(), Protection::Node),
            ("n2".to_string(), Protection::Neither),
            ("n3".to_string(), Protection::Unknown),
        ];
        let w = block_warning("b1", &rows).expect("a node with neither");
        assert!(
            w.contains("b1") && w.contains("n2") && w.contains("1 of 3"),
            "{w}"
        );
        assert!(w.contains("mutual TLS"), "{w}");
        assert_eq!(block_warning("b1", &rows[..1]), None);
    }
}
