//! The nodes' network operations: `azctl dns stale` (the names each node serves from a
//! stale answer, from its `/admin/status`), `azctl dns forget <name> [--node <id>|--all]` (the
//! operator's word that a name really does not exist any more: the signed `node_config` row
//! `dns_forget:<name>`, azlin_proto::netops::DnsForget, which the nodes apply at their next poll),
//! and `azctl vswitch set|status` (the opt-in vSwitch: node.toml `[vswitch]` through each node's
//! admin port, then the signed `vswitch_addr:<id>` rows that move the cluster traffic onto it).

use azlin_proto::control::Node;
use azlin_proto::netops::{normalize_name, valid_dns_name, DnsForget};
use serde::Serialize;
use serde_json::{json, Value};

use super::control::Ctl;
use super::ops::Ops;
use super::out::{self, Action};

/// The forget request for `name` on the node `node` (its name `n3` or its id `3`), or on every
/// node (`all`, also when neither is given), made at `at`.
pub fn forget_request(
    name: &str,
    node: Option<&str>,
    all: bool,
    nodes: &[Node],
    at: i64,
) -> Result<DnsForget, String> {
    let normalized = normalize_name(name);
    if !valid_dns_name(&normalized) {
        return Err(format!("{name:?} is not a DNS name"));
    }
    let nodes = match (node, all) {
        (Some(_), true) => return Err("give --node <id> or --all, not both".into()),
        (Some(which), false) => {
            let n = find_node(nodes, which)
                .ok_or_else(|| format!("no node {which} in Turso (`azctl node list`)"))?;
            Some(vec![n.id])
        }
        (None, _) => None,
    };
    Ok(DnsForget {
        name: normalized,
        at,
        nodes,
    })
}

/// `azctl dns forget`: the plan (`--dry-run`), else - after the question in the operator's words
/// ("this name really does not exist any more - forget it?") - the signed row.
pub async fn forget(
    ctl: &Ctl,
    name: &str,
    node: Option<&str>,
    all: bool,
    dry_run: bool,
    yes: bool,
) -> anyhow::Result<Action> {
    let nodes = ctl.nodes(None).await?;
    let f = forget_request(name, node, all, &nodes, azinit::util::now())
        .map_err(|e| out::err(out::USAGE, e))?;
    let on = match &f.nodes {
        None => "every node".to_string(),
        Some(ids) => ids
            .iter()
            .map(|id| format!("n{id}"))
            .collect::<Vec<_>>()
            .join(", "),
    };
    // the operator's own words: the plan's summary is the GUI confirm's title
    let mut a = Action::new(
        "dns forget",
        dry_run,
        format!(
            "{}: this name really doesn't exist any more - forget it (on {on})",
            f.name
        ),
    );
    a.destructive = true;
    a.steps.push(format!(
        "node_config {} = {:?}, signed: at the next poll (30 s) {on} drops {} from its resolver's \
         cache and dns-cache.json and logs a dns_forget event; the next lookup asks the resolvers",
        f.key(),
        f.value(),
        f.name
    ));
    a.warnings.push(format!(
        "while the resolvers answer NXDOMAIN for {}, nothing reaches it any more: only for a name \
         that really does not exist any more",
        f.name
    ));
    a.details = json!({
        "name": f.name,
        "key": f.key(),
        "value": f.value(),
        "nodes": f.nodes,
    });
    if dry_run {
        return Ok(a);
    }
    let question = format!("{}?", a.summary);
    if !super::config::confirm(&question, yes)? {
        anyhow::bail!("not forgotten");
    }
    ctl.node_config_set(&f.key(), &f.value()).await?;
    ctl.rollout_log(
        "ctl",
        "dns-forget",
        Some(&format!("{} {}", f.key(), f.value())),
    )
    .await?;
    a.finish(json!({ "name": f.name, "nodes": f.nodes, "at": f.at }));
    Ok(a)
}

/// One name a node serves stale.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StaleRow {
    /// The name as the node's cache keys it (lower case); `dns forget` takes it.
    pub name: String,
    /// The addresses the node keeps serving for it.
    pub addrs: Vec<String>,
    /// When a resolver last gave this answer (unix seconds).
    pub answered_at: i64,
    /// Since when the node serves it stale (unix seconds).
    pub stale_since: i64,
    /// A resolver said the name does not exist: the case `dns forget` is for.
    pub nxdomain: bool,
    /// The name is in the operator's own zones (why it is kept over an NXDOMAIN).
    pub own: bool,
    /// What the resolvers said last.
    pub error: String,
}

