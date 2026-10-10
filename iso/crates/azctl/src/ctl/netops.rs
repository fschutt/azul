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
    let _ = (name, node, all, nodes, at);
    Err("not built".into())
}

/// `azctl dns forget`: the plan (`--dry-run`), else the signed row.
pub async fn forget(
    ctl: &Ctl,
    name: &str,
    node: Option<&str>,
    all: bool,
    dry_run: bool,
    yes: bool,
) -> anyhow::Result<Action> {
    let _ = (ctl, name, node, all, yes);
    Ok(Action::new("dns forget", dry_run, "not built"))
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

/// The stale names in a node's `/admin/status` (`dns.stale_names`).
pub fn stale_rows(status: &Value) -> Vec<StaleRow> {
    let _ = status;
    Vec::new()
}

/// `azctl dns stale [--node <id>]`: every node's `/admin/status` (the admin port and token).
pub async fn stale(ops: &Ops, only: Option<&str>) -> anyhow::Result<StaleDoc> {
    let _ = (ops, only);
    Ok(StaleDoc {
        nodes: Vec::new(),
        total: 0,
    })
}

/// `dns stale` as text.
pub fn stale_text(d: &StaleDoc) -> String {
    let _ = d;
    String::new()
}

/// The node `which` names (`n3` or `3`).
pub fn find_node<'a>(nodes: &'a [Node], which: &str) -> Option<&'a Node> {
    let _ = (nodes, which);
    None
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
