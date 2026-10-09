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
//! Open to everyone: 443 (S3 over TLS) and, while the block has no certificate and a node runs the
//! first-boot fallback, 9000. Port 7000 only from the block's other nodes; 9100 (admin) and 22 (the
//! rescue system: the firewall stays in force there) only from `--admin-from`.

use serde::Serialize;
use serde_json::Value;

/// Robot's limit of input rules per server.
pub const ROBOT_MAX_INPUT_RULES: usize = 10;

/// What a node's firewall is made of.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Inputs {
    /// The other nodes of the block (IPv4).
    pub peers: Vec<String>,
    /// Where the operator works from (CIDR): the admin port and SSH to the rescue system.
    pub admin_from: Vec<String>,
    /// The first-boot plain-HTTP port, while the block has no certificate.
    pub plain_port: Option<u16>,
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

/// The input rules of a Robot server, in order (first match wins), or why they do not fit.
pub fn robot_rules(i: &Inputs) -> Result<Vec<Rule>, String> {
    todo!(
        "robot_rules({}, {}, {:?})",
        i.peers.len(),
        i.admin_from.len(),
        i.plain_port
    )
}

/// The form `POST /firewall/{server}` takes: `status`, `filter_ipv6`, `whitelist_hos`, the input
/// rules as `rules[input][N][field]`, one output rule that accepts everything.
pub fn robot_form(rules: &[Rule]) -> Value {
    todo!("robot_form({})", rules.len())
}

/// The rules of a block's Cloud Firewall (stateful: no reply rules).
pub fn cloud_rules(i: &Inputs) -> Vec<Value> {
    todo!("cloud_rules({}, {})", i.peers.len(), i.admin_from.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inputs() -> Inputs {
        Inputs {
            peers: vec!["203.0.113.11".into(), "203.0.113.12".into()],
            admin_from: vec!["198.51.100.7/32".into()],
            plain_port: None,
        }
    }

    fn find<'a>(rules: &'a [Rule], port: &str) -> Vec<&'a Rule> {
        rules
            .iter()
            .filter(|r| r.dst_port.as_deref() == Some(port))
            .collect()
    }

    #[test]
    fn https_is_open_7000_only_to_the_peers_and_9100_and_22_only_to_the_operator() {
        let rules = robot_rules(&inputs()).unwrap();
        let https = find(&rules, "443");
        assert_eq!(https.len(), 1);
        assert_eq!(
            (https[0].protocol.as_str(), &https[0].src_ip),
            ("tcp", &None)
        );
        let cluster: Vec<_> = find(&rules, "7000")
            .iter()
            .map(|r| r.src_ip.clone())
            .collect();
        assert_eq!(
            cluster,
            vec![
                Some("203.0.113.11/32".into()),
                Some("203.0.113.12/32".into())
            ]
        );
        for port in ["9100", "22"] {
            let from: Vec<_> = find(&rules, port)
                .iter()
                .map(|r| r.src_ip.clone())
                .collect();
            assert_eq!(from, vec![Some("198.51.100.7/32".into())], "port {port}");
        }
        assert!(
            find(&rules, "9000").is_empty(),
            "no plain port with a certificate"
        );
        assert!(rules
            .iter()
            .all(|r| r.src_ip.is_some() || r.dst_port.as_deref() != Some("7000")));
    }

    #[test]
    fn replies_to_the_nodes_own_connections_get_through_the_stateless_firewall() {
        let rules = robot_rules(&inputs()).unwrap();
        let ack = rules
            .iter()
            .find(|r| r.tcp_flags.as_deref() == Some("ack"))
            .expect("established TCP");
        assert_eq!(ack.dst_port.as_deref(), Some("32768-65535"));
        let dns = rules
            .iter()
            .find(|r| r.protocol == "udp" && r.src_port.as_deref() == Some("53"))
            .expect("DNS replies");
        assert_eq!(dns.dst_port.as_deref(), Some("32768-65535"));
        assert!(
            rules
                .iter()
                .any(|r| r.protocol == "udp" && r.src_port.as_deref() == Some("123")),
            "NTP replies"
        );
        assert!(rules.len() <= ROBOT_MAX_INPUT_RULES);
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
            admin_from: vec!["198.51.100.7/32".into(), "198.51.100.8/32".into()],
            plain_port: Some(9000),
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
        assert!(rules.iter().all(|r| r["direction"] == "in"));
        assert!(rules.iter().all(|r| r["port"] != "32768-65535"), "stateful");
    }
}