/// One node's line of `dns stale`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NodeStale {
    /// The node's name (`--node` of the forget).
    pub node: String,
    /// The node's id.
    pub node_id: i64,
    /// Its admin port answered; else `error` says why and `names` is empty.
    pub reachable: bool,
    /// Why the node did not answer.
    pub error: Option<String>,
    /// The operator's zones the node keeps stale answers for over an NXDOMAIN.
    pub own_zones: Vec<String>,
    /// The names it serves stale, oldest first.
    pub names: Vec<StaleRow>,
}

/// `azctl dns stale --json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StaleDoc {
    /// One line per node of the environment (or the one asked for).
    pub nodes: Vec<NodeStale>,
    /// How many names are served stale over all nodes.
    pub total: usize,
}

/// The most stale names read per node (the node keeps at most 256 names).
const MAX_ROWS: usize = 256;

/// The stale names in a node's `/admin/status` (`dns.stale_names`).
pub fn stale_rows(status: &Value) -> Vec<StaleRow> {
    status["dns"]["stale_names"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or(&[])
        .iter()
        .take(MAX_ROWS)
        .filter_map(|r| {
            Some(StaleRow {
                name: r["name"].as_str()?.to_string(),
                addrs: r["addrs"]
                    .as_array()?
                    .iter()
                    .filter_map(|a| a.as_str().map(String::from))
                    .collect(),
                answered_at: r["answered_at"].as_i64()?,
                stale_since: r["stale_since"].as_i64()?,
                nxdomain: r["nxdomain"].as_bool().unwrap_or(false),
                own: r["own"].as_bool().unwrap_or(false),
                error: r["error"].as_str().unwrap_or("").to_string(),
            })
        })
        .collect()
}

/// `azctl dns stale [--node <id>]`: every node's `/admin/status` (the admin port and token).
pub async fn stale(ops: &Ops, only: Option<&str>) -> anyhow::Result<StaleDoc> {
    let all = ops.ctl.nodes(None).await?;
    let nodes: Vec<&Node> = match only {
        Some(which) => vec![find_node(&all, which)
            .ok_or_else(|| out::err(out::NOT_FOUND, format!("no node {which} in Turso")))?],
        None => all.iter().collect(),
    };
    let mut out_nodes = Vec::new();
    for n in nodes {
        out_nodes.push(match ops.admin_get(n, "/admin/status").await {
            Ok(text) => {
                let v: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
                NodeStale {
                    node: n.name.clone(),
                    node_id: n.id,
                    reachable: true,
                    error: None,
                    own_zones: v["dns"]["own_zones"]
                        .as_array()
                        .map(Vec::as_slice)
                        .unwrap_or(&[])
                        .iter()
                        .filter_map(|z| z.as_str().map(String::from))
                        .collect(),
                    names: stale_rows(&v),
                }
            }
            Err(e) => NodeStale {
                node: n.name.clone(),
                node_id: n.id,
                reachable: false,
                error: Some(e),
                own_zones: Vec::new(),
                names: Vec::new(),
            },
        });
    }
    let total = out_nodes.iter().map(|n| n.names.len()).sum();
    Ok(StaleDoc {
        nodes: out_nodes,
        total,
    })
}

/// `dns stale` as text.
pub fn stale_text(d: &StaleDoc) -> String {
    let mut out = String::new();
    for n in &d.nodes {
        if !n.reachable {
            out.push_str(&format!(
                "{}: not reachable ({})\n",
                n.node,
                n.error.as_deref().unwrap_or("?")
            ));
            continue;
        }
        if n.names.is_empty() {
            out.push_str(&format!("{}: no name served stale\n", n.node));
            continue;
        }
        for r in &n.names {
            out.push_str(&format!(
                "{}: {} -> {} (answered {}, stale since {}{}{}): {}\n  forget it: azctl dns forget {} --node {}\n",
                n.node,
                r.name,
                r.addrs.join(", "),
                azlin_proto::time::rfc3339(r.answered_at),
                azlin_proto::time::rfc3339(r.stale_since),
                if r.nxdomain { ", NXDOMAIN" } else { "" },
                if r.own { ", the operator's zone" } else { "" },
                r.error,
                r.name,
                n.node
            ));
        }
    }
    out.push_str(&format!("{} name(s) served stale\n", d.total));
    out
}

/// The node `which` names (`n3` or `3`).
pub fn find_node<'a>(nodes: &'a [Node], which: &str) -> Option<&'a Node> {
    let which = which.trim();
    nodes.iter().find(|n| {
        n.name.eq_ignore_ascii_case(which) || which.parse::<i64>().is_ok_and(|id| id == n.id)
    })
}

// ---- `azctl vswitch` -------------------------------------------------------------------------

