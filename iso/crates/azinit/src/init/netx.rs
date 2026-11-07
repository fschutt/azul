//! The optional network extras init sets up after the network: the node firewall
//! ([`super::firewall`]) and, with the vSwitch, its VLAN ([`super::vlan`]). init's main calls them
//! at two points. [`NetExtras::boot`] runs right after the network is configured and before s3d
//! starts, so no port is open unfiltered while the firewall is on. [`NetExtras::tick`] runs in the
//! main loop. Neither ever fails or blocks longer than a netlink deadline (5 s).
//!
//! What they did goes to [`STATUS_FILE`] (root's, world-readable). s3d shows it under `net` in
//! `/admin/status` and turns a failure into an event that reaches Turso (`s3d::netops`). init's own
//! warnings reach Turso through the log ring and logship.

use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};

use azlin_proto::admin_doc::NetStatus;
use azlin_proto::node_toml::NodeToml;
use azlin_proto::units::UnixSecs;

use super::firewall::{self, Firewall, Kernel};

/// The extras' status for s3d (`{"firewall": {...}, "vswitch": {...}}`), defined with its reader.
pub use crate::s3d::netops::STATUS_FILE;

/// The extras of this boot.
pub struct NetExtras {
    /// The node firewall's state; its status goes to the status file.
    pub firewall: Firewall,
    /// The vSwitch VLAN's state; its status goes to the status file.
    pub vlan: super::vlan::Vlan,
    /// The status last written (without its times).
    written: Option<NetStatus>,
    /// Since when the firewall is `failed` (unix seconds), kept by init, which outlives s3d: a
    /// restart of s3d no longer starts the `firewall` alert's 10 minutes over (K4-10). A
    /// re-executed init takes it from the status file the run before it wrote (DURABLE27 round 2).
    firewall_failed_since: Option<i64>,
    /// Where the status goes ([`STATUS_FILE`]; a test's own).
    status_path: PathBuf,
    /// Why the peers file was last refused (said once).
    peers_error: Option<String>,
    /// Why the status file was last not written (said once).
    status_error: Option<String>,
    /// node.toml's (length, modified) when last read: a change of `[vswitch]` or `[firewall]`
    /// at runtime (`POST /admin/vswitch`) is applied without a reboot.
    node_seen: Option<(u64, i64)>,
    /// node.toml's sections as last applied.
    applied: (
        Option<azlin_proto::node_toml::Vswitch>,
        azlin_proto::node_toml::Firewall,
    ),
}

/// The largest node.toml init reads back.
const MAX_NODE_TOML_BYTES: u64 = 1024 * 1024;

/// (length, modified) of `path`.
fn seen(path: &Path) -> Option<(u64, i64)> {
    use std::os::unix::fs::MetadataExt;
    std::fs::symlink_metadata(path)
        .ok()
        .map(|m| (m.len(), m.mtime()))
}

impl NetExtras {
    /// Brings the VLAN up (when node.toml has `[vswitch]`), then applies the firewall (when
    /// `[firewall]` is enabled), and writes the status.
    pub fn boot(node: Option<&NodeToml>) -> NetExtras {
        let vlan = super::vlan::Vlan::boot(node.and_then(|n| n.vswitch.as_ref()), node);
        let firewall = Firewall::boot(node, &mut Kernel, super::liveness::mono());
        NetExtras::with(firewall, vlan, node, Path::new(STATUS_FILE))
    }

    /// The extras of `firewall` and `vlan` as they came up, their status written to `status_path`
    /// (and the firewall's `failed_since` read from it first).
    fn with(
        firewall: Firewall,
        vlan: super::vlan::Vlan,
        node: Option<&NodeToml>,
        status_path: &Path,
    ) -> NetExtras {
        let mut x = NetExtras {
            firewall,
            vlan,
            written: None,
            firewall_failed_since: failed_since_in(status_path),
            status_path: status_path.to_path_buf(),
            peers_error: None,
            status_error: None,
            node_seen: seen(Path::new(super::NODE_TOML)),
            applied: (
                node.and_then(|n| n.vswitch.clone()),
                node.map(|n| n.firewall.clone()).unwrap_or_default(),
            ),
        };
        x.write_status();
        x
    }

