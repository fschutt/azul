//! The vSwitch VLAN (node.toml `[vswitch]`, opt-in): `vlan<id>` on the uplink with the node's
//! private address and the vSwitch's MTU, made over rtnetlink ([`super::nl`]). Without
//! `[vswitch]` nothing happens and the node is addressed as before (its public IP). A failure is
//! logged, shown in the status and retried every [`RETRY_SECS`]; it never stops the boot, and the
//! cluster traffic stays on the public addresses meanwhile.

use std::net::Ipv4Addr;

use azlin_proto::node_toml::{NodeToml, Vswitch};
use serde_json::{json, Value};

/// How often a failed bring-up is tried again.
pub const RETRY_SECS: u64 = 60;

/// What the VLAN needs, checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    /// `vlan<id>`.
    pub name: String,
    /// The physical interface it rides on.
    pub uplink: String,
    pub vlan_id: u16,
    pub addr: Ipv4Addr,
    pub prefix: u8,
    pub mtu: u16,
}

/// The plan for `v`: the uplink is `v.iface`, else node.toml's first `[[net]]` interface, else
/// the first of `interfaces`.
pub fn plan(v: &Vswitch, node: Option<&NodeToml>, interfaces: &[String]) -> Result<Plan, String> {
    let _ = (v, node, interfaces);
    Err("not built".into())
}

/// The RTM_NEWLINK message that makes `plan`'s VLAN on the interface with index `parent`.
pub fn newlink_msg(plan: &Plan, parent: u32, seq: u32) -> Vec<u8> {
    let _ = (plan, parent, seq);
    Vec::new()
}

/// The RTM_DELLINK message that removes the link named `name`.
pub fn dellink_msg(name: &str, seq: u32) -> Vec<u8> {
    let _ = (name, seq);
    Vec::new()
}

/// Where the VLAN is made: the kernel ([`Kernel`]), a fake in the tests.
pub trait Links {
    /// The index of interface `name`.
    fn index(&mut self, name: &str) -> Result<u32, String>;
    /// Whether a link `name` exists.
    fn exists(&mut self, name: &str) -> bool;
    /// One rtnetlink message, acknowledged.
    fn send(&mut self, msg: &[u8], seq: u32) -> Result<(), String>;
    /// The link `name` up with `addr/prefix`.
    fn up(&mut self, name: &str, addr: Ipv4Addr, prefix: u8) -> Result<(), String>;
}

/// The kernel: rtnetlink for the link, the interface ioctls of `net` for its address.
pub struct Kernel;

impl Links for Kernel {
    fn index(&mut self, name: &str) -> Result<u32, String> {
        let path = format!("/sys/class/net/{name}/ifindex");
        crate::util::safe_fs::read_regular_string(std::path::Path::new(&path), 32)
            .map_err(|e| format!("{name}: {e}"))?
            .trim()
            .parse()
            .map_err(|e| format!("{name}: ifindex: {e}"))
    }
    fn exists(&mut self, name: &str) -> bool {
        std::path::Path::new(&format!("/sys/class/net/{name}")).exists()
    }
    fn send(&mut self, msg: &[u8], seq: u32) -> Result<(), String> {
        let sock = super::nl::Socket::open(libc::NETLINK_ROUTE)
            .map_err(|e| format!("rtnetlink: {e}"))?;
        match sock.transact(msg, &[seq]) {
            Ok(super::nl::Reply::Acked) => Ok(()),
            Ok(super::nl::Reply::Refused { errno, .. }) => Err(format!(
                "rtnetlink refused the link: {} (the kernel may lack CONFIG_VLAN_8021Q)",
                std::io::Error::from_raw_os_error(errno)
            )),
            Err(e) => Err(format!("rtnetlink: {e}")),
        }
    }
    fn up(&mut self, name: &str, addr: Ipv4Addr, prefix: u8) -> Result<(), String> {
        super::net::link_up(name).map_err(|e| format!("{name}: up: {e}"))?;
        super::net::set_addr4(name, addr, prefix).map_err(|e| format!("{name}: {addr}/{prefix}: {e}"))
    }
}

/// The VLAN's state in init.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Vlan {
    pub config: Option<Vswitch>,
    pub plan: Option<Plan>,
    /// The link is up with its address.
    pub up: bool,
    pub error: Option<String>,
    pub tried_at: Option<u64>,
    seq: u32,
}

impl Vlan {
    /// The VLAN of `vswitch` brought up (none: nothing to do).
    pub fn boot(vswitch: Option<&Vswitch>, node: Option<&NodeToml>) -> Vlan {
        Vlan::boot_with(vswitch, node, &super::net::interfaces(), &mut Kernel, super::liveness::mono())
    }

