//! The vSwitch VLAN (node.toml `[vswitch]`, opt-in): `vlan<id>` on the uplink with the node's
//! private address and the vSwitch's MTU, made over rtnetlink ([`super::nl`]). Without
//! `[vswitch]` nothing happens, and the node is reached on its public IP. A failure is logged,
//! shown in the status and retried every [`RETRY_SECS`]. It never stops the boot, and the cluster
//! traffic stays on the public addresses meanwhile.

use std::net::Ipv4Addr;

use azlin_proto::admin_doc::{VlanState, VswitchStatus};
use azlin_proto::node_toml::{NodeToml, Vswitch};

/// How often a failed bring-up is tried again.
pub const RETRY_SECS: azlin_proto::units::Secs = azlin_proto::units::Secs::new(60);

/// What the VLAN needs, checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    /// `vlan<id>`.
    pub name: String,
    /// The physical interface it rides on.
    pub uplink: String,
    /// The 802.1Q tag.
    pub vlan_id: u16,
    /// The node's address on the vSwitch.
    pub addr: Ipv4Addr,
    /// Its prefix length: the subnet route comes with the address.
    pub prefix: u8,
    /// The link's MTU (frames above the vSwitch's are dropped there).
    pub mtu: u16,
}

/// The plan for `v`: the uplink is `v.iface`, else node.toml's first `[[net]]` interface, else
/// the first of `interfaces`.
pub fn plan(v: &Vswitch, node: Option<&NodeToml>, interfaces: &[String]) -> Result<Plan, String> {
    let (addr, prefix) = azlin_proto::netops::validate_vswitch(v)?;
    let uplink = v
        .iface
        .clone()
        .filter(|i| !i.trim().is_empty())
        .or_else(|| node.and_then(|n| n.net.first()).map(|n| n.iface.clone()))
        .or_else(|| interfaces.first().cloned())
        .ok_or("no interface to carry the VLAN")?;
    Ok(Plan {
        name: format!("vlan{}", v.vlan_id),
        uplink,
        vlan_id: v.vlan_id,
        addr,
        prefix,
        mtu: v.mtu,
    })
}

const RTM_NEWLINK: u16 = 16;
const RTM_DELLINK: u16 = 17;
const IFLA_IFNAME: u16 = 3;
const IFLA_MTU: u16 = 4;
const IFLA_LINK: u16 = 5;
const IFLA_LINKINFO: u16 = 18;
const IFLA_INFO_KIND: u16 = 1;
const IFLA_INFO_DATA: u16 = 2;
const IFLA_VLAN_ID: u16 = 1;

/// `struct ifinfomsg` with every field zero: family unspecified, no index (a new link, or one
/// named by IFLA_IFNAME).
const IFINFOMSG: [u8; 16] = [0; 16];

/// The RTM_NEWLINK message that makes `plan`'s VLAN on the interface with index `parent`.
pub fn newlink_msg(plan: &Plan, parent: u32, seq: u32) -> Vec<u8> {
    use super::nl::{Msg, F_ACK, F_CREATE, F_EXCL, F_REQUEST};
    Msg::new(RTM_NEWLINK, F_REQUEST | F_ACK | F_CREATE | F_EXCL, seq)
        .raw(&IFINFOMSG)
        .str(IFLA_IFNAME, &plan.name)
        .ne32(IFLA_LINK, parent)
        .ne32(IFLA_MTU, u32::from(plan.mtu))
        .begin(IFLA_LINKINFO)
        .str(IFLA_INFO_KIND, "vlan")
        .begin(IFLA_INFO_DATA)
        .ne16(IFLA_VLAN_ID, plan.vlan_id)
        .end()
        .end()
        .finish()
}

/// The RTM_DELLINK message that removes the link named `name`.
pub fn dellink_msg(name: &str, seq: u32) -> Vec<u8> {
    use super::nl::{Msg, F_ACK, F_REQUEST};
    Msg::new(RTM_DELLINK, F_REQUEST | F_ACK, seq)
        .raw(&IFINFOMSG)
        .str(IFLA_IFNAME, name)
        .finish()
}

