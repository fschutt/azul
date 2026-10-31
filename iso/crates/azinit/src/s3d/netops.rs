//! The node's side of the operator's network operations, run at every control poll:
//!
//! - the zones the resolver calls the operator's own (an NXDOMAIN there keeps a stale answer,
//!   azlin_proto::netops::own_zones);
//! - the forget requests (`node_config` `dns_forget:<name>`, `azctl dns forget`): each applied
//!   once, the name's stale answer dropped from the cache and dns-cache.json, a `dns_forget` event;
//! - under init: the block's peers for the node firewall, init's status of the firewall and the
//!   vSwitch (events, `/admin/status` `net`), and which peers answer on their vSwitch address;
//! - `POST /admin/vswitch` ([`set_vswitch`]): node.toml's `[vswitch]` set or removed.

use std::collections::BTreeSet;
use std::net::Ipv4Addr;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, RwLock};
use std::time::Duration;

use azlin_proto::control::ControlSnapshot;

use super::admin::{self, AdminError, ConfigRequest, FirewallChange, VswitchChange};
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
/// The status file's object about init's clock (`{"time": {"sync_failed_since": <unix secs>}}`;
/// absent or null while the SNTP sync works).
pub const TIME_KEY: &str = "time";
/// The field of [`TIME_KEY`]: since when init's SNTP sync fails.
pub const SYNC_FAILED_SINCE: &str = "sync_failed_since";

/// Since when init's firewall state is `failed` in its status `status`, `prev` being what s3d saw
/// before; none while it is on or off (the watcher's `firewall` alert).
pub fn firewall_failed_since(
    prev: Option<i64>,
    status: &serde_json::Value,
    now: i64,
) -> Option<i64> {
    let fw = status.get("firewall");
    let state = fw.and_then(|f| f.get("state"));
    let failed = state.and_then(serde_json::Value::as_str) == Some("failed");
    // init's own time first: it outlives s3d, whose restart would start the 10 minutes over (K4-10)
    let by_init = fw
        .and_then(|f| f.get(FIREWALL_FAILED_SINCE_KEY))
        .and_then(serde_json::Value::as_i64)
        .filter(|t| *t > 0);
    match (failed, by_init) {
        (true, Some(t)) => Some(t),
        _ => azlin_proto::alerts::since(prev, failed, now),
    }
}

/// The key of init's status (`firewall`) that says since when the firewall failed.
pub const FIREWALL_FAILED_SINCE_KEY: &str = "failed_since";

/// Since when init's SNTP sync fails, from its status `status` (the watcher's `time-sync` alert).
pub fn time_sync_failed_since(status: &serde_json::Value) -> Option<i64> {
    status
        .get(TIME_KEY)
        .and_then(|t| t.get(SYNC_FAILED_SINCE))
        .and_then(serde_json::Value::as_i64)
        .filter(|t| *t > 0)
}

/// Since when init's firewall is `failed` as this s3d first saw it (unix seconds; 0: it is not).
static FIREWALL_FAILED_SINCE: AtomicI64 = AtomicI64::new(0);

/// What init's status says for the alerts: since when its firewall failed and since when its
/// SNTP sync fails (the heartbeat writes both into `node_status.conditions`).
pub fn init_conditions() -> (Option<i64>, Option<i64>) {
    let fw = FIREWALL_FAILED_SINCE.load(Ordering::Relaxed);
    (
        (fw > 0).then_some(fw),
        time_sync_failed_since(&status_json()),
    )
}

/// An event from a change of init's network extras (it reaches Turso as a `node_events` row).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetEvent {
    /// Error for a failure, warning for a recovery or a switch-off: both reach node_events.
    pub level: log::Level,
    /// `firewall` or `vswitch`.
    pub kind: &'static str,
    /// What happened and what still protects the node.
    pub message: String,
}

