//! The node's side of the operator's network operations, run at every control poll:
//!
//! - the zones the resolver calls the operator's own (an NXDOMAIN there keeps a stale answer,
//!   azlin_proto::netops::own_zones);
//! - the forget requests (`node_config` `dns_forget:<name>`, `azctl dns forget`): each applied
//!   once, the name's stale answer dropped from the cache and dns-cache.json, a `dns_forget` event;
//! - under init: the block's peers for the node firewall, init's status of the firewall and the
//!   vSwitch (events, `/admin/status` `net`), and which peers answer on their vSwitch address.
//!
//! Nothing here changes the firewall or the vSwitch of this node: the operator does it with an order that init checks
//! ([`crate::contract::orders::MachineOrder`]).

use std::collections::BTreeSet;
use std::net::Ipv4Addr;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, RwLock};
use std::time::Duration;

use azlin_proto::admin_doc::{FirewallState, NetStatus, VlanState};
use azlin_proto::control::ControlSnapshot;
use azlin_proto::units::{NodeClock, UnixSecs};

use super::Node;

/// Where s3d leaves the block's peers for init's node firewall (`{"peers": [...]}`): a directory
/// s3d owns (init makes it, uid 1000, 0700) and reads only through `util::safe_fs`.
pub const PEERS_DIR: &str = crate::contract::files::FIREWALL_DIR;
/// The peers file in [`PEERS_DIR`].
pub const PEERS_FILE: &str = crate::contract::files::PEERS_FILE;
/// init's status of the network extras (`{"firewall": {...}, "vswitch": {...}, "at": ...}`):
/// root's, world-readable; s3d shows it in `/admin/status` `net` and turns changes into events.
pub const STATUS_FILE: &str = crate::contract::files::NET_STATUS;
/// The largest status file s3d reads.
pub const MAX_STATUS_BYTES: azlin_proto::units::ByteSize =
    azlin_proto::units::ByteSize::new(64 * 1024);
/// Since when init's firewall state is `failed` in its status `status`, `prev` being what s3d saw
/// before; none while it is on or off, or without a status (the watcher's `firewall` alert).
pub fn firewall_failed_since(
    prev: Option<i64>,
    status: Option<&NetStatus>,
    now: UnixSecs<NodeClock>,
) -> Option<i64> {
    let now = now.get();
    let failed = status.is_some_and(|s| s.firewall.state == FirewallState::Failed);
    // init's own time first: it outlives s3d, whose restart would start the 10 minutes over (K4-10)
    let by_init = status
        .and_then(|s| s.firewall.failed_since)
        .filter(|t| *t > 0);
    match (failed, by_init) {
        (true, Some(t)) => Some(t),
        _ => azlin_proto::alerts::since(prev, failed, now),
    }
}

/// Since when init's SNTP sync fails, from its status `status` (the watcher's `time-sync` alert).
pub fn time_sync_failed_since(status: Option<&NetStatus>) -> Option<i64> {
    status
        .and_then(|s| s.time.sync_failed_since)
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
        time_sync_failed_since(status().as_ref()),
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

/// Where one part of init's status is, as its events see it: the firewall's `on` and the VLAN's
/// `up` are both up (ARCH27 K9-6: the events matched the firewall's word for both, so a VLAN that
/// came up or went off made none).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Part {
    Off,
    Up,
    Failed,
}

fn firewall_part(s: FirewallState) -> Part {
    match s {
        FirewallState::Off => Part::Off,
        FirewallState::On => Part::Up,
        FirewallState::Failed => Part::Failed,
    }
}

fn vlan_part(s: VlanState) -> Part {
    match s {
        VlanState::Off => Part::Off,
        VlanState::Up => Part::Up,
        VlanState::Failed => Part::Failed,
    }
}

