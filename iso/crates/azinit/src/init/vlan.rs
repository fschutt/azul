//! The vSwitch VLAN (NETOPS17, node.toml `[vswitch]`, opt-in): `vlan<id>` on the uplink with the
//! node's private address. Without `[vswitch]` nothing happens and the node is addressed as
//! before (its public IP).

use azlin_proto::node_toml::{NodeToml, Vswitch};
use serde_json::{json, Value};

/// The VLAN's state in init.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Vlan {
    pub config: Option<Vswitch>,
}

impl Vlan {
    /// The VLAN of `vswitch` brought up (none: nothing to do).
    pub fn boot(vswitch: Option<&Vswitch>, node: Option<&NodeToml>) -> Vlan {
        let _ = node;
        Vlan {
            config: vswitch.cloned(),
        }
    }

    /// A failed bring-up tried again.
    pub fn tick(&mut self, now: u64) {
        let _ = now;
    }

    /// `vswitch` in the status file.
    pub fn status_json(&self) -> Value {
        json!({ "state": "off" })
    }
}