/// Where the VLAN is made: the kernel ([`Kernel`]), a fake in the tests.
pub trait Links {
    /// The index of interface `name`.
    fn index(&mut self, name: &str) -> Result<u32, String>;
    /// Whether a link `name` exists; an error when that cannot be looked at (a failed stat is no "no such link": it was read as
    /// one, X-ARCH30-3A-17).
    fn exists(&mut self, name: &str) -> Result<bool, String>;
    /// One rtnetlink message, acknowledged.
    fn send(&mut self, msg: &[u8], seq: u32) -> Result<(), String>;
    /// The link `name` up with `addr/prefix`.
    fn up(&mut self, name: &str, addr: Ipv4Addr, prefix: u8) -> Result<(), String>;
}

/// The kernel: rtnetlink for the link, the interface ioctls of `net` for its address.
pub struct Kernel;

impl Links for Kernel {
    fn index(&mut self, name: &str) -> Result<u32, String> {
        let index = super::net::ifindex(name).map_err(|e| format!("{name}: {e}"))?;
        u32::try_from(index).map_err(|_| format!("{name}: ifindex {index} is no index"))
    }
    fn exists(&mut self, name: &str) -> Result<bool, String> {
        let path = std::path::Path::new("/sys/class/net").join(name);
        crate::util::present::present(&path).map_err(|e| format!("{}: {e}", path.display()))
    }
    fn send(&mut self, msg: &[u8], seq: u32) -> Result<(), String> {
        // NETLINK_ROUTE is netlink's protocol 0, which rustix spells `None`.
        let sock = super::nl::Socket::open(None).map_err(|e| format!("rtnetlink: {e}"))?;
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
        super::net::set_addr4(name, addr, prefix)
            .map_err(|e| format!("{name}: {addr}/{prefix}: {e}"))
    }
}

/// The VLAN's state in init.
#[derive(Debug, Clone, Default)]
pub struct Vlan {
    /// node.toml's `[vswitch]` (none: off); a reconfigure compares against it.
    pub config: Option<Vswitch>,
    /// node.toml as the plan reads it (its first `[[net]]` interface is the default uplink).
    node: Option<NodeToml>,
    /// The link made from it, kept to take it down again.
    pub plan: Option<Plan>,
    /// The link is up with its address.
    pub up: bool,
    /// Why the last bring-up failed (said once, shown in the status).
    pub error: Option<String>,
    /// When the last bring-up ran (monotonic seconds): the retry waits from it.
    pub tried_at: Option<u64>,
    /// The last netlink sequence number used.
    seq: u32,
}

impl Vlan {
    /// Brings up the VLAN of `vswitch` (None: nothing to do).
    pub fn boot(vswitch: Option<&Vswitch>, node: Option<&NodeToml>) -> Vlan {
        Vlan::boot_with(
            vswitch,
            node,
            &super::net::interfaces(),
            &mut Kernel,
            super::liveness::mono(),
        )
    }

    /// [`Vlan::boot`] over `links`.
    pub fn boot_with(
        vswitch: Option<&Vswitch>,
        node: Option<&NodeToml>,
        interfaces: &[String],
        links: &mut dyn Links,
        now: u64,
    ) -> Vlan {
        let mut v = Vlan {
            config: vswitch.cloned(),
            node: node.cloned(),
            seq: 1,
            ..Vlan::default()
        };
        if v.config.is_some() {
            v.bring_up(interfaces, links, now);
        }
        v
    }

    fn next_seq(&mut self) -> u32 {
        self.seq = self.seq.wrapping_add(1);
        self.seq
    }