/// The events between init's status `old` and `new` ([`STATUS_FILE`]): a firewall or VLAN that
/// failed (an error), one that came up after a failure or that is off although it was on (a
/// warning). Nothing for the same state.
pub fn status_events(old: &serde_json::Value, new: &serde_json::Value) -> Vec<NetEvent> {
    let mut out = Vec::new();
    for (kind, what, fallback) in [
        (
            "firewall",
            "the node firewall",
            "the node serves without it: the cluster port behind mutual TLS with pinned keys, the admin port behind its token",
        ),
        (
            "vswitch",
            "the vSwitch VLAN",
            "the cluster traffic stays on the public addresses",
        ),
    ] {
        let was = str_at(old, kind, "state");
        let is = str_at(new, kind, "state").unwrap_or("off");
        let error = str_at(new, kind, "error").unwrap_or("no reason given");
        match (was, is) {
            (Some(w), i) if w == i => {}
            (_, "failed") => out.push(NetEvent {
                level: log::Level::Error,
                kind,
                message: format!("{what} is not up ({error}); {fallback}"),
            }),
            (Some("failed"), "on") => out.push(NetEvent {
                level: log::Level::Warn,
                kind,
                message: format!("{what} is up now"),
            }),
            (Some("on"), "off") => out.push(NetEvent {
                level: log::Level::Warn,
                kind,
                message: format!("{what} is off now (node.toml)"),
            }),
            _ => {}
        }
    }
    out
}

/// `v[kind][key]` as text, without a Value index (the node's library denies indexing, n12).
fn str_at<'v>(v: &'v serde_json::Value, kind: &str, key: &str) -> Option<&'v str> {
    v.get(kind)?.get(key)?.as_str()
}

/// The peers file's body for init.
pub fn peers_body(peers: &[String]) -> String {
    serde_json::json!({ "peers": peers }).to_string()
}

/// init's status of the network extras as last read (`/admin/status` `net`).
static NET_STATUS: RwLock<Option<serde_json::Value>> = RwLock::new(None);

/// The peers whose vSwitch address answered the last probe ([`probe_privates`]).
static PRIVATE_OK: RwLock<BTreeSet<i64>> = RwLock::new(BTreeSet::new());

/// This node's vSwitch address, once init reports its VLAN up with the address the signed row
/// names (none otherwise: the peers are dialed on their public addresses).
pub fn my_private(snap: &ControlSnapshot, me: i64) -> Option<Ipv4Addr> {
    let row = azlin_proto::netops::private_addr(&snap.node_config, me)?;
    let st = status_json();
    let v = st.get("vswitch");
    let up = v
        .and_then(|v| v.get("state"))
        .and_then(serde_json::Value::as_str)
        == Some("up");
    let ip = v
        .and_then(|v| v.get("address"))
        .and_then(serde_json::Value::as_str)
        .and_then(|a| a.split('/').next())
        .and_then(|a| a.parse::<Ipv4Addr>().ok());
    (up && ip == Some(row)).then_some(row)
}

/// A peer's vSwitch address when its row names one and it answered the last probe: a peer whose
/// VLAN went down is dialed on its public address again within one poll.
pub fn peer_private(snap: &ControlSnapshot, id: i64) -> Option<Ipv4Addr> {
    let ip = azlin_proto::netops::private_addr(&snap.node_config, id)?;
    let ok = PRIVATE_OK.read().map(|s| s.contains(&id)).unwrap_or(false);
    ok.then_some(ip)
}