    /// [`Vlan::boot`] over `links`.
    pub fn boot_with(
        vswitch: Option<&Vswitch>,
        node: Option<&NodeToml>,
        interfaces: &[String],
        links: &mut dyn Links,
        now: u64,
    ) -> Vlan {
        let _ = (node, interfaces, links, now);
        Vlan {
            config: vswitch.cloned(),
            ..Vlan::default()
        }
    }

    /// node.toml's `[vswitch]` changed (`azctl vswitch set`): the old VLAN removed, the new one
    /// brought up.
    pub fn reconfigure(
        &mut self,
        vswitch: Option<&Vswitch>,
        node: Option<&NodeToml>,
        interfaces: &[String],
        links: &mut dyn Links,
        now: u64,
    ) {
        let _ = (vswitch, node, interfaces, links, now);
    }

    /// A failed bring-up tried again every [`RETRY_SECS`].
    pub fn tick(&mut self, now: u64) {
        self.tick_with(&super::net::interfaces(), &mut Kernel, now);
    }

    /// [`Vlan::tick`] over `links`.
    pub fn tick_with(&mut self, interfaces: &[String], links: &mut dyn Links, now: u64) {
        let _ = (interfaces, links, now);
    }

    /// `vswitch` in the status file: `state` is `off`, `up` or `failed`.
    pub fn status_json(&self) -> Value {
        json!({ "state": "off" })
    }
}

#[cfg(test)]
mod tests {
    use super::super::nl::{attrs, messages};
    use super::*;
    use azlin_proto::keys::Seed;
    use azlin_proto::node_toml::{Dev, Firewall, Iroh, Net, Ports, Tls};

    fn vs(iface: Option<&str>) -> Vswitch {
        Vswitch {
            vlan_id: 4000,
            address: "10.42.0.13/24".into(),
            mtu: 1400,
            iface: iface.map(String::from),
        }
    }

    fn node(net: &[&str]) -> NodeToml {
        NodeToml {
            node_id: 3,
            seed: Seed::generate(),
            control_token: "eyJ".into(),
            control_url: None,
            admin_token_sha256: None,
            master_keys: vec![],
            net: net
                .iter()
                .map(|i| Net {
                    iface: i.to_string(),
                    ..Default::default()
                })
                .collect(),
            dns: vec![],
            dns_fallback: vec![],
            ntp: vec![],
            ports: Ports::default(),
            data_dirs: vec![],
            bind: None,
            dev: Dev::default(),
            iroh: Iroh::default(),
            tls: Tls::default(),
            firewall: Firewall::default(),
            vswitch: Some(vs(None)),
        }
    }

    fn ifaces() -> Vec<String> {
        vec!["eth1".into(), "eth0".into()]
    }

    #[test]
    fn the_vlan_rides_on_the_named_interface_else_the_first_net_one_else_the_first_there_is() {
        let p = plan(&vs(Some("enp1s0")), Some(&node(&["eth0"])), &ifaces()).unwrap();
        assert_eq!((p.name.as_str(), p.uplink.as_str()), ("vlan4000", "enp1s0"));
        assert_eq!((p.addr, p.prefix, p.mtu), ("10.42.0.13".parse().unwrap(), 24, 1400));
        assert_eq!(plan(&vs(None), Some(&node(&["eth0"])), &ifaces()).unwrap().uplink, "eth0");
        assert_eq!(plan(&vs(None), Some(&node(&[])), &ifaces()).unwrap().uplink, "eth1");
        assert!(plan(&vs(None), None, &[]).is_err(), "no interface at all");
        let mut bad = vs(None);
        bad.address = "203.0.113.5/24".into();
        assert!(plan(&bad, None, &ifaces()).is_err(), "not a private address");
    }

    #[test]
    fn the_link_message_is_an_rtm_newlink_of_kind_vlan_with_its_id_its_parent_and_its_mtu() {
        let p = plan(&vs(None), Some(&node(&["eth0"])), &ifaces()).unwrap();
        let b = newlink_msg(&p, 2, 77);
        let msgs = messages(&b);
        assert_eq!(msgs.len(), 1);
        let (typ, flags, seq, body) = msgs[0];
        assert_eq!((typ, seq), (16, 77), "RTM_NEWLINK");
        assert_eq!(flags & 0x605, 0x605, "request, ack, create, exclusive");
        let a = attrs(&body[16..]);
        let find = |t: u16| a.iter().find(|x| x.typ == t).unwrap().payload;
        assert_eq!(find(3), b"vlan4000\0", "IFLA_IFNAME");
        assert_eq!(find(5), &2u32.to_ne_bytes(), "IFLA_LINK: the uplink's index");
        assert_eq!(find(4), &1400u32.to_ne_bytes(), "IFLA_MTU");
        let info = attrs(find(18));
        assert_eq!(info[0].payload, b"vlan\0", "IFLA_INFO_KIND");
        let data = attrs(info[1].payload);
        assert_eq!(data[0].typ, 1);
        assert_eq!(data[0].payload, &4000u16.to_ne_bytes(), "IFLA_VLAN_ID");
        let d = dellink_msg("vlan4000", 78);
        let (typ, _, _, body) = messages(&d)[0];
        assert_eq!(typ, 17, "RTM_DELLINK");
        assert_eq!(attrs(&body[16..])[0].payload, b"vlan4000\0");
    }

