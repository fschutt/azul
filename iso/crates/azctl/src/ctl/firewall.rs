//! `azctl firewall sync` (§7.1: "7000 internal mTLS (Hetzner firewall: block peers only), 9100 admin
//! (token auth)"): Hetzner's firewall in front of every node, not netfilter in the image (§8.1
//! leaves netfilter out).
//!
//! - **Robot (dedicated, the SX65):** `POST /firewall/{server}`, stateless, at most 10 input rules,
//!   IPv4 filtering only, first match wins, everything else dropped; not available with the 10G
//!   uplink. Replies to the node's own connections (HTTPS to Turso, downloads, DNS, NTP) need rules
//!   of their own. The nodes listen on IPv4 only (`0.0.0.0`), so unfiltered IPv6 reaches no port.
//! - **Cloud (cloud-x86, the overflow block):** a stateful Cloud Firewall per block,
//!   `POST /firewalls`, applied to the block's servers.
//!
//! Open to everyone: 443 (S3 over TLS), 7001/udp (S3 over iroh) and, while the block has no
//! certificate and a node runs the first-boot fallback, 9000. Port 7000 only from the block's
//! other nodes (as ranges once a block outgrows Robot's ten rules, [`robot_rules`]); 9100 (admin)
//! and 22 (the rescue system: the firewall stays in force there) only from `--admin-from`.

use serde::Serialize;
use serde_json::{json, Value};

use super::config::CtlConfig;
use super::control::Ctl;
use super::out::{self, Action};
use super::providers::{self, Api, Provider};

/// Robot's limit of input rules per server.
pub const ROBOT_MAX_INPUT_RULES: usize = 10;

/// Linux's ephemeral ports (32768-60999) inside the range Hetzner's templates use.
const EPHEMERAL: &str = "32768-65535";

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

/// One input rule (Robot's fields; an empty field matches anything).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Rule {
    pub name: String,
    pub protocol: String,
    pub src_ip: Option<String>,
    pub src_port: Option<String>,
    pub dst_port: Option<String>,
    pub tcp_flags: Option<String>,
}

fn rule(name: &str, protocol: &str) -> Rule {
    Rule {
        name: name.into(),
        protocol: protocol.into(),
        ..Default::default()
    }
}

/// `a.b.c.d` as a /32; a CIDR as it is.
fn cidr(ip: &str) -> String {
    if ip.contains('/') {
        ip.to_string()
    } else {
        format!("{ip}/32")
    }
}

/// The input rules of a Robot server, in order (first match wins), or why they do not fit.
///
/// The layout fits Robot's ten rules for a block of six (AZINITREVIEW): 443 and the iroh UDP port
/// open; the admin port and the rescue ssh in one `22-9100` range per operator address (nothing
/// else listens in between that the operator may not reach); the replies to the node's own TCP,
/// and DNS and NTP replies in one UDP rule to the ephemeral ports (their sockets use those); icmp
/// (path MTU discovery: a storage node's answers are large). The cluster port gets what is left:
/// a /32 per peer when they fit, else the narrowest ranges that hold them ([`cover`]), which opens
/// 7000 to more addresses than the peers - its mTLS pins every peer's certificate, the firewall is
/// the second wall.
pub fn robot_rules(i: &Inputs) -> Result<Vec<Rule>, String> {
    if i.admin_from.is_empty() {
        return Err(
            "no --admin-from (or envs.<env>.admin_from): the admin port and the rescue system \
             would be closed to the operator too"
                .into(),
        );
    }
    let mut head = vec![Rule {
        dst_port: Some("443".into()),
        ..rule("s3 https", "tcp")
    }];
    if let Some(p) = i.plain_port {
        head.push(Rule {
            dst_port: Some(p.to_string()),
            ..rule("s3 plain, first boot", "tcp")
        });
    }
    if let Some(p) = i.iroh_port.filter(|p| *p != 0) {
        head.push(Rule {
            dst_port: Some(p.to_string()),
            ..rule("s3 over iroh", "udp")
        });
    }
    let mut tail = Vec::new();
    for from in &i.admin_from {
        tail.push(Rule {
            src_ip: Some(cidr(from)),
            dst_port: Some("22-9100".into()),
            ..rule("admin and rescue ssh from the operator", "tcp")
        });
    }
    tail.push(Rule {
        dst_port: Some(EPHEMERAL.into()),
        tcp_flags: Some("ack".into()),
        ..rule("replies to own tcp", "tcp")
    });
    tail.push(Rule {
        dst_port: Some(EPHEMERAL.into()),
        ..rule("replies to own udp (dns, ntp)", "udp")
    });
    tail.push(rule("icmp", "icmp"));
    let fixed = head.len() + tail.len();
    let too_many = || {
        format!(
            "{fixed} input rules before the cluster port, Robot takes {ROBOT_MAX_INPUT_RULES}: \
             fewer --admin-from addresses (a /24 covers several), or Hetzner Cloud firewalls / a \
             vSwitch for the block"
        )
    };
    let budget = ROBOT_MAX_INPUT_RULES
        .checked_sub(fixed)
        .ok_or_else(too_many)?;
    let peers = cover(&i.peers, budget).ok_or_else(|| {
        if budget == 0 {
            too_many()
        } else {
            format!("a peer is not an IPv4 address: {:?}", i.peers)
        }
    })?;
    let mut rules = head;
    for p in peers {
        rules.push(Rule {
            src_ip: Some(p),
            dst_port: Some("7000".into()),
            ..rule("cluster from the block", "tcp")
        });
    }
    rules.extend(tail);
    Ok(rules)
}