/// A TCP connect to every other node's vSwitch address (2 s each, only while this node's VLAN
/// is up): who answers is dialed there ([`peer_private`]).
async fn probe_privates(snap: &ControlSnapshot, me: i64) {
    let mut ok = BTreeSet::new();
    if my_private(snap, me).is_some() {
        for n in snap.nodes.iter().filter(|n| n.id != me) {
            let Some(ip) = azlin_proto::netops::private_addr(&snap.node_config, n.id) else {
                continue;
            };
            let target = azlin_proto::netops::cluster_target(&n.cluster_addr, Some(ip), Some(ip));
            let probe = tokio::net::TcpStream::connect(target.as_str());
            if let Ok(Ok(_)) = tokio::time::timeout(Duration::from_secs(2), probe).await {
                ok.insert(n.id);
            }
        }
    }
    let changed = PRIVATE_OK.read().map(|s| *s != ok).unwrap_or(true);
    if changed {
        log::info!(target: "azlin::vswitch", "peers on the vSwitch: {:?}", ok);
        if let Ok(mut s) = PRIVATE_OK.write() {
            *s = ok;
        }
    }
}

/// `POST /admin/vswitch` (the admin token checked by the caller): `{"vswitch": {"vlan_id": 4000,
/// "address": "10.42.0.11/24", "mtu": 1400}}` sets node.toml's `[vswitch]`, `{"vswitch": null}`
/// removes it; init brings the VLAN up or down within seconds of writing node.toml.
pub async fn set_vswitch(node: &Node, body: &[u8]) -> Result<serde_json::Value, AdminError> {
    let v: serde_json::Value = serde_json::from_slice(body)
        .map_err(|e| AdminError::BadRequest(azlin_proto::scrub::serde_message(&e.to_string())))?;
    let change = match v.get("vswitch").unwrap_or(&serde_json::Value::Null) {
        serde_json::Value::Null => VswitchChange::Remove,
        section => {
            let vs: azlin_proto::node_toml::Vswitch = serde_json::from_value(section.clone())
                .map_err(|e| AdminError::BadRequest(format!("vswitch: {e}")))?;
            azlin_proto::netops::validate_vswitch(&vs).map_err(AdminError::BadRequest)?;
            VswitchChange::Set(vs)
        }
    };
    let req = ConfigRequest {
        id: admin::request_id(),
        vswitch: Some(change.clone()),
        ..Default::default()
    };
    admin::persist(&node.admin.persist, &req).await?;
    let (what, section) = match change {
        VswitchChange::Set(vs) => (
            format!(
                "set: VLAN {} with {}, MTU {}",
                vs.vlan_id, vs.address, vs.mtu
            ),
            serde_json::to_value(&vs).unwrap_or(serde_json::Value::Null),
        ),
        VswitchChange::Remove => ("removed".to_string(), serde_json::Value::Null),
    };
    log::warn!(target: "azlin::vswitch", "node.toml [vswitch] {what} (the operator, through the admin port)");
    Ok(serde_json::json!({ "vswitch": section, "persisted": true }))
}

/// The change `POST /admin/firewall` asks for: `{"enabled": true, "admin_from": ["198.51.100.7/32"]}`.
/// `enabled` is needed; without `admin_from` the node keeps its own, and an empty list opens the
/// admin port to anyone (the token still guards it).
pub fn firewall_change(v: &serde_json::Value) -> Result<FirewallChange, String> {
    let enabled = v
        .get("enabled")
        .and_then(serde_json::Value::as_bool)
        .ok_or("enabled: true or false")?;
    let admin_from = match v.get("admin_from") {
        None | Some(serde_json::Value::Null) => None,
        Some(serde_json::Value::Array(items)) => {
            let mut list = Vec::new();
            for item in items {
                let s = item
                    .as_str()
                    .ok_or_else(|| format!("admin_from: {item} is no range"))?;
                list.push(s.to_string());
            }
            Some(azlin_proto::netops::admin_from(&list)?)
        }
        Some(_) => return Err("admin_from: a list of IPv4 ranges".into()),
    };
    Ok(FirewallChange {
        enabled,
        admin_from,
    })
}