    /// Takes the peers s3d left (when the file changed), retries a failed firewall or VLAN, and
    /// writes the status when it changed.
    pub fn tick(&mut self) {
        self.follow_node_toml();
        let peers = if self.firewall.enabled {
            self.read_peers()
        } else {
            None
        };
        self.firewall
            .tick(peers, &mut Kernel, super::liveness::mono());
        self.vlan.tick(super::liveness::mono());
        self.write_status();
    }

    /// Applies node.toml's `[vswitch]` and `[firewall]` again when they changed, because init
    /// rewrote the file for a request from s3d.
    fn follow_node_toml(&mut self) {
        let path = Path::new(super::NODE_TOML);
        let now_seen = seen(path);
        if now_seen.is_none() || now_seen == self.node_seen {
            return;
        }
        self.node_seen = now_seen;
        let node = match crate::util::safe_fs::read_regular_string(path, MAX_NODE_TOML_BYTES)
            .map_err(|e| e.to_string())
            .and_then(|t| NodeToml::parse(&t).map_err(|e| e.to_string()))
        {
            Ok(n) => n,
            Err(e) => {
                crate::initwarn!(
                    "{}: {e}; the VLAN and the firewall stay as they are",
                    super::NODE_TOML
                );
                return;
            }
        };
        let now = super::liveness::mono();
        if node.vswitch != self.applied.0 {
            self.vlan.reconfigure(
                node.vswitch.as_ref(),
                Some(&node),
                &super::net::interfaces(),
                &mut super::vlan::Kernel,
                now,
            );
        }
        if node.firewall != self.applied.1 {
            let earlier = std::mem::replace(
                &mut self.firewall,
                Firewall::boot(Some(&node), &mut Kernel, now),
            );
            // a ruleset that was in the kernel once is not put aside for the minimal table by a
            // change of node.toml that the kernel refuses
            self.firewall.keep_history(&earlier);
        }
        self.applied = (node.vswitch.clone(), node.firewall.clone());
    }

    /// [`firewall::PEERS_FILE`] when it changed since the last read and holds a valid list.
    fn read_peers(&mut self) -> Option<Vec<Ipv4Addr>> {
        let path = Path::new(firewall::PEERS_FILE);
        let now_seen = seen(path);
        if now_seen.is_none() || now_seen == self.firewall.peers_seen {
            return None;
        }
        self.firewall.peers_seen = now_seen;
        let parsed = crate::util::safe_fs::read_regular(path, firewall::MAX_PEERS_BYTES.get())
            .map_err(|e| e.to_string())
            .and_then(|b| firewall::parse_peers(&b));
        match parsed {
            Ok(p) => {
                self.peers_error = None;
                Some(p)
            }
            Err(e) => {
                if self.peers_error.as_deref() != Some(e.as_str()) {
                    crate::initwarn!(
                        "firewall: {}: {e}; the cluster port keeps its peers",
                        firewall::PEERS_FILE
                    );
                }
                self.peers_error = Some(e);
                None
            }
        }
    }

    /// The status for s3d (without its time), written when it changed.
    pub fn status(&self) -> NetStatus {
        NetStatus {
            firewall: self.firewall.status(),
            vswitch: self.vlan.status(),
            time: super::sntp::time_status(super::sntp::failing_since()),
            at: None,
        }
    }

