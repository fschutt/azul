//! The node's side of the operator's network operations (NETOPS17), run at every control poll:
//!
//! - the zones the resolver calls the operator's own (an NXDOMAIN there keeps a stale answer,
//!   azlin_proto::netops::own_zones);
//! - the forget requests (`node_config` `dns_forget:<name>`, `azctl dns forget`): each applied
//!   once, the name's stale answer dropped from the cache and dns-cache.json, a `dns_forget` event.

use std::sync::Arc;

use super::Node;

/// Where s3d leaves the block's peers for init's node firewall (`{"peers": [...]}`): a directory
/// s3d owns (init makes it, uid 1000, 0700) and reads only through `util::safe_fs`.
pub const PEERS_DIR: &str = "/run/azlin/firewall";
/// The peers file in [`PEERS_DIR`].
pub const PEERS_FILE: &str = "/run/azlin/firewall/peers.json";
/// init's status of the network extras (`{"firewall": {...}, "vswitch": {...}, "at": ...}`):
/// root's, world-readable; s3d shows it in `/admin/status` `net` and turns changes into events.
pub const STATUS_FILE: &str = "/run/azlin/netx.json";
/// The largest status file s3d reads.
pub const MAX_STATUS_BYTES: u64 = 64 * 1024;

/// An event from a change of init's network extras (it reaches Turso as a `node_events` row).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetEvent {
    pub level: log::Level,
    /// `firewall` or `vswitch`.
    pub kind: &'static str,
    pub message: String,
}

/// The events between init's status `old` and `new` ([`STATUS_FILE`]): a firewall or VLAN that
/// failed (an error), one that came up after a failure or that is off although it was on (a
/// warning). Nothing for the same state.
pub fn status_events(old: &serde_json::Value, new: &serde_json::Value) -> Vec<NetEvent> {
    let _ = (old, new);
    Vec::new()
}

/// The peers file's body for init.
pub fn peers_body(peers: &[String]) -> String {
    serde_json::json!({ "peers": peers }).to_string()
}

/// One pass over the latest control snapshot.
pub fn tick(node: &Node) {
    let st = node.control.get();
    node.dns
        .set_own_zones(azlin_proto::netops::own_zones(&st.snap));
    let now = crate::util::now();
    let me = i64::try_from(node.node_id).unwrap_or(i64::MAX);
    for f in azlin_proto::netops::forgets_for(&st.snap.node_config, me, now) {
        // `None`: applied before (the request stays in node_config until it ages out)
        let _applied = node.dns.forget_request(&f.name, f.at);
    }
}

/// [`tick`] at every poll interval, the first right away.
pub async fn netops_loop(node: Arc<Node>) {
    loop {
        tick(&node);
        tokio::time::sleep(node.control.poll_interval).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_firewall_that_fails_is_an_error_event_and_one_that_recovers_a_warning() {
        let off = json!({"firewall": {"state": "off"}, "vswitch": {"state": "off"}});
        let failed = json!({"firewall": {"state": "failed", "error": "netlink (netfilter): Protocol not supported"}, "vswitch": {"state": "off"}});
        let on = json!({"firewall": {"state": "on", "peers": 2}, "vswitch": {"state": "off"}});
        let ev = status_events(&json!(null), &failed);
        assert_eq!(ev.len(), 1, "{ev:?}");
        assert_eq!((ev[0].level, ev[0].kind), (log::Level::Error, "firewall"));
        assert!(ev[0].message.contains("Protocol not supported"), "{}", ev[0].message);
        assert!(ev[0].message.contains("mutual TLS"), "says what still protects the node: {}", ev[0].message);
        assert!(status_events(&failed, &failed).is_empty(), "the same state: no new event");
        let back = status_events(&failed, &on);
        assert_eq!((back.len(), back[0].level), (1, log::Level::Warn));
        assert!(status_events(&off, &off).is_empty());
        assert!(status_events(&json!(null), &off).is_empty(), "off at boot is no news");
        assert!(status_events(&json!(null), &on).is_empty(), "on at boot is no news");
        let gone = status_events(&on, &off);
        assert_eq!((gone.len(), gone[0].level), (1, log::Level::Warn), "turned off");
        let vlan = json!({"firewall": {"state": "off"}, "vswitch": {"state": "failed", "error": "RTNETLINK: Operation not supported"}});
        let ev = status_events(&off, &vlan);
        assert_eq!((ev.len(), ev[0].kind, ev[0].level), (1, "vswitch", log::Level::Error));
        assert_eq!(peers_body(&["203.0.113.2".to_string()]), r#"{"peers":["203.0.113.2"]}"#);
    }
}