/// Node `id`'s address in `subnet` (`10.42.0.0/24`): the network plus the id, with the prefix
/// (`10.42.0.3/24`); an id that is no host of the subnet is refused.
pub fn vswitch_address(subnet: &str, id: i64) -> Result<String, String> {
    let (net, prefix) = subnet
        .trim()
        .split_once('/')
        .ok_or_else(|| format!("{subnet:?}: a subnet with its prefix (10.42.0.0/24)"))?;
    let net: std::net::Ipv4Addr = net
        .parse()
        .map_err(|_| format!("{subnet:?} is no IPv4 subnet"))?;
    let prefix: u8 = prefix
        .parse()
        .ok()
        .filter(|p| (8..=30).contains(p))
        .ok_or_else(|| format!("{subnet:?}: the prefix is 8 to 30 bits"))?;
    if !net.is_private() {
        return Err(format!("{subnet} is not a private subnet"));
    }
    let host_bits = 32 - u32::from(prefix);
    let hosts = u32::MAX >> (32 - host_bits);
    let base = u32::from(net) & !hosts;
    let host = u32::try_from(id)
        .ok()
        .filter(|h| *h >= 1 && *h < hosts)
        .ok_or_else(|| format!("node id {id} is no host of {subnet}: give its --address"))?;
    Ok(format!(
        "{}/{prefix}",
        std::net::Ipv4Addr::from(base | host)
    ))
}

/// One step of `vswitch set`, in order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "step", rename_all = "snake_case")]
pub enum VswitchStep {
    /// `POST /admin/vswitch` with node.toml's new `[vswitch]` (none: remove it).
    Section {
        node: String,
        vswitch: Option<azlin_proto::node_toml::Vswitch>,
    },
    /// Wait until the node reports its VLAN up.
    WaitUp { node: String },
    /// The signed row `vswitch_addr:<id>` (empty: off).
    Row {
        node: String,
        key: String,
        value: String,
    },
}

/// The steps for `nodes`: on (`vlan` Some) every node's section first, then the waits, then the
/// rows (a peer dials a private address only once both have one and it is up); off (`vlan` None)
/// the rows emptied first (the peers go back to the public addresses), then the sections removed.
/// `addresses`: each node's address with its prefix.
pub fn vswitch_steps(
    nodes: &[Node],
    vlan: Option<(u16, u16)>,
    addresses: &[(i64, String)],
) -> Vec<VswitchStep> {
    let addr_of = |id: i64| {
        addresses
            .iter()
            .find(|(i, _)| *i == id)
            .map(|(_, a)| a.clone())
    };
    let mut out = Vec::new();
    match vlan {
        Some((vlan_id, mtu)) => {
            let on: Vec<(&Node, String)> = nodes
                .iter()
                .filter_map(|n| addr_of(n.id).map(|a| (n, a)))
                .collect();
            for (n, a) in &on {
                out.push(VswitchStep::Section {
                    node: n.name.clone(),
                    vswitch: Some(azlin_proto::node_toml::Vswitch {
                        vlan_id,
                        address: a.clone(),
                        mtu,
                        iface: None,
                    }),
                });
            }
            for (n, _) in &on {
                out.push(VswitchStep::WaitUp {
                    node: n.name.clone(),
                });
            }
            for (n, a) in &on {
                out.push(VswitchStep::Row {
                    node: n.name.clone(),
                    key: azlin_proto::netops::vswitch_key(n.id),
                    value: a.split('/').next().unwrap_or("").to_string(),
                });
            }
        }
        None => {
            for n in nodes {
                out.push(VswitchStep::Row {
                    node: n.name.clone(),
                    key: azlin_proto::netops::vswitch_key(n.id),
                    value: String::new(),
                });
            }
            for n in nodes {
                out.push(VswitchStep::Section {
                    node: n.name.clone(),
                    vswitch: None,
                });
            }
        }
    }
    out
}

/// One node's line of `vswitch status`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct VswitchRow {
    /// The node's name.
    pub node: String,
    /// The node's id (the row's key `vswitch_addr:<id>`).
    pub node_id: i64,
    /// The signed row's address (none: off).
    pub row: Option<String>,
    /// What the node says (`net.vswitch`: `off`, `up`, `failed`; none: no answer).
    pub state: Option<String>,
    /// The VLAN link init made (`vlan<id>`).
    pub iface: Option<String>,
    /// The address the VLAN is up with, with its prefix; `in_use` compares it to the row.
    pub address: Option<String>,
    /// The VLAN id node.toml names.
    pub vlan_id: Option<u64>,
    /// The link's MTU.
    pub mtu: Option<u64>,
    /// Why the VLAN is not up.
    pub error: Option<String>,
    /// The peers dial this node on the vSwitch (a row, and its VLAN up).
    pub in_use: bool,
}