    /// Makes the plan and brings the link up with its address. Keeps the reason when it fails.
    fn bring_up(&mut self, interfaces: &[String], links: &mut dyn Links, now: u64) {
        self.tried_at = Some(now);
        let Some(cfg) = self.config.clone() else {
            return;
        };
        let result = plan(&cfg, self.node.as_ref(), interfaces).and_then(|p| {
            self.plan = Some(p.clone());
            if !links.exists(&p.name)? {
                let parent = links.index(&p.uplink)?;
                let seq = self.next_seq();
                links.send(&newlink_msg(&p, parent, seq), seq)?;
            }
            links.up(&p.name, p.addr, p.prefix)
        });
        match result {
            Ok(()) => {
                if let Some(p) = &self.plan {
                    crate::initlog!(
                        "vswitch: {} up on {} with {}/{} (MTU {})",
                        p.name,
                        p.uplink,
                        p.addr,
                        p.prefix,
                        p.mtu
                    );
                }
                self.up = true;
                self.error = None;
            }
            Err(e) => {
                if self.error.as_deref() != Some(e.as_str()) {
                    let msg = format!(
                        "vswitch: not up ({e}); the cluster traffic stays on the public addresses; tried again in {RETRY_SECS} s", RETRY_SECS = RETRY_SECS.get()
                    );
                    crate::initwarn!("{msg}");
                    super::status::note_error(&msg);
                }
                self.up = false;
                self.error = Some(e);
            }
        }
    }

    /// Removes the link of the current plan (best effort: a link that is not there is fine, and one that cannot be looked
    /// at is not removed and said).
    fn take_down(&mut self, links: &mut dyn Links) {
        if let Some(p) = self.plan.take() {
            match links.exists(&p.name) {
                Ok(true) => {
                    let seq = self.next_seq();
                    match links.send(&dellink_msg(&p.name, seq), seq) {
                        Ok(()) => crate::initlog!("vswitch: {} removed", p.name),
                        Err(e) => crate::initwarn!("vswitch: {} not removed: {e}", p.name),
                    }
                }
                Ok(false) => {}
                Err(e) => crate::initwarn!("vswitch: {} not removed: {e}", p.name),
            }
        }
        self.up = false;
        self.error = None;
    }

    /// node.toml's `[vswitch]` changed (`azctl vswitch set`): removes the old VLAN and brings up
    /// the new one.
    pub fn reconfigure(
        &mut self,
        vswitch: Option<&Vswitch>,
        node: Option<&NodeToml>,
        interfaces: &[String],
        links: &mut dyn Links,
        now: u64,
    ) {
        if vswitch == self.config.as_ref() {
            return;
        }
        self.take_down(links);
        self.config = vswitch.cloned();
        self.node = node.cloned();
        if self.config.is_some() {
            self.bring_up(interfaces, links, now);
        } else {
            crate::initlog!("vswitch: off (node.toml has no [vswitch])");
        }
    }

    /// Tries a failed bring-up again every [`RETRY_SECS`].
    pub fn tick(&mut self, now: u64) {
        self.tick_with(&super::net::interfaces(), &mut Kernel, now);
    }

    /// [`Vlan::tick`] over `links`.
    pub fn tick_with(&mut self, interfaces: &[String], links: &mut dyn Links, now: u64) {
        if self.config.is_none() || self.up {
            return;
        }
        let due = self
            .tried_at
            .is_none_or(|t| now.saturating_sub(t) >= RETRY_SECS.get());
        if due {
            self.bring_up(interfaces, links, now);
        }
    }