/// Why a release build refuses `change` (OD6, ENTERPRISE27 n10): the firewall stays on, and the
/// admin port is never opened to everyone; none when it may be made.
pub fn release_refusal(change: &FirewallChange) -> Option<String> {
    if !change.enabled {
        return Some(
            "a release build keeps the node firewall on: it cannot be turned off".to_string(),
        );
    }
    if change.admin_from.as_ref().is_some_and(|l| l.is_empty()) {
        return Some(
            "a release build opens the admin port only to admin_from ranges: an empty list is refused"
                .to_string(),
        );
    }
    None
}

/// `POST /admin/firewall` (the admin token checked by the caller): node.toml's `[firewall]`
/// changed as [`firewall_change`] reads the body. init applies the ruleset or removes it within
/// seconds of writing node.toml, and `/admin/status` `net.firewall` says what it did.
pub async fn set_firewall(node: &Node, body: &[u8]) -> Result<serde_json::Value, AdminError> {
    let v: serde_json::Value = serde_json::from_slice(body)
        .map_err(|e| AdminError::BadRequest(azlin_proto::scrub::serde_message(&e.to_string())))?;
    let change = firewall_change(&v).map_err(AdminError::BadRequest)?;
    if !super::dev_build() {
        if let Some(why) = release_refusal(&change) {
            return Err(AdminError::BadRequest(why));
        }
    }
    let req = ConfigRequest {
        id: admin::request_id(),
        firewall: Some(change.clone()),
        ..Default::default()
    };
    admin::persist(&node.admin.persist, &req).await?;
    let from = match &change.admin_from {
        None => "its admin_from kept".to_string(),
        Some(list) if list.is_empty() => "the admin port from anyone".to_string(),
        Some(list) => format!("the admin port from {}", list.join(", ")),
    };
    let state = if change.enabled { "on" } else { "off" };
    log::warn!(target: "azlin::firewall", "node.toml [firewall] {state}, {from} (the operator, through the admin port)");
    Ok(serde_json::json!({ "firewall": change, "persisted": true }))
}

/// `/admin/status` `net`: init's status of the firewall and the vSwitch (`null` in process mode
/// or before init wrote one).
pub fn status_json() -> serde_json::Value {
    NET_STATUS
        .read()
        .map(|g| g.clone().unwrap_or(serde_json::Value::Null))
        .unwrap_or(serde_json::Value::Null)
}

/// What the loop remembers between passes.
#[derive(Default)]
struct Seen {
    /// The peers file last written.
    peers: Option<String>,
    /// init's status last read (the events are its changes).
    status: serde_json::Value,
    /// Why the peers file was last not written (said once).
    peers_error: Option<String>,
}

/// One pass over the latest control snapshot.
fn tick(node: &Node, seen: &mut Seen) {
    let st = node.control.get();
    node.dns
        .set_own_zones(azlin_proto::netops::own_zones(&st.snap));
    let now = crate::util::now();
    let me = i64::try_from(node.node_id).unwrap_or(i64::MAX);
    for f in azlin_proto::netops::forgets_for(&st.snap.node_config, me, now) {
        // `None`: applied before (the request stays in node_config until it ages out)
        let _applied = node.dns.forget_request(&f.name, f.at);
    }
    if super::platform::Platform::current().is_process() {
        return;
    }
    // the block's peers for init's firewall: written when they changed, never empty while the
    // snapshot names no nodes yet (the boot set from node.toml stays)
    if !st.snap.nodes.is_empty() {
        let body = peers_body(&azlin_proto::netops::peers_of(&st.snap, me));
        if seen.peers.as_deref() != Some(body.as_str()) {
            let path = std::path::Path::new(PEERS_FILE);
            match crate::util::durable::DurableFile::secret(path).replace(body.as_bytes()) {
                Ok(()) => {
                    seen.peers = Some(body);
                    seen.peers_error = None;
                }
                Err(e) => {
                    let e = e.to_string();
                    if seen.peers_error.as_deref() != Some(e.as_str()) {
                        log::warn!(target: "azlin::firewall", "{PEERS_FILE}: {e}; init's firewall keeps the peers it has");
                    }
                    seen.peers_error = Some(e);
                }
            }
        }
    }
    // init's status: events for its changes, the latest for /admin/status
    let path = std::path::Path::new(STATUS_FILE);
    let status = crate::util::safe_fs::read_regular(path, MAX_STATUS_BYTES)
        .ok()
        .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok());
    if let Some(status) = status {
        let prev = Some(FIREWALL_FAILED_SINCE.load(Ordering::Relaxed)).filter(|t| *t > 0);
        let since = firewall_failed_since(prev, &status, now);
        FIREWALL_FAILED_SINCE.store(since.unwrap_or(0), Ordering::Relaxed);
        for e in status_events(&seen.status, &status) {
            match e.kind {
                "firewall" => log::log!(target: "azlin::firewall", e.level, "{}", e.message),
                _ => log::log!(target: "azlin::vswitch", e.level, "{}", e.message),
            }
        }
        if let Ok(mut g) = NET_STATUS.write() {
            *g = Some(status.clone());
        }
        seen.status = status;
    }
}