/// A node's line from its row and its `/admin/status` (`status`: none when it did not answer).
pub fn vswitch_row(n: &Node, row: Option<String>, status: Option<&Value>) -> VswitchRow {
    let v = status.map(|s| &s["net"]["vswitch"]);
    let text = |k: &str| v.and_then(|v| v[k].as_str()).map(String::from);
    let num = |k: &str| v.and_then(|v| v[k].as_u64());
    let state = text("state");
    let address = text("address");
    let row = row.filter(|r| !r.trim().is_empty());
    let in_use = state.as_deref() == Some("up")
        && row.is_some()
        && address.as_deref().and_then(|a| a.split('/').next()) == row.as_deref();
    VswitchRow {
        node: n.name.clone(),
        node_id: n.id,
        row,
        state,
        iface: text("iface"),
        address,
        vlan_id: num("vlan_id"),
        mtu: num("mtu"),
        error: text("error"),
        in_use,
    }
}

/// `azctl vswitch status --json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct VswitchDoc {
    /// One line per node of the block (or of every block).
    pub nodes: Vec<VswitchRow>,
    /// Every node on the vSwitch is up there (or none is configured).
    pub ok: bool,
}

/// The signed rows `vswitch_addr:<id>` of every node.
async fn vswitch_rows(ctl: &Ctl) -> anyhow::Result<std::collections::BTreeMap<i64, String>> {
    let rows = ctl
        .rows(
            "select key, value from node_config where key like ?",
            azlin_proto::args![format!("{}%", azlin_proto::netops::VSWITCH_ADDR_PREFIX)],
        )
        .await?;
    Ok(rows
        .iter()
        .filter_map(|r| {
            let id = r
                .get("key")?
                .strip_prefix(azlin_proto::netops::VSWITCH_ADDR_PREFIX)?
                .parse()
                .ok()?;
            Some((id, r.get("value")?.clone()))
        })
        .collect())
}

/// `azctl vswitch status [--block]`: per node the signed row, what its VLAN reports and whether
/// the peers dial it there. Read-only.
pub async fn vswitch_status(ops: &Ops, block: Option<&str>) -> anyhow::Result<VswitchDoc> {
    let rows = vswitch_rows(&ops.ctl).await?;
    let nodes = block_nodes(ops, block).await?;
    let mut out = Vec::new();
    for n in &nodes {
        let status = ops
            .admin_get(n, "/admin/status")
            .await
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok());
        out.push(vswitch_row(n, rows.get(&n.id).cloned(), status.as_ref()));
    }
    let ok = out.iter().all(|r| r.row.is_none() || r.in_use);
    Ok(VswitchDoc { nodes: out, ok })
}

/// The nodes of `block` (every node without one).
pub async fn block_nodes(ops: &Ops, block: Option<&str>) -> anyhow::Result<Vec<Node>> {
    let all = ops.ctl.nodes(None).await?;
    let Some(name) = block else {
        return Ok(all);
    };
    let b = ops
        .ctl
        .blocks()
        .await?
        .into_iter()
        .find(|b| b.name == name)
        .ok_or_else(|| out::err(out::NOT_FOUND, format!("no block {name}")))?;
    Ok(all.into_iter().filter(|n| n.block_id == b.id).collect())
}

/// `vswitch status` as text.
pub fn vswitch_text(d: &VswitchDoc) -> String {
    let mut out = String::new();
    for r in &d.nodes {
        out.push_str(&format!(
            "{:<6} row {:<14} vlan {:<8} {:<20} {}{}\n",
            r.node,
            r.row.as_deref().unwrap_or("-"),
            r.state.as_deref().unwrap_or("unknown"),
            r.address.as_deref().unwrap_or("-"),
            if r.in_use {
                "the peers dial it on the vSwitch"
            } else {
                "the peers dial its public address"
            },
            r.error
                .as_deref()
                .map(|e| format!(" ({e})"))
                .unwrap_or_default()
        ));
    }
    out
}

/// What `vswitch set` is asked.
#[derive(Debug, Clone, Default)]
pub struct VswitchOpts {
    /// Only this block's nodes (none: every node).
    pub block: Option<String>,
    /// One node only (`n3` or `3`), with `address`.
    pub node: Option<String>,
    /// The node's address with its prefix, with `node`.
    pub address: Option<String>,
    /// The VLAN id Robot gave the vSwitch (needed unless `off`).
    pub vlan: Option<u16>,
    /// A private subnet: each node gets the subnet plus its id.
    pub subnet: Option<String>,
    /// The VLAN's MTU (the vSwitch carries 1400).
    pub mtu: u16,
    /// Turn it off: the rows emptied, then the sections removed.
    pub off: bool,
    /// Only the plan.
    pub dry_run: bool,
    /// The answer to the question before the run (`--yes`).
    pub yes: bool,
}