    /// The kernel stand-in.
    #[derive(Default)]
    struct Fake {
        fail: Option<String>,
        links: Vec<String>,
        sent: Vec<u16>,
        up: Vec<(String, Ipv4Addr, u8)>,
    }

    impl Links for Fake {
        fn index(&mut self, name: &str) -> Result<u32, String> {
            if name.starts_with("eth") {
                Ok(2)
            } else {
                Err(format!("{name}: no such interface"))
            }
        }
        fn exists(&mut self, name: &str) -> bool {
            self.links.iter().any(|l| l == name)
        }
        fn send(&mut self, msg: &[u8], _seq: u32) -> Result<(), String> {
            let typ = messages(msg)[0].0;
            self.sent.push(typ);
            if let Some(e) = &self.fail {
                return Err(e.clone());
            }
            if typ == 16 {
                self.links.push("vlan4000".into());
            }
            Ok(())
        }
        fn up(&mut self, name: &str, addr: Ipv4Addr, prefix: u8) -> Result<(), String> {
            self.up.push((name.into(), addr, prefix));
            Ok(())
        }
    }

    #[test]
    fn the_vlan_comes_up_with_its_address_and_a_refusal_is_retried_without_stopping_the_boot() {
        let n = node(&["eth0"]);
        let mut k = Fake {
            fail: Some("rtnetlink refused the link: Operation not supported".into()),
            ..Fake::default()
        };
        let mut v = Vlan::boot_with(n.vswitch.as_ref(), Some(&n), &ifaces(), &mut k, 10);
        assert!(!v.up);
        assert_eq!(v.status_json()["state"], "failed");
        assert!(v.status_json()["error"].as_str().unwrap().contains("not supported"));
        v.tick_with(&ifaces(), &mut k, 10 + RETRY_SECS - 1);
        assert_eq!(k.sent.len(), 1, "not before the retry interval");
        k.fail = None;
        v.tick_with(&ifaces(), &mut k, 10 + RETRY_SECS);
        assert!(v.up, "{:?}", v.error);
        assert_eq!(k.up, vec![("vlan4000".to_string(), "10.42.0.13".parse().unwrap(), 24)]);
        let st = v.status_json();
        assert_eq!((st["state"].as_str(), st["iface"].as_str(), st["address"].as_str()), (Some("up"), Some("vlan4000"), Some("10.42.0.13/24")));
        // a link left from before (a re-executed init) is taken as it is
        let mut again = Fake { links: vec!["vlan4000".into()], ..Fake::default() };
        let v2 = Vlan::boot_with(n.vswitch.as_ref(), Some(&n), &ifaces(), &mut again, 1);
        assert!(v2.up && again.sent.is_empty());
        // no [vswitch]: nothing at all
        let mut none = Fake::default();
        let off = Vlan::boot_with(None, Some(&n), &ifaces(), &mut none, 1);
        assert_eq!(off.status_json()["state"], "off");
        assert!(none.sent.is_empty() && none.up.is_empty());
    }

    #[test]
    fn a_new_vswitch_section_replaces_the_vlan_and_removing_it_takes_the_vlan_down() {
        let n = node(&["eth0"]);
        let mut k = Fake::default();
        let mut v = Vlan::boot_with(n.vswitch.as_ref(), Some(&n), &ifaces(), &mut k, 1);
        assert!(v.up);
        let mut other = vs(None);
        other.vlan_id = 4001;
        other.address = "10.42.1.13/24".into();
        v.reconfigure(Some(&other), Some(&n), &ifaces(), &mut k, 2);
        assert_eq!(k.sent, vec![16, 17, 16], "made, the old one deleted, the new one made");
        assert_eq!(v.status_json()["vlan_id"], 4001);
        v.reconfigure(None, Some(&n), &ifaces(), &mut k, 3);
        assert_eq!(k.sent.last(), Some(&17), "removed");
        assert_eq!(v.status_json()["state"], "off");
    }
}