/// [`tick`] at every poll interval, the first right away, then the vSwitch probe.
pub async fn netops_loop(node: Arc<Node>) {
    let mut seen = Seen::default();
    loop {
        tick(&node, &mut seen);
        let st = node.control.get();
        let me = i64::try_from(node.node_id).unwrap_or(i64::MAX);
        probe_privates(&st.snap, me).await;
        tokio::time::sleep(node.control.poll_interval).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_failed_firewall_counts_from_when_s3d_first_saw_it_and_an_up_one_not_at_all() {
        let failed = json!({"firewall": {"state": "failed"}});
        let on = json!({"firewall": {"state": "on"}});
        assert_eq!(firewall_failed_since(None, &failed, 100), Some(100));
        assert_eq!(firewall_failed_since(Some(100), &failed, 400), Some(100));
        assert_eq!(firewall_failed_since(Some(100), &on, 500), None);
        assert_eq!(
            firewall_failed_since(None, &json!(null), 500),
            None,
            "no status: no claim"
        );
    }

    /// K4-10: the firewall's failure counted from when this s3d first saw it, so an s3d that
    /// restarted more often than every 10 minutes never paged. init keeps the time, and a restarted
    /// s3d (no time of its own) takes it.
    #[test]
    fn k4_10_a_restarted_s3d_counts_the_firewall_failure_from_inits_time() {
        let failed = json!({"firewall": {"state": "failed", FIREWALL_FAILED_SINCE_KEY: 1_000}});
        assert_eq!(
            firewall_failed_since(None, &failed, 5_000),
            Some(1_000),
            "the restart started the 10 minutes over"
        );
        assert_eq!(
            firewall_failed_since(Some(3_000), &failed, 5_000),
            Some(1_000)
        );
        // init's time stays when the firewall is up again: nothing is failed
        let on = json!({"firewall": {"state": "on", FIREWALL_FAILED_SINCE_KEY: null}});
        assert_eq!(firewall_failed_since(Some(1_000), &on, 5_000), None);
    }

    #[test]
    fn inits_time_sync_failure_reads_from_its_status_file() {
        let failing = json!({TIME_KEY: {SYNC_FAILED_SINCE: 1_000}});
        assert_eq!(time_sync_failed_since(&failing), Some(1_000));
        assert_eq!(
            time_sync_failed_since(&json!({TIME_KEY: {SYNC_FAILED_SINCE: null}})),
            None
        );
        assert_eq!(
            time_sync_failed_since(&json!({"firewall": {}})),
            None,
            "an older init"
        );
    }

    #[test]
    fn a_firewall_request_names_enabled_and_may_name_admin_from_as_ipv4_ranges() {
        let c = firewall_change(&json!({"enabled": true})).unwrap();
        let kept = FirewallChange {
            enabled: true,
            admin_from: None,
        };
        assert_eq!(c, kept, "no admin_from: the node keeps its own");
        let two = json!({"enabled": false, "admin_from": ["198.51.100.7", "192.0.2.0/24"]});
        let c = firewall_change(&two).unwrap();
        assert!(!c.enabled);
        let ranges = vec!["198.51.100.7/32".to_string(), "192.0.2.0/24".to_string()];
        assert_eq!(c.admin_from, Some(ranges));
        let anyone = firewall_change(&json!({"enabled": true, "admin_from": []})).unwrap();
        assert_eq!(anyone.admin_from, Some(vec![]));
        assert!(firewall_change(&json!({})).unwrap_err().contains("enabled"));
        assert!(firewall_change(&json!({"enabled": "yes"})).is_err());
        let one = json!({"enabled": true, "admin_from": "198.51.100.7"});
        assert!(firewall_change(&one).is_err(), "a list");
        let name = json!({"enabled": true, "admin_from": ["office"]});
        assert!(firewall_change(&name).unwrap_err().contains("office"));
        assert!(firewall_change(&json!({"enabled": true, "admin_from": [7]})).is_err());
    }

    /// A release build takes no request that turns the firewall off or opens the admin port to
    /// everyone; a range, or the node's own list kept, it takes (OD6, n10).
    #[test]
    fn a_release_build_refuses_to_turn_the_firewall_off_or_open_the_admin_port() {
        let change = |v| firewall_change(&v).unwrap();
        let off = change(json!({"enabled": false}));
        assert!(release_refusal(&off).unwrap().contains("off"));
        let anyone = change(json!({"enabled": true, "admin_from": []}));
        assert!(release_refusal(&anyone).unwrap().contains("admin_from"));
        let range = change(json!({"enabled": true, "admin_from": ["198.51.100.7"]}));
        assert_eq!(release_refusal(&range), None);
        assert_eq!(release_refusal(&change(json!({"enabled": true}))), None);
    }

    #[test]
    fn a_firewall_that_fails_is_an_error_event_and_one_that_recovers_a_warning() {
        let off = json!({"firewall": {"state": "off"}, "vswitch": {"state": "off"}});
        let failed = json!({"firewall": {"state": "failed", "error": "netlink (netfilter): Protocol not supported"}, "vswitch": {"state": "off"}});
        let on = json!({"firewall": {"state": "on", "peers": 2}, "vswitch": {"state": "off"}});
        let ev = status_events(&json!(null), &failed);
        assert_eq!(ev.len(), 1, "{ev:?}");
        assert_eq!((ev[0].level, ev[0].kind), (log::Level::Error, "firewall"));
        assert!(
            ev[0].message.contains("Protocol not supported"),
            "{}",
            ev[0].message
        );
        assert!(
            ev[0].message.contains("mutual TLS"),
            "says what still protects the node: {}",
            ev[0].message
        );
        assert!(
            status_events(&failed, &failed).is_empty(),
            "the same state: no new event"
        );
        let back = status_events(&failed, &on);
        assert_eq!((back.len(), back[0].level), (1, log::Level::Warn));
        assert!(status_events(&off, &off).is_empty());
        assert!(
            status_events(&json!(null), &off).is_empty(),
            "off at boot is no news"
        );
        assert!(
            status_events(&json!(null), &on).is_empty(),
            "on at boot is no news"
        );
        let gone = status_events(&on, &off);
        assert_eq!(
            (gone.len(), gone[0].level),
            (1, log::Level::Warn),
            "turned off"
        );
        let vlan = json!({"firewall": {"state": "off"}, "vswitch": {"state": "failed", "error": "RTNETLINK: Operation not supported"}});
        let ev = status_events(&off, &vlan);
        assert_eq!(
            (ev.len(), ev[0].kind, ev[0].level),
            (1, "vswitch", log::Level::Error)
        );
        assert_eq!(
            peers_body(&["203.0.113.2".to_string()]),
            r#"{"peers":["203.0.113.2"]}"#
        );
    }
}