/// The manual Hetzner steps `vswitch set` cannot do (Robot has no API call for them that this
/// tool uses): the plan's warnings.
pub const MANUAL_STEPS: [&str; 3] = [
    "Robot -> Server -> vSwitches: order a vSwitch (it gets a VLAN id 4000-4091); it is free for dedicated servers in one location group",
    "Robot -> the vSwitch -> add every server of the block to it (a server can be in up to 5 vSwitches); the VLAN is usable a few minutes later",
    "the vSwitch carries MTU 1400 and no DHCP: the addresses come from this command, a private subnet nobody else uses in the block",
];

/// `azctl vswitch set`: the plan (`--dry-run`), else the steps one by one, stopping at the first
/// node whose VLAN does not come up (the rows of the nodes that did are written).
pub async fn vswitch_set(ops: &Ops, o: &VswitchOpts) -> anyhow::Result<Action> {
    let mut nodes = block_nodes(ops, o.block.as_deref()).await?;
    if let Some(which) = &o.node {
        nodes = vec![find_node(&nodes, which)
            .cloned()
            .ok_or_else(|| out::err(out::NOT_FOUND, format!("no node {which}")))?];
    }
    let (vlan, addresses) = if o.off {
        (None, Vec::new())
    } else {
        let vlan_id = o.vlan.ok_or_else(|| {
            out::err(
                out::USAGE,
                "--vlan <id> (Robot shows it for the vSwitch), or --off",
            )
        })?;
        let mut addresses = Vec::new();
        for n in &nodes {
            let a = match (&o.address, &o.subnet) {
                (Some(a), _) if o.node.is_some() => a.clone(),
                (_, Some(subnet)) => vswitch_address(subnet, n.id).map_err(|e| out::err(out::USAGE, e))?,
                _ => return Err(out::err(out::USAGE, "--subnet <cidr> (each node gets the subnet plus its id), or --node <n> --address <ip/prefix>")),
            };
            let check = azlin_proto::node_toml::Vswitch {
                vlan_id,
                address: a.clone(),
                mtu: o.mtu,
                iface: None,
            };
            azlin_proto::netops::validate_vswitch(&check)
                .map_err(|e| out::err(out::USAGE, format!("{}: {e}", n.name)))?;
            addresses.push((n.id, a));
        }
        (Some((vlan_id, o.mtu)), addresses)
    };
    let steps = vswitch_steps(&nodes, vlan, &addresses);
    let summary = match vlan {
        Some((id, mtu)) => format!(
            "{} node(s) onto the vSwitch VLAN {id} (MTU {mtu})",
            nodes.len()
        ),
        None => format!("{} node(s) off the vSwitch", nodes.len()),
    };
    let mut a = Action::new("vswitch set", o.dry_run, summary);
    for st in &steps {
        a.steps.push(match st {
            VswitchStep::Section { node, vswitch: Some(v) } => format!(
                "{node}: POST /admin/vswitch with its admin token: node.toml [vswitch] vlan_id {}, address {}, mtu {}; init brings up vlan{} on the uplink",
                v.vlan_id, v.address, v.mtu, v.vlan_id
            ),
            VswitchStep::Section { node, vswitch: None } => {
                format!("{node}: POST /admin/vswitch {{\"vswitch\": null}}: node.toml without [vswitch]; init removes the VLAN")
            }
            VswitchStep::WaitUp { node } => format!("{node}: wait until its /admin/status says the VLAN is up (60 s)"),
            VswitchStep::Row { node, key, value } if value.is_empty() => format!(
                "{node}: node_config {key} = \"\", signed: the peers dial its public address again at their next poll"
            ),
            VswitchStep::Row { node, key, value } => format!(
                "{node}: node_config {key} = {value}, signed: a peer with an address on the vSwitch dials it there once it answers"
            ),
        });
    }
    if vlan.is_some() {
        for m in MANUAL_STEPS {
            a.warnings.push(format!("by hand, before: {m}"));
        }
        if let Some((id, _)) = vlan {
            if !azlin_proto::netops::HETZNER_VLAN_IDS.contains(&id) {
                a.warnings.push(format!("VLAN {id} is outside Robot's 4000-4091: fine for your own switch, not for a Hetzner vSwitch"));
            }
        }
        if o.mtu != azlin_proto::node_toml::DEFAULT_VSWITCH_MTU {
            a.warnings.push(format!(
                "MTU {} instead of the vSwitch's 1400: larger frames are dropped there",
                o.mtu
            ));
        }
    }
    a.details = json!({ "steps": steps });
    if o.dry_run {
        return Ok(a);
    }
    if !super::config::confirm(&format!("{}?", a.summary), o.yes)? {
        anyhow::bail!("not changed");
    }
    let mut done = Vec::new();
    for st in &steps {
        match st {
            VswitchStep::Section { node, vswitch } => {
                let n = find_node(&nodes, node).ok_or_else(|| anyhow::anyhow!("{node}: gone"))?;
                post_vswitch(ops, n, vswitch.as_ref())
                    .await
                    .map_err(|e| anyhow::anyhow!("{node}: {e} (done so far: {done:?})"))?;
                done.push(format!("{node}: node.toml"));
            }
            VswitchStep::WaitUp { node } => {
                let n = find_node(&nodes, node).ok_or_else(|| anyhow::anyhow!("{node}: gone"))?;
                wait_up(ops, n).await.map_err(|e| {
                    anyhow::anyhow!("{node}: {e}; its row is not written, the peers keep its public address (done so far: {done:?})")
                })?;
                done.push(format!("{node}: VLAN up"));
            }
            VswitchStep::Row { node, key, value } => {
                ops.ctl.node_config_set(key, value).await?;
                done.push(format!("{node}: {key}"));
            }
        }
    }
    ops.ctl
        .rollout_log("ctl", "vswitch-set", Some(&a.summary))
        .await?;
    a.finish(json!({ "done": done }));
    Ok(a)
}