/// The events between init's status `old` (None: s3d saw none yet) and `new` ([`STATUS_FILE`]):
/// a firewall or VLAN that failed (an error), one that came up after a failure or that is off
/// although it was up (a warning). Nothing for the same state.
pub fn status_events(old: Option<&NetStatus>, new: &NetStatus) -> Vec<NetEvent> {
    let parts = |s: &NetStatus| {
        [
            (firewall_part(s.firewall.state), s.firewall.error.clone()),
            (vlan_part(s.vswitch.state), s.vswitch.error.clone()),
        ]
    };
    let now = parts(new);
    let before = old.map(parts);
    let mut out = Vec::new();
    for (i, (kind, what, fallback)) in [
        (
            "firewall",
            "the node firewall",
            // what still protects the node depends on the state: only the minimal table in the kernel
            // (the full ruleset was refused) is a filter that admits the peers and admin_from, and
            // the words for no filter at all were told of it too (X-DELTA-NODE-INIT-19)
            if new.firewall.minimal {
                "only the minimal table is in force: the S3 port(s) are open, the cluster port to the peers and the admin port to admin_from; the iroh port is closed and invalid packets are not dropped until the full ruleset applies"
            } else {
                "the node serves without a filter: the cluster port behind mutual TLS, the admin port behind its token"
            },
        ),
        (
            "vswitch",
            "the vSwitch VLAN",
            "the cluster traffic stays on the public addresses",
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let was = before.as_ref().and_then(|b| b.get(i)).map(|(p, _)| *p);
        let Some((is, error)) = now.get(i) else {
            continue;
        };
        let error = error.as_deref().unwrap_or("no reason given");
        match (was, *is) {
            // still failed, but behind another filter than the one the last event told of
            // (the minimal table went in, or went out again)
            (Some(Part::Failed), Part::Failed)
                if i == 0 && old.is_some_and(|o| o.firewall.minimal != new.firewall.minimal) =>
            {
                out.push(NetEvent {
                    level: log::Level::Warn,
                    kind,
                    message: format!("{what} is still not up ({error}); {fallback}"),
                })
            }
            (Some(w), now) if w == now => {}
            (_, Part::Failed) => out.push(NetEvent {
                level: log::Level::Error,
                kind,
                message: format!("{what} is not up ({error}); {fallback}"),
            }),
            (Some(Part::Failed), Part::Up) => out.push(NetEvent {
                level: log::Level::Warn,
                kind,
                message: format!("{what} is up now"),
            }),
            (Some(Part::Up), Part::Off) => out.push(NetEvent {
                level: log::Level::Warn,
                kind,
                message: format!("{what} is off now (node.toml)"),
            }),
            _ => {}
        }
    }
    out
}

/// The peers file's body for init.
pub fn peers_body(peers: &[String]) -> String {
    serde_json::json!({ "peers": peers }).to_string()
}

/// init's status of the network extras as last read (`/admin/status` `net`).
static NET_STATUS: RwLock<Option<NetStatus>> = RwLock::new(None);

/// The peers whose vSwitch address answered the last probe ([`probe_privates`]).
static PRIVATE_OK: RwLock<BTreeSet<i64>> = RwLock::new(BTreeSet::new());

/// This node's vSwitch address, once init reports its VLAN up with the address the signed row
/// names (none otherwise: the peers are dialed on their public addresses).
pub fn my_private(snap: &ControlSnapshot, me: i64) -> Option<Ipv4Addr> {
    let row = azlin_proto::netops::private_addr(&snap.node_config, me)?;
    let vs = status()?.vswitch;
    let ip = vs
        .address
        .as_deref()
        .and_then(|a| a.split('/').next())
        .and_then(|a| a.parse::<Ipv4Addr>().ok());
    (vs.state == VlanState::Up && ip == Some(row)).then_some(row)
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

/// `/admin/status` `net`: init's status of the firewall and the vSwitch (None in process mode or
/// before init wrote one).
pub fn status() -> Option<NetStatus> {
    NET_STATUS.read().map(|g| g.clone()).unwrap_or(None)
}

/// What the loop remembers between passes.
#[derive(Default)]
pub(crate) struct Seen {
    /// The peers file last written.
    peers: Option<String>,
    /// init's status last read (the events are its changes).
    status: Option<NetStatus>,
    /// Why the peers file was last not written (said once).
    peers_error: Option<String>,
    /// Why init's status file was last not read (said once).
    status_error: Option<String>,
}

/// The block's peers for init's firewall, left in `path` ([`PEERS_FILE`]) when they changed since
/// `seen` last wrote them: never while the snapshot names no nodes yet (the boot set from
/// node.toml stays). A write that fails is said once for each reason, and tried again at the next
/// pass.
pub(crate) fn leave_peers(
    path: &std::path::Path,
    snap: &ControlSnapshot,
    me: i64,
    seen: &mut Seen,
) {
    if snap.nodes.is_empty() {
        return;
    }
    let body = peers_body(&azlin_proto::netops::peers_of(snap, me));
    if seen.peers.as_deref() == Some(body.as_str()) {
        return;
    }
    match crate::util::durable::DurableFile::secret(path).replace(body.as_bytes()) {
        Ok(()) => {
            seen.peers = Some(body);
            seen.peers_error = None;
        }
        Err(e) => {
            let e = e.to_string();
            if seen.peers_error.as_deref() != Some(e.as_str()) {
                log::warn!(target: "azlin::firewall", "{}: {e}; init's firewall keeps the peers it has", path.display());
            }
            seen.peers_error = Some(e);
        }
    }
}

/// init's status in the file `path` ([`STATUS_FILE`]): a small regular file, read as a
/// [`NetStatus`].
pub(crate) fn read_status_in(path: &std::path::Path) -> Result<NetStatus, String> {
    let bytes = crate::util::safe_fs::read_regular(path, MAX_STATUS_BYTES.get())
        .map_err(|e| e.to_string())?;
    serde_json::from_slice::<NetStatus>(&bytes).map_err(|e| e.to_string())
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
    leave_peers(std::path::Path::new(PEERS_FILE), &st.snap, me, seen);
    // init's status: events for its changes, the latest for /admin/status. A file that does not
    // read is said once (it used to be passed over in silence, keeping the last state shown)
    let status = match read_status_in(std::path::Path::new(STATUS_FILE)) {
        Ok(s) => {
            seen.status_error = None;
            s
        }
        Err(e) => {
            if seen.status_error.as_deref() != Some(e.as_str()) {
                log::warn!(target: "azlin::firewall", "{STATUS_FILE}: {e}; /admin/status shows init's last status read");
            }
            seen.status_error = Some(e);
            return;
        }
    };
    // init's word on the upgrade: a node whose release is pending its promotion tells its Raft group
    // it speaks only the base protocol (X-DELTA-NODE2-4); a status that did not read leaves the last
    // word in force
    node.raft.set_upgrade_pending(status.upgrade.pending);
    let prev = Some(FIREWALL_FAILED_SINCE.load(Ordering::Relaxed)).filter(|t| *t > 0);
    let since = firewall_failed_since(prev, Some(&status), UnixSecs::new(now));
    FIREWALL_FAILED_SINCE.store(since.unwrap_or(0), Ordering::Relaxed);
    for e in status_events(seen.status.as_ref(), &status) {
        match e.kind {
            "firewall" => log::log!(target: "azlin::firewall", e.level, "{}", e.message),
            _ => log::log!(target: "azlin::vswitch", e.level, "{}", e.message),
        }
    }
    if let Ok(mut g) = NET_STATUS.write() {
        *g = Some(status.clone());
    }
    seen.status = Some(status);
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

    /// init's status with the firewall and the VLAN in these states.
    fn net(fw: FirewallState, vlan: VlanState, error: Option<&str>) -> NetStatus {
        NetStatus {
            firewall: azlin_proto::admin_doc::FirewallStatus {
                state: fw,
                error: error
                    .filter(|_| fw == FirewallState::Failed)
                    .map(String::from),
                ..Default::default()
            },
            vswitch: azlin_proto::admin_doc::VswitchStatus {
                state: vlan,
                error: error
                    .filter(|_| vlan == VlanState::Failed)
                    .map(String::from),
                ..Default::default()
            },
            ..Default::default()
        }
    }

    #[test]
    fn a_failed_firewall_counts_from_when_s3d_first_saw_it_and_an_up_one_not_at_all() {
        let failed = net(FirewallState::Failed, VlanState::Off, None);
        let on = net(FirewallState::On, VlanState::Off, None);
        assert_eq!(
            firewall_failed_since(None, Some(&failed), UnixSecs::new(100)),
            Some(100)
        );
        assert_eq!(
            firewall_failed_since(Some(100), Some(&failed), UnixSecs::new(400)),
            Some(100)
        );
        assert_eq!(
            firewall_failed_since(Some(100), Some(&on), UnixSecs::new(500)),
            None
        );
        assert_eq!(
            firewall_failed_since(None, None, UnixSecs::new(500)),
            None,
            "no status: no claim"
        );
    }

    /// K4-10: the firewall's failure counted from when this s3d first saw it, so an s3d that
    /// restarted more often than every 10 minutes never paged. init keeps the time, and a restarted
    /// s3d (no time of its own) takes it.
    #[test]
    fn k4_10_a_restarted_s3d_counts_the_firewall_failure_from_inits_time() {
        let mut failed = NetStatus::default();
        failed.firewall.state = FirewallState::Failed;
        failed.firewall.failed_since = Some(1_000);
        assert_eq!(
            firewall_failed_since(None, Some(&failed), UnixSecs::new(5_000)),
            Some(1_000),
            "the restart started the 10 minutes over"
        );
        assert_eq!(
            firewall_failed_since(Some(3_000), Some(&failed), UnixSecs::new(5_000)),
            Some(1_000)
        );
        // init's time stays when the firewall is up again: nothing is failed
        let mut on = NetStatus::default();
        on.firewall.state = FirewallState::On;
        assert_eq!(
            firewall_failed_since(Some(1_000), Some(&on), UnixSecs::new(5_000)),
            None
        );
        // the file as init writes it carries the time
        let back: NetStatus =
            serde_json::from_str(&serde_json::to_string(&failed).unwrap()).unwrap();
        assert_eq!(back.firewall.failed_since, Some(1_000));
    }

    #[test]
    fn inits_time_sync_failure_reads_from_its_status_file() {
        let mut failing = NetStatus::default();
        failing.time.sync_failed_since = Some(1_000);
        assert_eq!(time_sync_failed_since(Some(&failing)), Some(1_000));
        assert_eq!(time_sync_failed_since(Some(&NetStatus::default())), None);
        assert_eq!(time_sync_failed_since(None), None, "no status file");
        // the file as init writes it reads back, an older init's without `time` too
        let file = serde_json::to_string(&failing).unwrap();
        let back: NetStatus = serde_json::from_str(&file).unwrap();
        assert_eq!(back, failing);
        let older: NetStatus =
            serde_json::from_value(json!({"firewall": {"state": "on", "enabled": true, "applied": true, "error": null, "peers": 0, "tcp_any": [], "udp_any": [], "admin_from": [], "warnings": []}, "vswitch": {"state": "off"}}))
                .unwrap();
        assert_eq!(time_sync_failed_since(Some(&older)), None, "an older init");
    }

    #[test]
    fn a_firewall_that_fails_is_an_error_event_and_one_that_recovers_a_warning() {
        let off = net(FirewallState::Off, VlanState::Off, None);
        let failed = net(
            FirewallState::Failed,
            VlanState::Off,
            Some("netlink (netfilter): Protocol not supported"),
        );
        let on = net(FirewallState::On, VlanState::Off, None);
        let ev = status_events(None, &failed);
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
            status_events(Some(&failed), &failed).is_empty(),
            "the same state: no new event"
        );
        // X-DELTA-NODE-INIT-19: behind the minimal table the node does not serve "without a filter"
        let mut minimal = failed.clone();
        minimal.firewall.minimal = true;
        let ev = status_events(None, &minimal);
        assert_eq!(ev.len(), 1, "{ev:?}");
        assert!(
            ev[0].message.contains("minimal table") && ev[0].message.contains("admin_from"),
            "{}",
            ev[0].message
        );
        assert!(
            !ev[0].message.contains("without a filter") && !ev[0].message.contains("mutual TLS"),
            "the words for no filter at all are false behind the minimal table: {}",
            ev[0].message
        );
        // the minimal table going in after "no filter" is news: still failed, another state
        let news = status_events(Some(&failed), &minimal);
        assert_eq!(
            (news.len(), news[0].level),
            (1, log::Level::Warn),
            "{news:?}"
        );
        assert!(
            news[0].message.contains("minimal table"),
            "{}",
            news[0].message
        );
        assert!(status_events(Some(&minimal), &minimal).is_empty());
        let back = status_events(Some(&failed), &on);
        assert_eq!((back.len(), back[0].level), (1, log::Level::Warn));
        assert!(status_events(Some(&off), &off).is_empty());
        assert!(
            status_events(None, &off).is_empty(),
            "off at boot is no news"
        );
        assert!(status_events(None, &on).is_empty(), "on at boot is no news");
        let gone = status_events(Some(&on), &off);
        assert_eq!(
            (gone.len(), gone[0].level),
            (1, log::Level::Warn),
            "turned off"
        );
        let vlan = net(
            FirewallState::Off,
            VlanState::Failed,
            Some("RTNETLINK: Operation not supported"),
        );
        let ev = status_events(Some(&off), &vlan);
        assert_eq!(
            (ev.len(), ev[0].kind, ev[0].level),
            (1, "vswitch", log::Level::Error)
        );
        assert_eq!(
            peers_body(&["203.0.113.2".to_string()]),
            r#"{"peers":["203.0.113.2"]}"#
        );
    }

    /// ARCH27 K9-6: init writes the VLAN's state as `up`, and the events matched `on` (the
    /// firewall's word) for both parts, so a VLAN that came back up or was switched off made no
    /// event. Both are events now.
    #[test]
    fn k9_6_a_vlan_that_comes_back_up_or_is_switched_off_is_an_event() {
        let failed = net(
            FirewallState::On,
            VlanState::Failed,
            Some("RTNETLINK: busy"),
        );
        let up = net(FirewallState::On, VlanState::Up, None);
        let off = net(FirewallState::On, VlanState::Off, None);
        let back = status_events(Some(&failed), &up);
        assert_eq!(back.len(), 1, "{back:?}");
        assert_eq!((back[0].kind, back[0].level), ("vswitch", log::Level::Warn));
        assert!(back[0].message.contains("up now"), "{}", back[0].message);
        let gone = status_events(Some(&up), &off);
        assert_eq!(gone.len(), 1, "{gone:?}");
        assert_eq!((gone[0].kind, gone[0].level), ("vswitch", log::Level::Warn));
        assert!(gone[0].message.contains("off now"), "{}", gone[0].message);
        // the wire words are init's: `up` for the VLAN, `on` for the firewall
        let wire = serde_json::to_value(&up).unwrap();
        assert_eq!(wire["vswitch"]["state"], "up");
        assert_eq!(wire["firewall"]["state"], "on");
    }
}
