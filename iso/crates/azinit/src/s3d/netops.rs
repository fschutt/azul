//! The node's side of the operator's network operations (NETOPS17), run at every control poll:
//!
//! - the zones the resolver calls the operator's own (an NXDOMAIN there keeps a stale answer,
//!   azlin_proto::netops::own_zones);
//! - the forget requests (`node_config` `dns_forget:<name>`, `azctl dns forget`): each applied
//!   once, the name's stale answer dropped from the cache and dns-cache.json, a `dns_forget` event.

use std::sync::Arc;

use super::Node;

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