/// `POST /admin/vswitch` on node `n` with its admin token; azctl's node.toml copy follows.
async fn post_vswitch(
    ops: &Ops,
    n: &Node,
    v: Option<&azlin_proto::node_toml::Vswitch>,
) -> anyhow::Result<()> {
    let token = ops
        .admin_token(n)
        .ok_or_else(|| anyhow::anyhow!("no admin token for {} on this machine", n.name))?;
    let base = ops
        .checked_admin_url(n)
        .await
        .map_err(|e| anyhow::anyhow!(e))?;
    let r = ops
        .http
        .post(format!("{base}/admin/vswitch"))
        .bearer_auth(token)
        .json(&json!({ "vswitch": v }))
        .timeout(std::time::Duration::from_secs(60))
        .send()
        .await?;
    let status = r.status();
    let text = r.text().await.unwrap_or_default();
    anyhow::ensure!(
        status.is_success(),
        "{status}: {}",
        text.chars().take(300).collect::<String>()
    );
    copy_vswitch(&n.name, v)
}

/// azctl's copy of node `name`'s node.toml (`<config dir>/nodes/<name>.toml`) with the same
/// `[vswitch]` (no copy: nothing to do).
fn copy_vswitch(name: &str, v: Option<&azlin_proto::node_toml::Vswitch>) -> anyhow::Result<()> {
    let value = v
        .map(toml::Value::try_from)
        .transpose()
        .map_err(|e| anyhow::anyhow!(e.to_string()))?;
    copy_key(name, "vswitch", value)
}

/// azctl's copy of node `name`'s node.toml (`<config dir>/nodes/<name>.toml`) with its
/// top-level `key` set to `value`, or removed for none. Without a copy there is nothing to do:
/// `firewall status` and the plans then say they do not know the node's settings.
pub fn copy_key(name: &str, key: &str, value: Option<toml::Value>) -> anyhow::Result<()> {
    let p = super::config::config_dir()
        .join("nodes")
        .join(format!("{name}.toml"));
    let Ok(text) = std::fs::read_to_string(&p) else {
        return Ok(());
    };
    let out = match value {
        Some(v) => azlin_proto::node_toml::set_key(&text, key, v),
        None => azlin_proto::node_toml::remove_key(&text, key),
    }
    .map_err(|e| anyhow::anyhow!(e))?;
    std::fs::write(&p, out)?;
    Ok(())
}

/// Until node `n` reports its VLAN up.
async fn wait_up(ops: &Ops, n: &Node) -> Result<(), String> {
    wait_net_state(ops, n, "vswitch", "up")
        .await
        .map(|_| ())
        .map_err(|e| format!("the VLAN did not come up: {e}"))
}

