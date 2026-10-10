//! The optional network extras init sets up after the network (NETOPS17): the node firewall
//! ([`super::firewall`]) and, with the vSwitch, its VLAN ([`super::vlan`]). Two hook points in
//! init's main: [`NetExtras::boot`] right after the network is configured (before s3d starts, so
//! no port is open unfiltered once the firewall is on) and [`NetExtras::tick`] in the main loop.
//! Neither ever fails or blocks longer than a netlink deadline (5 s).
//!
//! What they did goes to [`STATUS_FILE`] (root's, world-readable): s3d shows it in
//! `/admin/status` `net` and turns a failure into an event that reaches Turso
//! (`s3d::netops`); init's own warnings reach Turso through the log ring and logship.

use std::net::Ipv4Addr;
use std::path::Path;

use azlin_proto::node_toml::NodeToml;
use serde_json::{json, Value};

use super::firewall::{self, Firewall, Kernel};

/// The extras' status for s3d (`{"firewall": {...}, "vswitch": {...}}`), defined with its reader.
pub use crate::s3d::netops::STATUS_FILE;

/// The extras of this boot.
pub struct NetExtras {
    pub firewall: Firewall,
    pub vlan: super::vlan::Vlan,
    /// The status last written (without its time).
    written: Option<Value>,
    /// Why the peers file was last refused (said once).
    peers_error: Option<String>,
    /// Why the status file was last not written (said once).
    status_error: Option<String>,
}

impl NetExtras {
    /// The VLAN up (when node.toml has `[vswitch]`), then the firewall applied (when `[firewall]
    /// enabled`); the status written.
    pub fn boot(node: Option<&NodeToml>) -> NetExtras {
        let vlan = super::vlan::Vlan::boot(node.and_then(|n| n.vswitch.as_ref()), node);
        let firewall = Firewall::boot(node, &mut Kernel, super::liveness::mono());
        let mut x = NetExtras {
            firewall,
            vlan,
            written: None,
            peers_error: None,
            status_error: None,
        };
        x.write_status();
        x
    }

    /// The peers s3d left (when the file changed), a retry of a failed firewall or VLAN, the
    /// status written when it changed.
    pub fn tick(&mut self) {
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

    /// [`firewall::PEERS_FILE`] when it changed since the last read and holds a valid list.
    fn read_peers(&mut self) -> Option<Vec<Ipv4Addr>> {
        let path = Path::new(firewall::PEERS_FILE);
        let seen = std::fs::symlink_metadata(path).ok().map(|m| {
            use std::os::unix::fs::MetadataExt;
            (m.len(), m.mtime())
        });
        if seen.is_none() || seen == self.firewall.peers_seen {
            return None;
        }
        self.firewall.peers_seen = seen;
        let parsed = crate::util::safe_fs::read_regular(path, firewall::MAX_PEERS_BYTES)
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

    /// The status for s3d, written when it changed.
    pub fn status(&self) -> Value {
        json!({
            "firewall": self.firewall.status_json(),
            "vswitch": self.vlan.status_json(),
        })
    }

    fn write_status(&mut self) {
        let now = self.status();
        if self.written.as_ref() == Some(&now) {
            return;
        }
        let mut doc = now.clone();
        doc["at"] = json!(crate::util::now());
        let body = doc.to_string();
        match crate::util::safe_fs::write_atomic_mode(Path::new(STATUS_FILE), body.as_bytes(), 0o644)
        {
            Ok(()) => {
                self.written = Some(now);
                self.status_error = None;
            }
            Err(e) => {
                let e = e.to_string();
                if self.status_error.as_deref() != Some(e.as_str()) {
                    crate::initwarn!("{STATUS_FILE}: {e}; s3d does not see the firewall's state");
                }
                self.status_error = Some(e);
            }
        }
    }
}