    /// `vswitch` in the status file (`/admin/status` `net.vswitch`).
    pub fn status(&self) -> VswitchStatus {
        let Some(cfg) = &self.config else {
            return VswitchStatus::default();
        };
        VswitchStatus {
            state: if self.up {
                VlanState::Up
            } else {
                VlanState::Failed
            },
            made_from: Some(cfg.clone()),
            iface: self.plan.as_ref().map(|p| p.name.clone()),
            uplink: self.plan.as_ref().map(|p| p.uplink.clone()),
            vlan_id: Some(cfg.vlan_id),
            address: Some(cfg.address.clone()),
            mtu: Some(cfg.mtu),
            error: self.error.clone(),
        }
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
            admin_token_set_at: None,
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
            map: Default::default(),
            meta: Default::default(),
            offsite: Default::default(),
            memory: Default::default(),
            log_level: Default::default(),
            native: None,
            logs: None,
        }
    }

    fn ifaces() -> Vec<String> {
        vec!["eth1".into(), "eth0".into()]
    }

    /// X-DELTA-NODE-INIT-1 (the sibling in the VLAN code): `Kernel::index`, which the VLAN's bring-up
    /// asks for the uplink's index, on the kernel's own loopback. The `ifindex` file of an interface is a
    /// sysfs text attribute, 4096 bytes long to `stat` and two bytes of text; the reader that refused a
    /// file over 32 bytes refused it, so a vSwitch could never be made on a real kernel. Without a
    /// sysfs the test says so and passes.
    #[test]
    fn x_delta_node_init_1_the_real_loopback_has_index_one() {
        if !std::path::Path::new("/sys/class/net/lo/ifindex").exists() {
            eprintln!("SKIPPED: no sysfs here");
            return;
        }
        assert_eq!(Kernel.index("lo"), Ok(1));
    }

    #[test]
    fn the_vlan_rides_on_the_named_interface_else_the_first_net_one_else_the_first_there_is() {
        let p = plan(&vs(Some("enp1s0")), Some(&node(&["eth0"])), &ifaces()).unwrap();
        assert_eq!((p.name.as_str(), p.uplink.as_str()), ("vlan4000", "enp1s0"));
        assert_eq!(
            (p.addr, p.prefix, p.mtu),
            ("10.42.0.13".parse().unwrap(), 24, 1400)
        );
        assert_eq!(
            plan(&vs(None), Some(&node(&["eth0"])), &ifaces())
                .unwrap()
                .uplink,
            "eth0"
        );
        assert_eq!(
            plan(&vs(None), Some(&node(&[])), &ifaces()).unwrap().uplink,
            "eth1"
        );
        assert!(plan(&vs(None), None, &[]).is_err(), "no interface at all");
        let mut bad = vs(None);
        bad.address = "203.0.113.5/24".into();
        assert!(
            plan(&bad, None, &ifaces()).is_err(),
            "not a private address"
        );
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
        assert_eq!(
            find(5),
            &2u32.to_ne_bytes(),
            "IFLA_LINK: the uplink's index"
        );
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
        /// The kernel's refusal while set.
        fail: Option<String>,
        /// The links that exist (a NEWLINK adds its name).
        links: Vec<String>,
        /// The message types sent, in order.
        sent: Vec<u16>,
        /// The links brought up and their addresses.
        up: Vec<(String, Ipv4Addr, u8)>,
        /// Why a look at a link fails while set (the stat of its sysfs entry).
        unlooked: Option<String>,
    }

    impl Links for Fake {
        fn index(&mut self, name: &str) -> Result<u32, String> {
            if name.starts_with("eth") {
                Ok(2)
            } else {
                Err(format!("{name}: no such interface"))
            }
        }
        fn exists(&mut self, name: &str) -> Result<bool, String> {
            if let Some(why) = &self.unlooked {
                return Err(why.clone());
            }
            Ok(self.links.iter().any(|l| l == name))
        }
        fn send(&mut self, msg: &[u8], _seq: u32) -> Result<(), String> {
            let typ = messages(msg)[0].0;
            self.sent.push(typ);
            if let Some(e) = &self.fail {
                return Err(e.clone());
            }
            if typ == 16 {
                let body = messages(msg)[0].3;
                let a = attrs(&body[16..]);
                let name = a.iter().find(|x| x.typ == 3).unwrap().payload;
                self.links
                    .push(String::from_utf8_lossy(&name[..name.len() - 1]).to_string());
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
        assert_eq!(v.status().state, VlanState::Failed);
        assert!(v
            .status()
            .error
            .unwrap_or_default()
            .contains("not supported"));
        v.tick_with(&ifaces(), &mut k, 10 + RETRY_SECS.get() - 1);
        assert_eq!(k.sent.len(), 1, "not before the retry interval");
        k.fail = None;
        v.tick_with(&ifaces(), &mut k, 10 + RETRY_SECS.get());
        assert!(v.up, "{:?}", v.error);
        assert_eq!(
            k.up,
            vec![("vlan4000".to_string(), "10.42.0.13".parse().unwrap(), 24)]
        );
        let st = v.status();
        assert_eq!(
            (st.state, st.iface.as_deref(), st.address.as_deref()),
            (VlanState::Up, Some("vlan4000"), Some("10.42.0.13/24"))
        );
        // a link left from before (a re-executed init) is taken as it is
        let mut again = Fake {
            links: vec!["vlan4000".into()],
            ..Fake::default()
        };
        let v2 = Vlan::boot_with(n.vswitch.as_ref(), Some(&n), &ifaces(), &mut again, 1);
        assert!(v2.up && again.sent.is_empty());
        // no [vswitch]: nothing at all
        let mut none = Fake::default();
        let off = Vlan::boot_with(None, Some(&n), &ifaces(), &mut none, 1);
        assert_eq!(off.status().state, VlanState::Off);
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
        assert_eq!(
            k.sent,
            vec![16, 17, 16],
            "made, the old one deleted, the new one made"
        );
        assert_eq!(v.status().vlan_id, Some(4001));
        v.reconfigure(None, Some(&n), &ifaces(), &mut k, 3);
        assert_eq!(k.sent.last(), Some(&17), "removed");
        assert_eq!(v.status().state, VlanState::Off);
    }

    /// X-ARCH30-3A-17 (vlan.rs, `Kernel::exists`; Linux-only like `init/`): the look at a link was `Path::exists`, which
    /// reads a stat that FAILS as "no such link". The bring-up then made it (RTM_NEWLINK with NLM_F_EXCL: for a link that
    /// was there, a refusal about a file that exists), and a reconfigure left the old link where it was without a word.
    /// Now a look that fails is the bring-up's error - nothing is sent for a link that was not looked at, and it is tried
    /// again at the retry - and a removal that cannot look sends no RTM_DELLINK. RED by reasoning: the old trait has no
    /// failure arm, a fake could only say "no", and the bring-up would have sent RTM_NEWLINK (`k.sent == [16]`).
    #[test]
    fn x_arch30_3a_17_a_link_that_cannot_be_looked_at_is_neither_made_again_nor_taken_as_gone() {
        let n = node(&["eth0"]);
        let mut k = Fake {
            unlooked: Some("/sys/class/net/vlan4000: Input/output error (os error 5)".into()),
            ..Fake::default()
        };
        let mut v = Vlan::boot_with(n.vswitch.as_ref(), Some(&n), &ifaces(), &mut k, 10);
        assert!(!v.up);
        assert!(
            k.sent.is_empty(),
            "a link that was not looked at was made: {:?}",
            k.sent
        );
        let said = v.status().error.unwrap_or_default();
        assert!(said.contains("Input/output error"), "{said}");
        assert_eq!(v.status().state, VlanState::Failed);
        // the look works at the retry: the link is made then
        k.unlooked = None;
        v.tick_with(&ifaces(), &mut k, 10 + RETRY_SECS.get());
        assert!(v.up, "{:?}", v.error);
        assert_eq!(k.sent, vec![16], "made once, at the retry");
        // a removal that cannot look at the old link sends no RTM_DELLINK (it is not known to be there), and the new
        // plan's own look fails too: not up, nothing sent
        let mut other = vs(None);
        other.vlan_id = 4001;
        other.address = "10.42.1.13/24".into();
        k.unlooked = Some("EIO".into());
        v.reconfigure(Some(&other), Some(&n), &ifaces(), &mut k, 5000);
        assert_eq!(
            k.sent,
            vec![16],
            "a link that was not looked at was deleted or made: {:?}",
            k.sent
        );
        assert_eq!(v.status().state, VlanState::Failed);
    }
}