    fn write_status(&mut self) {
        let now = self.status();
        if self.written.as_ref() == Some(&now) {
            return;
        }
        let t = crate::util::now();
        let failed = now.firewall.state == azlin_proto::admin_doc::FirewallState::Failed;
        self.firewall_failed_since =
            azlin_proto::alerts::since(self.firewall_failed_since, failed, t);
        let doc = NetStatus {
            at: Some(UnixSecs::new(t)),
            firewall: azlin_proto::admin_doc::FirewallStatus {
                failed_since: self.firewall_failed_since,
                ..now.firewall.clone()
            },
            ..now.clone()
        };
        let body = match serde_json::to_string(&doc) {
            Ok(b) => b,
            Err(e) => {
                crate::initwarn!(
                    "{}: {e}; s3d does not see the firewall's state",
                    self.status_path.display()
                );
                return;
            }
        };
        match crate::util::durable::DurableFile::new(&self.status_path).replace(body.as_bytes()) {
            Ok(()) => {
                self.written = Some(now);
                self.status_error = None;
            }
            Err(e) => {
                let e = e.to_string();
                if self.status_error.as_deref() != Some(e.as_str()) {
                    crate::initwarn!(
                        "{}: {e}; s3d does not see the firewall's state",
                        self.status_path.display()
                    );
                }
                self.status_error = Some(e);
            }
        }
    }
}

/// The firewall's `failed_since` in the status file at `path` (an earlier run of init's this boot:
/// `/run` outlives a re-executed init), when it says the firewall failed.
fn failed_since_in(path: &Path) -> Option<i64> {
    let text = crate::util::safe_fs::read_regular_string(path, 64 * 1024).ok()?;
    let v: NetStatus = serde_json::from_str(&text).ok()?;
    if v.firewall.state != azlin_proto::admin_doc::FirewallState::Failed {
        return None;
    }
    v.firewall.failed_since
}

#[cfg(test)]
mod tests {
    use super::*;

    /// No kernel: every batch fails.
    struct NoKernel;

    impl firewall::Netfilter for NoKernel {
        fn send(&mut self, _batch: &[u8], _acks: &[u32]) -> Result<(), String> {
            Err("no nf_tables here".into())
        }
    }

    fn status(path: &Path) -> NetStatus {
        serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
    }

    fn failed_since(path: &Path) -> Option<i64> {
        status(path).firewall.failed_since
    }

    /// TESTREVIEW27 (DURABLE27, K4-10): the writer of the firewall's `failed_since` was never run.
    /// Driven through it: a failed firewall's time is written with the status and kept while it
    /// stays failed (a rewrite for another reason keeps it), cleared once it is on; and a
    /// re-executed init (DURABLE27 round 2: it started the alert's 10 minutes over) takes the time
    /// the run before it wrote.
    #[test]
    fn round2_the_firewall_s_failed_since_is_written_kept_and_survives_a_re_executed_init() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("netx.json");
        let failed = || {
            let mut fw = Firewall::boot(None, &mut NoKernel, 0);
            fw.enabled = true;
            fw.applied = false;
            fw.error = Some("no nf_tables here".into());
            fw
        };
        let mut x = NetExtras::with(failed(), Default::default(), None, &path);
        let since = failed_since(&path);
        let t = since.expect("a failed firewall's time was not written");
        // written again for another reason (its error changed): the time stays
        x.firewall.error = Some("still no nf_tables".into());
        x.write_status();
        assert_eq!(failed_since(&path), since);
        assert_eq!(
            status(&path).firewall.state,
            azlin_proto::admin_doc::FirewallState::Failed
        );
        // init runs again this boot: the time is the first run's
        let mut again = NetExtras::with(failed(), Default::default(), None, &path);
        assert_eq!(
            failed_since(&path),
            Some(t),
            "a re-executed init started over"
        );
        // on again: cleared, and a later failure starts a new time
        again.firewall.applied = true;
        again.firewall.error = None;
        again.write_status();
        assert!(failed_since(&path).is_none(), "{:?}", status(&path));
        assert_eq!(failed_since_in(&path), None);
    }
}
