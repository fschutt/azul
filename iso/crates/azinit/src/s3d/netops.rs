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