/// The form `POST /firewall/{server}` takes: `status`, `filter_ipv6`, `whitelist_hos`, the input
/// rules as `rules[input][N][field]`, one output rule that accepts everything.
pub fn robot_form(rules: &[Rule]) -> Value {
    let mut form = serde_json::Map::new();
    let mut put = |k: String, v: &str| {
        form.insert(k, Value::String(v.to_string()));
    };
    put("status".into(), "active");
    put("filter_ipv6".into(), "false");
    put("whitelist_hos".into(), "true");
    for (n, r) in rules.iter().enumerate() {
        let key = |field: &str| format!("rules[input][{n}][{field}]");
        put(key("name"), &r.name);
        put(key("ip_version"), "ipv4");
        put(key("protocol"), &r.protocol);
        for (field, v) in [
            ("src_ip", &r.src_ip),
            ("src_port", &r.src_port),
            ("dst_port", &r.dst_port),
            ("tcp_flags", &r.tcp_flags),
        ] {
            if let Some(v) = v {
                put(key(field), v);
            }
        }
        put(key("action"), "accept");
    }
    put("rules[output][0][name]".into(), "everything out");
    put("rules[output][0][action]".into(), "accept");
    Value::Object(form)
}

/// The rules of a block's Cloud Firewall (stateful: no reply rules).
pub fn cloud_rules(i: &Inputs) -> Vec<Value> {
    let anyone = json!(["0.0.0.0/0", "::/0"]);
    let peers: Vec<String> = i.peers.iter().map(|p| cidr(p)).collect();
    let admin: Vec<String> = i.admin_from.iter().map(|p| cidr(p)).collect();
    let tcp = |port: String, from: Value, what: &str| json!({"direction": "in", "protocol": "tcp", "port": port, "source_ips": from, "description": what});
    let mut rules = vec![tcp("443".into(), anyone.clone(), "s3 https")];
    if let Some(p) = i.plain_port {
        rules.push(tcp(p.to_string(), anyone.clone(), "s3 plain, first boot"));
    }
    if !peers.is_empty() {
        rules.push(tcp("7000".into(), json!(peers), "cluster from the block"));
    }
    if !admin.is_empty() {
        rules.push(tcp(
            "9100".into(),
            json!(admin.clone()),
            "admin from the operator",
        ));
        rules.push(tcp(
            "22".into(),
            json!(admin),
            "rescue ssh from the operator",
        ));
    }
    if let Some(p) = i.iroh_port.filter(|p| *p != 0) {
        rules.push(json!({"direction": "in", "protocol": "udp", "port": p.to_string(), "source_ips": anyone.clone(), "description": "s3 over iroh"}));
    }
    rules.push(
        json!({"direction": "in", "protocol": "icmp", "source_ips": anyone, "description": "icmp"}),
    );
    rules
}

