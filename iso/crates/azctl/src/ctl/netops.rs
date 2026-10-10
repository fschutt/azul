//! The nodes' network operations (NETOPS17): `azctl dns stale` (the names each node serves from a
//! stale answer, from its `/admin/status`) and `azctl dns forget <name> [--node <id>|--all]` (the
//! operator's word that a name really does not exist any more: the signed `node_config` row
//! `dns_forget:<name>`, azlin_proto::netops::DnsForget, which the nodes apply at their next poll).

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
    let mut a = Action::new(
        "dns forget",
        dry_run,
        format!("{} forgets its last good answer for {}", on, f.name),
    );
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
    let question = format!(
        "{} really does not exist any more - forget it on {on}?",
        f.name
    );
    if !super::config::confirm(&question, yes)? {
        anyhow::bail!("not forgotten");
    }
    ctl.node_config_set(&f.key(), &f.value()).await?;
    ctl.rollout_log("ctl", "dns-forget", Some(&format!("{} {}", f.key(), f.value())))
        .await?;
    a.finish(json!({ "name": f.name, "nodes": f.nodes, "at": f.at }));
    Ok(a)
}

/// One name a node serves stale.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StaleRow {
    pub name: String,
    pub addrs: Vec<String>,
    pub answered_at: i64,
    pub stale_since: i64,
    pub nxdomain: bool,
    pub own: bool,
    pub error: String,
}

/// One node's line of `dns stale`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NodeStale {
    pub node: String,
    pub node_id: i64,
    pub reachable: bool,
    pub error: Option<String>,
    /// The operator's zones the node keeps stale answers for over an NXDOMAIN.
    pub own_zones: Vec<String>,
    pub names: Vec<StaleRow>,
}

/// `azctl dns stale --json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StaleDoc {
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
        Some(which) => vec![find_node(&all, which).ok_or_else(|| {
            out::err(out::NOT_FOUND, format!("no node {which} in Turso"))
        })?],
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
        n.name.eq_ignore_ascii_case(which)
            || which.parse::<i64>().is_ok_and(|id| id == n.id)
    })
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
            target: None,
        }
    }

    #[test]
    fn a_forget_names_one_node_by_name_or_id_or_every_node() {
        let nodes = vec![node(1), node(2), node(3)];
        let f = forget_request("N3.S3.azlin.io.", Some("n2"), false, &nodes, 1_760_000_000).unwrap();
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
        assert_eq!(rows.len(), 1, "a row without its fields is skipped: {rows:?}");
        let r = &rows[0];
        assert_eq!(r.name, "n3.s3.azlin.io");
        assert_eq!(r.addrs, vec!["203.0.113.12".to_string()]);
        assert_eq!((r.answered_at, r.stale_since, r.nxdomain, r.own), (1000, 4600, true, true));
        assert!(stale_rows(&json!({})).is_empty(), "a release from before lists nothing");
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
        assert!(text.contains("n3.s3.azlin.io") && text.contains("NXDOMAIN"), "{text}");
        assert!(text.contains("azctl dns forget n3.s3.azlin.io --node n1"), "{text}");
    }
}