/// Until node `n`'s `/admin/status` says `net.<part>.state` is `want` (60 s at most; a `failed`
/// state that lasts 10 s ends it with the node's reason). Answers `net.<part>` as the node said
/// it last. A node without `net` (no init runs it, or a release before the network extras)
/// ends it at once: nothing there applies node.toml's change.
pub async fn wait_net_state(ops: &Ops, n: &Node, part: &str, want: &str) -> Result<Value, String> {
    let started = std::time::Instant::now();
    let mut failed_since: Option<std::time::Instant> = None;
    let mut unanswered = String::new();
    loop {
        match ops.admin_get(n, "/admin/status").await {
            Ok(text) => {
                let v: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
                if v["net"].is_null() {
                    return Err("the node reports no network status: no init applies it".into());
                }
                let section = v["net"][part].clone();
                match section["state"].as_str() {
                    Some(s) if s == want => return Ok(section),
                    Some("failed") => {
                        let since = *failed_since.get_or_insert_with(std::time::Instant::now);
                        if since.elapsed() >= std::time::Duration::from_secs(10) {
                            let why = section["error"].as_str().unwrap_or("no reason given");
                            return Err(format!("failed: {why}"));
                        }
                    }
                    _ => failed_since = None,
                }
            }
            Err(e) => unanswered = e,
        }
        if started.elapsed() >= std::time::Duration::from_secs(60) {
            return Err(match unanswered.as_str() {
                "" => format!("not {want} within 60 s"),
                e => format!("not {want} within 60 s; the admin port did not answer: {e}"),
            });
        }
        tokio::time::sleep(std::time::Duration::from_secs(3)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(id: i64) -> Node {
        Node {
            id,
            block_id: 1,
            slot: id as u32,
            name: format!("n{id}"),
            sign_pubkey: String::new(),
            box_pubkey: String::new(),
            cluster_addr: format!("203.0.113.{id}:7000"),
            public_url: format!("https://n{id}.s3.azlin.io"),
            desired_release: None,
            created_at: 0,
            ipv4: Some(format!("203.0.113.{id}")),
            ipv6: None,
            site: None,
            profile: None,
            datacenter: None,
        }
    }

    #[test]
    fn a_forget_names_one_node_by_name_or_id_or_every_node() {
        let nodes = vec![node(1), node(2), node(3)];
        let f =
            forget_request("N3.S3.azlin.io.", Some("n2"), false, &nodes, 1_760_000_000).unwrap();
        assert_eq!(f.name, "n3.s3.azlin.io");
        assert_eq!(f.nodes, Some(vec![2]));
        assert_eq!(f.at, 1_760_000_000);
        assert_eq!(f.key(), "dns_forget:n3.s3.azlin.io");
        let by_id = forget_request("n3.s3.azlin.io", Some("2"), false, &nodes, 1).unwrap();
        assert_eq!(by_id.nodes, Some(vec![2]));
        let all = forget_request("n3.s3.azlin.io", None, true, &nodes, 1).unwrap();
        assert_eq!(all.nodes, None);
        let default = forget_request("n3.s3.azlin.io", None, false, &nodes, 1).unwrap();
        assert_eq!(default.nodes, None, "no --node: every node");
        let e = forget_request("n3.s3.azlin.io", Some("n9"), false, &nodes, 1).unwrap_err();
        assert!(e.contains("n9"), "{e}");
        let e = forget_request("n3.s3.azlin.io", Some("n2"), true, &nodes, 1).unwrap_err();
        assert!(e.contains("--node") && e.contains("--all"), "{e}");
        let e = forget_request("not a name", None, true, &nodes, 1).unwrap_err();
        assert!(e.contains("not a name"), "{e}");
        assert_eq!(find_node(&nodes, "N1").map(|n| n.id), Some(1));
        assert_eq!(find_node(&nodes, "3").map(|n| n.id), Some(3));
    }

    #[test]
    fn a_node_s_status_lists_the_names_it_serves_stale() {
        let status = json!({"dns": {"stale_names": [
            {"name": "n3.s3.azlin.io", "addrs": ["203.0.113.12"], "answered_at": 1000,
             "stale_since": 4600, "nxdomain": true, "own": true,
             "error": "n3.s3.azlin.io: primary: NXDOMAIN (the name does not exist)"},
            {"name": "broken"}
        ], "own_zones": ["s3.azlin.io"]}});
        let rows = stale_rows(&status);
        assert_eq!(
            rows.len(),
            1,
            "a row without its fields is skipped: {rows:?}"
        );
        let r = &rows[0];
        assert_eq!(r.name, "n3.s3.azlin.io");
        assert_eq!(r.addrs, vec!["203.0.113.12".to_string()]);
        assert_eq!(
            (r.answered_at, r.stale_since, r.nxdomain, r.own),
            (1000, 4600, true, true)
        );
        assert!(
            stale_rows(&json!({})).is_empty(),
            "a release from before lists nothing"
        );
        let doc = StaleDoc {
            nodes: vec![NodeStale {
                node: "n1".into(),
                node_id: 1,
                reachable: true,
                error: None,
                own_zones: vec!["s3.azlin.io".into()],
                names: rows,
            }],
            total: 1,
        };
        let text = stale_text(&doc);
        assert!(
            text.contains("n3.s3.azlin.io") && text.contains("NXDOMAIN"),
            "{text}"
        );
        assert!(
            text.contains("azctl dns forget n3.s3.azlin.io --node n1"),
            "{text}"
        );
    }

    #[test]
    fn a_node_s_vswitch_address_is_the_subnet_plus_its_id() {
        assert_eq!(
            vswitch_address("10.42.0.0/24", 3).as_deref(),
            Ok("10.42.0.3/24")
        );
        assert_eq!(
            vswitch_address("10.42.0.0/24", 254).as_deref(),
            Ok("10.42.0.254/24")
        );
        assert!(
            vswitch_address("10.42.0.0/24", 255).is_err(),
            "the broadcast address"
        );
        assert!(
            vswitch_address("10.42.0.0/24", 0).is_err(),
            "the network itself"
        );
        assert_eq!(
            vswitch_address("10.42.0.7/16", 300).as_deref(),
            Ok("10.42.1.44/16"),
            "the host bits are cleared first"
        );
        assert!(
            vswitch_address("203.0.113.0/24", 3).is_err(),
            "a public subnet"
        );
        assert!(vswitch_address("10.42.0.0", 3).is_err(), "no prefix");
    }

    #[test]
    fn vswitch_on_brings_every_vlan_up_before_any_row_and_off_empties_the_rows_first() {
        let nodes = vec![node(1), node(2)];
        let addrs = vec![
            (1, "10.42.0.1/24".to_string()),
            (2, "10.42.0.2/24".to_string()),
        ];
        let on = vswitch_steps(&nodes, Some((4000, 1400)), &addrs);
        let kinds: Vec<&str> = on
            .iter()
            .map(|s| match s {
                VswitchStep::Section { .. } => "section",
                VswitchStep::WaitUp { .. } => "wait",
                VswitchStep::Row { .. } => "row",
            })
            .collect();
        assert_eq!(
            kinds,
            vec!["section", "section", "wait", "wait", "row", "row"]
        );
        match &on[0] {
            VswitchStep::Section {
                node,
                vswitch: Some(v),
            } => {
                assert_eq!(node, "n1");
                assert_eq!(
                    (v.vlan_id, v.address.as_str(), v.mtu),
                    (4000, "10.42.0.1/24", 1400)
                );
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(
            on[5],
            VswitchStep::Row {
                node: "n2".into(),
                key: "vswitch_addr:2".into(),
                value: "10.42.0.2".into()
            },
            "the row holds the address without its prefix"
        );
        let off = vswitch_steps(&nodes, None, &[]);
        assert!(matches!(&off[0], VswitchStep::Row { value, .. } if value.is_empty()));
        assert!(matches!(&off[1], VswitchStep::Row { .. }));
        assert!(matches!(
            &off[2],
            VswitchStep::Section { vswitch: None, .. }
        ));
        assert_eq!(off.len(), 4);
    }

    #[test]
    fn a_node_is_on_the_vswitch_when_its_row_names_the_address_its_vlan_is_up_with() {
        let n = node(3);
        let up = json!({"net": {"vswitch": {"state": "up", "iface": "vlan4000", "address": "10.42.0.3/24", "vlan_id": 4000, "mtu": 1400}}});
        let r = vswitch_row(&n, Some("10.42.0.3".into()), Some(&up));
        assert_eq!(
            (r.state.as_deref(), r.iface.as_deref(), r.vlan_id, r.mtu),
            (Some("up"), Some("vlan4000"), Some(4000), Some(1400))
        );
        assert!(r.in_use);
        let other = vswitch_row(&n, Some("10.42.0.9".into()), Some(&up));
        assert!(
            !other.in_use,
            "the row names another address than the VLAN has"
        );
        let failed =
            json!({"net": {"vswitch": {"state": "failed", "error": "rtnetlink refused the link"}}});
        let r = vswitch_row(&n, Some("10.42.0.3".into()), Some(&failed));
        assert!(!r.in_use && r.error.as_deref() == Some("rtnetlink refused the link"));
        let r = vswitch_row(&n, None, None);
        assert_eq!((r.state, r.in_use), (None, false));
    }
}