/// `firewall sync`: every node of the blocks (or of `--block`) behind Hetzner's firewall: Robot
/// servers one by one, the Cloud servers of a block in one Cloud Firewall.
pub async fn sync(
    cfg: &CtlConfig,
    env: &str,
    ctl: &Ctl,
    api: &Api,
    only_block: Option<&str>,
    admin_from: Vec<String>,
    dry_run: bool,
) -> anyhow::Result<Action> {
    let admin_from = if admin_from.is_empty() {
        cfg.env_config(env).admin_from
    } else {
        admin_from
    };
    let blocks: Vec<_> = ctl
        .blocks()
        .await?
        .into_iter()
        .filter(|b| only_block.is_none_or(|n| n == b.name))
        .collect();
    let nodes = ctl.nodes(None).await?;
    let robot = providers::robot_servers(api).await.unwrap_or_default();
    let cloud = providers::cloud_servers(api).await.unwrap_or_default();
    let mut a = Action::new(
        "firewall sync",
        dry_run,
        format!(
            "Hetzner's firewall for the nodes of {} block(s): 443 and 7001/udp open, 7000 to the block, 9100 and 22 to {}",
            blocks.len(),
            if admin_from.is_empty() { "nobody".to_string() } else { admin_from.join(", ") }
        ),
    );
    let mut calls: Vec<(Provider, String, String, Value)> = Vec::new();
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
        let mut cloud_ids = Vec::new();
        for n in &block_nodes {
            let Some(ip) = n.ipv4.clone() else {
                a.warnings
                    .push(format!("{} has no IPv4: no firewall", n.name));
                continue;
            };
            let inputs = Inputs {
                peers: ips.iter().filter(|p| **p != ip).cloned().collect(),
                admin_from: admin_from.clone(),
                plain_port,
                iroh_port: Some(azlin_proto::node_toml::DEFAULT_IROH_PORT),
            };
            let number = robot
                .iter()
                .find(|s| s["server_ip"].as_str() == Some(ip.as_str()))
                .and_then(|s| s["server_number"].as_i64());
            let cloud_id = cloud
                .iter()
                .find(|s| s["public_net"]["ipv4"]["ip"].as_str() == Some(ip.as_str()))
                .and_then(|s| s["id"].as_i64());
            match (number, cloud_id) {
                (Some(number), _) => {
                    let rules = robot_rules(&inputs)
                        .map_err(|e| out::err(out::REFUSED, format!("{}: {e}", n.name)))?;
                    let widened: Vec<String> = rules
                        .iter()
                        .filter(|r| r.dst_port.as_deref() == Some("7000"))
                        .filter_map(|r| r.src_ip.clone())
                        .filter(|c| !c.ends_with("/32"))
                        .collect();
                    if !widened.is_empty() {
                        a.warnings.push(format!(
                            "{}: the block's peers do not fit Robot's {ROBOT_MAX_INPUT_RULES} rules one by one: 7000 is open to {} (mTLS still pins every peer; a vSwitch keeps it private)",
                            n.name,
                            widened.join(", ")
                        ));
                    }
                    a.steps.push(format!(
                        "{} (Robot #{number}, {ip}): {} input rules",
                        n.name,
                        rules.len()
                    ));
                    let path = format!("/firewall/{number}");
                    calls.push((Provider::Robot, "POST".into(), path, robot_form(&rules)));
                }
                (None, Some(id)) => cloud_ids.push(id),
                (None, None) => a.warnings.push(format!(
                    "{} ({ip}) is neither a Robot nor a Cloud server of this account: no firewall",
                    n.name
                )),
            }
        }
        if !cloud_ids.is_empty() {
            let inputs = Inputs {
                peers: ips.clone(),
                admin_from: admin_from.clone(),
                plain_port,
                iroh_port: Some(azlin_proto::node_toml::DEFAULT_IROH_PORT),
            };
            let name = format!("azlin-{env}-{}", b.name);
            a.steps
                .push(format!("Cloud Firewall {name} on servers {cloud_ids:?}"));
            let apply: Vec<Value> = cloud_ids
                .iter()
                .map(|id| json!({"type": "server", "server": {"id": id}}))
                .collect();
            let body = json!({"name": name, "rules": cloud_rules(&inputs), "apply_to": apply});
            calls.push((Provider::Cloud, "PUT-FIREWALL".into(), name, body));
        }
    }
    a.details = json!({
        "admin_from": admin_from,
        "calls": calls.iter().map(|(p, m, path, _)| json!({"provider": format!("{p:?}"), "method": m, "path": path})).collect::<Vec<_>>(),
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
    for (p, method, path, body) in calls {
        if method == "PUT-FIREWALL" {
            cloud_firewall(api, &path, body).await?;
        } else {
            api.call(p, &method, &path, Some(body)).await?;
        }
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

/// The block's Cloud Firewall `name`: created with `body`, or its rules and servers replaced.
async fn cloud_firewall(api: &Api, name: &str, body: Value) -> anyhow::Result<()> {
    let found = api
        .call(
            Provider::Cloud,
            "GET",
            &format!("/firewalls?name={name}"),
            None,
        )
        .await?;
    let id = found["firewalls"]
        .as_array()
        .and_then(|f| f.first())
        .and_then(|f| f["id"].as_i64());
    match id {
        None => {
            api.call(Provider::Cloud, "POST", "/firewalls", Some(body))
                .await?;
        }
        Some(id) => {
            let rules = json!({ "rules": body["rules"] });
            let path = format!("/firewalls/{id}/actions/set_rules");
            api.call(Provider::Cloud, "POST", &path, Some(rules))
                .await?;
            let apply = json!({ "apply_to": body["apply_to"] });
            let path = format!("/firewalls/{id}/actions/apply_to_resources");
            api.call(Provider::Cloud, "POST", &path, Some(apply))
                .await?;
        }
    }
    Ok(())
}

// ---- `azctl firewall status`: Hetzner's firewall, the node's own, or neither ------------------

/// What stands in front of a node.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Protection {
    /// Hetzner's firewall and the node's own.
    Both,
    /// Hetzner's (Robot's or the Cloud Firewall).
    Hetzner,
    /// The node's own (node.toml `[firewall]`).
    Node,
    /// Neither: only mutual TLS on the cluster port and the token on the admin port.
    Neither,
    /// Not known (Hetzner's answer or the node's missing).
    Unknown,
}

/// The protection from whether Hetzner's firewall is active (none: not known) and whether the
/// node's own is on (none: not known).
pub fn protection(hetzner: Option<bool>, node: Option<bool>) -> Protection {
    match (hetzner, node) {
        (Some(true), Some(true)) => Protection::Both,
        (Some(true), _) => Protection::Hetzner,
        (_, Some(true)) => Protection::Node,
        (Some(false), Some(false)) => Protection::Neither,
        _ => Protection::Unknown,
    }
}

/// The state of a Robot server's firewall from `GET /firewall/{number}` (`status`, `body`):
/// `active`, `disabled`, `in process`, or `unavailable` (no firewall for this server, e.g. the
/// 10G uplink), `unknown` without an answer.
pub fn robot_state(status: Option<u16>, body: &Value) -> (String, Option<bool>) {
    match status {
        Some(200..=299) => {
            let st = body["firewall"]["status"].as_str().unwrap_or("unknown");
            let on = match st {
                "active" | "in process" => Some(true),
                "disabled" => Some(false),
                _ => None,
            };
            (st.to_string(), on)
        }
        // no credentials, the API refused us: nothing known about the server
        Some(401 | 403) | None => ("unknown".into(), None),
        Some(s) => {
            let code = body["error"]["code"].as_str().unwrap_or("");
            (format!("unavailable ({s} {code})"), Some(false))
        }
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
        "{} of {} nodes of {block} ({}) have neither Hetzner's firewall nor the node firewall: \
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
    /// Its public IPv4: how Robot's and the Cloud's servers are matched to it.
    pub ip: Option<String>,
    /// `robot`, `cloud` or `none` (neither a Robot nor a Cloud server of this account).
    pub hetzner_kind: String,
    /// Robot's status (`active`, `disabled`, `in process`, `unavailable (...)`), the Cloud
    /// Firewall's (`applied`, `not applied`), or `unknown`.
    pub hetzner_state: String,
    /// Hetzner's firewall is in front of it (none: not known).
    pub hetzner_active: Option<bool>,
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
    /// Every node has Hetzner's firewall or its own.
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

/// `azctl firewall status [--block]`: per node Robot's (or the Cloud's) firewall, the node's own,
/// and what stands in front of it; per block a warning when a node has neither. Read-only.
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
    let robot = providers::robot_servers(api).await.unwrap_or_default();
    let cloud = providers::cloud_servers(api).await.unwrap_or_default();
    let mut rows = Vec::new();
    let mut out_blocks = Vec::new();
    for b in &blocks {
        // the block's Cloud Firewall, when it has Cloud servers
        let fw_name = format!("azlin-{env}-{}", b.name);
        let mut cloud_fw: Option<Value> = None;
        let mut per_block = Vec::new();
        for n in nodes.iter().filter(|n| n.block_id == b.id) {
            let ip = n.ipv4.clone();
            let number = robot
                .iter()
                .find(|s| ip.is_some() && s["server_ip"].as_str() == ip.as_deref())
                .and_then(|s| s["server_number"].as_i64());
            let cloud_id = cloud
                .iter()
                .find(|s| ip.is_some() && s["public_net"]["ipv4"]["ip"].as_str() == ip.as_deref())
                .and_then(|s| s["id"].as_i64());
            let (kind, state, active) = match (number, cloud_id) {
                (Some(number), _) => {
                    let p = api
                        .probe(Provider::Robot, &format!("/firewall/{number}"))
                        .await;
                    let (state, on) = robot_state(p.status, &p.body);
                    ("robot", state, on)
                }
                (None, Some(id)) => {
                    if cloud_fw.is_none() {
                        let p = api
                            .probe(Provider::Cloud, &format!("/firewalls?name={fw_name}"))
                            .await;
                        cloud_fw = Some(if p.status == Some(200) {
                            p.body
                        } else {
                            Value::Null
                        });
                    }
                    let applied = cloud_fw.as_ref().map(|v| {
                        v["firewalls"]
                            .as_array()
                            .map(Vec::as_slice)
                            .unwrap_or(&[])
                            .iter()
                            .flat_map(|f| f["applied_to"].as_array().cloned().unwrap_or_default())
                            .any(|a| a["server"]["id"].as_i64() == Some(id))
                    });
                    let state = match applied {
                        Some(true) => "applied",
                        Some(false) => "not applied",
                        None => "unknown",
                    };
                    ("cloud", state.to_string(), applied)
                }
                (None, None) => ("none", "none".to_string(), Some(false)),
            };
            let configured = configured(&n.name);
            let (node_state, node_error) = match ops.admin_get(n, "/admin/status").await {
                Ok(text) => {
                    let v: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
                    (
                        v["net"]["firewall"]["state"].as_str().map(String::from),
                        v["net"]["firewall"]["error"].as_str().map(String::from),
                    )
                }
                Err(e) => (None, Some(format!("not reachable: {e}"))),
            };
            let node_on = match node_state.as_deref() {
                Some("on") => Some(true),
                Some("off" | "failed") => Some(false),
                _ => configured,
            };
            let p = protection(active, node_on);
            per_block.push((n.name.clone(), p));
            rows.push(NodeFirewall {
                node: n.name.clone(),
                block: b.name.clone(),
                ip,
                hetzner_kind: kind.to_string(),
                hetzner_state: state,
                hetzner_active: active,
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
    /// Only the plan.
    pub dry_run: bool,
    /// The answer to the question before the run (`--yes`).
    pub yes: bool,
}

/// `o` checked: on or off, and the `admin_from` ranges as the nodes write them (none: each node
/// keeps its own). A usage error names what is missing or wrong.
pub fn set_usage(o: &SetOpts) -> anyhow::Result<(bool, Option<Vec<String>>)> {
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
    let admin_from = match &o.admin_from {
        Some(list) => Some(
            azlin_proto::netops::admin_from(list)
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
) -> anyhow::Result<Action> {
    if nodes.is_empty() {
        return Err(out::err(out::NOT_FOUND, "no node to change"));
    }
    let names: Vec<&str> = nodes.iter().map(|(n, _)| n.as_str()).collect();
    let state = if enabled { "on" } else { "off" };
    let summary = format!("turn the node firewall {state}: {}", names.join(", "));
    let mut a = Action::new("firewall set", true, summary);
    // off takes a protection away: the confirm wears the danger face
    a.destructive = !enabled;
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
    if enabled {
        a.warnings.push(
            "the cluster port then answers only the block's other nodes (s3d keeps the list \
             current from Turso)"
                .to_string(),
        );
    } else {
        a.warnings.push(format!(
            "{} without the node firewall: unless Hetzner's firewall stands in front (azctl \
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
    let (enabled, admin_from) = set_usage(o)?;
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
    let mut a = set_plan(&copies, enabled, admin_from.as_deref())?;
    a.dry_run = o.dry_run;
    if o.dry_run {
        return Ok(a);
    }
    if !super::config::confirm(&format!("{}?", a.summary), o.yes)? {
        anyhow::bail!("not changed");
    }
    let want = if enabled { "on" } else { "off" };
    let mut body = json!({ "enabled": enabled });
    if let Some(list) = &admin_from {
        body["admin_from"] = json!(list);
    }
    let mut done: Vec<String> = Vec::new();
    let mut states = Vec::new();
    for n in &nodes {
        super::sites::admin_post(ops, n, "/admin/firewall", body.clone())
            .await
            .map_err(|e| anyhow::anyhow!("{}: {e} (done so far: {done:?})", n.name))?;
        copy_firewall(&n.name, enabled, admin_from.as_deref())?;
        done.push(format!("{}: node.toml", n.name));
        let fw = super::netops::wait_net_state(ops, n, "firewall", want)
            .await
            .map_err(|e| {
                // on: an admin port that stops answering may be the firewall keeping azctl out
                let hint = match enabled {
                    true => " (if this machine is not in its admin_from, the firewall keeps azctl out now)",
                    false => "",
                };
                anyhow::anyhow!("{}: the node firewall is not {want}: {e}{hint} (done so far: {done:?})", n.name)
            })?;
        done.push(format!("{}: {want}", n.name));
        states.push(json!({
            "node": n.name,
            "state": fw["state"],
            "admin_from": fw["admin_from"],
            "peers": fw["peers"],
            "error": fw["error"],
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
pub fn status_text(d: &StatusDoc) -> String {
    let mut out = String::new();
    for n in &d.nodes {
        out.push_str(&format!(
            "{:<6} {:<4} {:<16} hetzner {:<5} {:<24} node {:<8}{} -> {}\n",
            n.node,
            n.block,
            n.ip.as_deref().unwrap_or("-"),
            n.hetzner_kind,
            n.hetzner_state,
            n.node_state.as_deref().unwrap_or("unknown"),
            match n.node_configured {
                Some(true) => " (configured on)",
                Some(false) => " (configured off)",
                None => "",
            },
            match n.protection {
                Protection::Both => "both",
                Protection::Hetzner => "Hetzner's firewall",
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
            dry_run: true,
            yes: false,
        }
    }

    #[test]
    fn firewall_set_names_one_node_or_one_block_on_or_off_and_takes_only_ipv4_ranges() {
        let one = set_opts(Some("n3"), None, Some(true), Some(&["198.51.100.7"]));
        let (on, from) = set_usage(&one).unwrap();
        assert!(on);
        assert_eq!(from, Some(vec!["198.51.100.7/32".to_string()]));
        let block = set_opts(None, Some("b1"), Some(false), None);
        assert_eq!(set_usage(&block).unwrap(), (false, None));
        let both = set_usage(&set_opts(Some("n3"), Some("b1"), Some(true), None)).unwrap_err();
        assert!(both.to_string().contains("--node"), "{both}");
        assert_eq!(out::kind_of(&both), out::USAGE);
        let neither = set_usage(&set_opts(None, None, Some(true), None));
        assert!(neither.is_err(), "which nodes?");
        let unsaid = set_usage(&set_opts(Some("n3"), None, None, None)).unwrap_err();
        assert!(unsaid.to_string().contains("--enabled"), "{unsaid}");
        let named = set_opts(Some("n3"), None, Some(true), Some(&["office"]));
        let bad = set_usage(&named).unwrap_err().to_string();
        assert!(bad.contains("office"), "{bad}");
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
        let on = set_plan(&nodes, true, None).unwrap();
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
        assert!(!on.destructive);
        let anyone = set_plan(&nodes, true, Some(&[])).unwrap();
        let w = anyone.warnings.join("\n");
        assert!(w.contains("anyone"), "{w}");
        let off = set_plan(&nodes, false, None).unwrap();
        assert!(off.summary.contains(" off"), "{}", off.summary);
        assert!(off.destructive, "it takes a protection away");
        let w = off.warnings.join("\n");
        assert!(w.contains("mutual TLS"), "{w}");
        assert_eq!(off.details["enabled"], false);
        assert!(set_plan(&[], true, None).is_err(), "no node");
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
    }

    fn inputs() -> Inputs {
        Inputs {
            peers: vec!["203.0.113.11".into(), "203.0.113.12".into()],
            admin_from: vec!["198.51.100.7/32".into()],
            plain_port: None,
            iroh_port: Some(7001),
        }
    }

    fn find<'a>(rules: &'a [Rule], port: &str) -> Vec<&'a Rule> {
        rules
            .iter()
            .filter(|r| r.dst_port.as_deref() == Some(port))
            .collect()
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
    fn https_and_iroh_are_open_7000_only_to_the_peers_and_22_to_9100_only_to_the_operator() {
        let rules = robot_rules(&inputs()).unwrap();
        let https = find(&rules, "443");
        assert_eq!(https.len(), 1);
        assert_eq!(
            (https[0].protocol.as_str(), &https[0].src_ip),
            ("tcp", &None)
        );
        let iroh = find(&rules, "7001");
        assert_eq!(iroh.len(), 1, "{rules:#?}");
        assert_eq!((iroh[0].protocol.as_str(), &iroh[0].src_ip), ("udp", &None));
        let cluster: Vec<_> = find(&rules, "7000")
            .iter()
            .map(|r| r.src_ip.clone())
            .collect();
        assert_eq!(
            cluster,
            vec![
                Some("203.0.113.11/32".into()),
                Some("203.0.113.12/32".into())
            ],
            "the trial block keeps a rule per peer"
        );
        let admin: Vec<_> = find(&rules, "22-9100")
            .iter()
            .map(|r| (r.protocol.clone(), r.src_ip.clone()))
            .collect();
        assert_eq!(
            admin,
            vec![("tcp".to_string(), Some("198.51.100.7/32".into()))],
            "the admin port and the rescue ssh in one range rule per operator address"
        );
        assert!(
            find(&rules, "9000").is_empty(),
            "no plain port with a certificate"
        );
        assert!(
            rules.iter().any(|r| r.protocol == "icmp"),
            "path MTU discovery"
        );
    }

    #[test]
    fn replies_to_the_nodes_own_connections_get_through_the_stateless_firewall() {
        let rules = robot_rules(&inputs()).unwrap();
        let ack = rules
            .iter()
            .find(|r| r.tcp_flags.as_deref() == Some("ack"))
            .expect("established TCP");
        assert_eq!(ack.dst_port.as_deref(), Some("32768-65535"));
        let udp: Vec<_> = rules
            .iter()
            .filter(|r| r.protocol == "udp" && r.dst_port.as_deref() == Some("32768-65535"))
            .collect();
        assert_eq!(
            udp.len(),
            1,
            "DNS and NTP replies in one rule (their sockets use ephemeral ports): {rules:#?}"
        );
        assert_eq!(udp[0].src_port, None);
        assert!(rules.len() <= ROBOT_MAX_INPUT_RULES);
    }

    #[test]
    fn a_six_node_block_fits_robots_ten_rules_with_iroh_open_and_every_peer_covered() {
        let peers: Vec<String> = [
            "203.0.113.11",
            "203.0.113.12",
            "203.0.113.40",
            "198.51.100.20",
            "192.0.2.9",
        ]
        .map(String::from)
        .to_vec();
        for plain in [None, Some(9000)] {
            let i = Inputs {
                peers: peers.clone(),
                plain_port: plain,
                ..inputs()
            };
            let rules = robot_rules(&i).unwrap();
            assert!(rules.len() <= ROBOT_MAX_INPUT_RULES, "{rules:#?}");
            assert_eq!(find(&rules, "7001").len(), 1);
            assert!(rules.iter().any(|r| r.protocol == "icmp"));
            let cluster: Vec<String> = find(&rules, "7000")
                .iter()
                .filter_map(|r| r.src_ip.clone())
                .collect();
            for p in &peers {
                assert!(
                    cluster.iter().any(|c| holds(c, p)),
                    "{p} not covered by {cluster:?}"
                );
            }
        }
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
    fn the_plain_port_is_open_while_the_first_boot_fallback_runs() {
        let i = Inputs {
            plain_port: Some(9000),
            ..inputs()
        };
        let rules = robot_rules(&i).unwrap();
        let plain = find(&rules, "9000");
        assert_eq!(plain.len(), 1);
        assert_eq!(plain[0].src_ip, None);
    }

    #[test]
    fn more_rules_than_robot_takes_are_refused_with_the_reason() {
        let i = Inputs {
            peers: (11..16).map(|n| format!("203.0.113.{n}")).collect(),
            admin_from: (1..7).map(|n| format!("198.51.100.{n}/32")).collect(),
            plain_port: Some(9000),
            iroh_port: Some(7001),
        };
        let err = robot_rules(&i).unwrap_err();
        assert!(err.contains("10"), "{err}");
        assert!(
            robot_rules(&Inputs::default()).is_err(),
            "no --admin-from: no admin access at all"
        );
    }

    #[test]
    fn the_robot_form_names_every_field_and_lets_all_output_through() {
        let rules = robot_rules(&inputs()).unwrap();
        let form = robot_form(&rules);
        assert_eq!(form["status"], "active");
        assert_eq!(form["filter_ipv6"], "false");
        assert_eq!(form["whitelist_hos"], "true");
        assert_eq!(form["rules[input][0][ip_version]"], "ipv4");
        assert_eq!(form["rules[input][0][action]"], "accept");
        assert_eq!(form["rules[input][0][dst_port]"], "443");
        let last = rules.len() - 1;
        assert!(form.get(format!("rules[input][{last}][name]")).is_some());
        assert!(form
            .get(format!("rules[input][{}][name]", last + 1))
            .is_none());
        assert_eq!(form["rules[output][0][action]"], "accept");
        assert!(
            form.get("rules[output][0][protocol]").is_none(),
            "everything out"
        );
        assert!(
            form.as_object().unwrap().values().all(|v| v.is_string()),
            "a form of strings"
        );
    }

    #[test]
    fn a_cloud_firewall_is_stateful_and_opens_the_same_ports() {
        let rules = cloud_rules(&inputs());
        let port = |p: &str| -> Vec<Value> {
            rules
                .iter()
                .filter(|r| r["port"] == p)
                .map(|r| r["source_ips"].clone())
                .collect()
        };
        assert_eq!(port("443"), vec![serde_json::json!(["0.0.0.0/0", "::/0"])]);
        assert_eq!(
            port("7000"),
            vec![serde_json::json!(["203.0.113.11/32", "203.0.113.12/32"])]
        );
        assert_eq!(port("9100"), vec![serde_json::json!(["198.51.100.7/32"])]);
        let iroh: Vec<&Value> = rules.iter().filter(|r| r["port"] == "7001").collect();
        assert_eq!(iroh.len(), 1, "{rules:#?}");
        assert_eq!(iroh[0]["protocol"], "udp");
        assert_eq!(
            iroh[0]["source_ips"],
            serde_json::json!(["0.0.0.0/0", "::/0"])
        );
        assert!(rules.iter().all(|r| r["direction"] == "in"));
        assert!(rules.iter().all(|r| r["port"] != "32768-65535"), "stateful");
    }

    #[test]
    fn a_node_is_protected_by_hetzner_by_its_own_firewall_by_both_or_by_neither() {
        assert_eq!(protection(Some(true), Some(true)), Protection::Both);
        assert_eq!(protection(Some(true), Some(false)), Protection::Hetzner);
        assert_eq!(protection(Some(true), None), Protection::Hetzner);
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

    #[test]
    fn robot_says_whether_a_server_s_firewall_is_active_and_a_10g_server_has_none() {
        let active = json!({"firewall": {"server_number": 2345001, "status": "active", "rules": {"input": []}}});
        assert_eq!(
            robot_state(Some(200), &active),
            ("active".to_string(), Some(true))
        );
        let off = json!({"firewall": {"status": "disabled"}});
        assert_eq!(
            robot_state(Some(200), &off),
            ("disabled".to_string(), Some(false))
        );
        let busy = json!({"firewall": {"status": "in process"}});
        assert_eq!(
            robot_state(Some(200), &busy).1,
            Some(true),
            "being applied counts as there"
        );
        let none = json!({"error": {"status": 404, "code": "FIREWALL_NOT_AVAILABLE", "message": "firewall not available"}});
        let (state, on) = robot_state(Some(404), &none);
        assert_eq!(on, Some(false), "no Robot firewall for this server");
        assert!(
            state.contains("unavailable") && state.contains("FIREWALL_NOT_AVAILABLE"),
            "{state}"
        );
        assert_eq!(
            robot_state(None, &Value::Null),
            ("unknown".to_string(), None)
        );
        assert_eq!(
            robot_state(Some(401), &Value::Null).1,
            None,
            "no credentials: not known"
        );
    }
}
