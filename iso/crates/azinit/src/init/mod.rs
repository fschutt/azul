//! `init`, PID 1 of the node image. It brings the machine up in this order:
//!
//! 1. The early mounts (`/proc`, `/sys`, `/dev`, `/run`, ...), the log ring and the kernel log.
//! 2. The hardware watchdog, before anything that can hang.
//! 3. node.toml, from fw_cfg, the ESP or a cloud's metadata service - looked for until it is found
//!    (`config_source`).
//! 4. The network (DHCP, or static addresses with on-link gateways), then the optional VLAN and
//!    firewall.
//! 5. logship, and the clock (SNTP, on a thread of its own).
//! 6. The main loop: the first look at the disks (a job of the disk worker, then the disk
//!    reconcilers go on), the firewall's retries, and s3d's start when `start` lets it - the disks
//!    looked at, the clock set and, in a release build, the firewall on - then s3d supervised, until
//!    a power button, a signal or a kexec request ends the run.
//!
//! The programs it starts hold none of init's rights: each has a user of its own, gets its part of node.toml
//! on standard input, and closes its locks before it reads the first byte from outside ([`children`],
//! [`supervisor`], [`locks`]). init does the few things that need root: it mounts, opens the sockets of the system's
//! ports, writes the ESP and loads a new kernel.
//!
//! init must never panic, because the kernel panics when PID 1 dies. So every step returns a
//! `Result` that is logged and then retried or skipped, and the lints below keep panic paths out of
//! the code. A panic that still happens re-executes init (`panic.rs`). With nothing to run, init
//! still reaps children and answers the power button.

#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing,
        clippy::unreachable,
        clippy::todo,
        clippy::unimplemented
    )
)]

pub mod beneath;
pub mod between_programs;
pub mod census;
pub mod children;
pub mod config;
pub mod config_source;
pub mod consoles;
pub mod data_disk;
pub mod disk_program;
pub mod disk_reconcile;
pub mod disks;
pub mod door;
pub mod firewall;
pub mod format;
pub mod health;
pub mod installer;
pub mod invitation;
pub mod jobs;
pub mod liveness;
pub mod locks;
pub mod log;
pub mod logship;
pub mod lookup;
pub mod net;
pub mod net_cards;
pub mod net_reader;
pub mod netx;
pub mod nl;
mod one_answer;
pub mod orders;
pub mod own_settings;
pub mod page;
pub mod panic;
pub mod parse;
pub mod power;
pub mod pstore;
pub mod reconcile;
pub mod ring;
pub mod screen;
pub use crate::util::scrub;
pub mod smartd;
pub mod sntp;
pub mod start;
pub mod status;
pub mod supervisor;
pub mod sys;
pub mod upgrade;
pub mod vlan;
mod watchdog;
pub mod worker;

use std::sync::mpsc;
use std::time::Duration;

use rustix::io::Errno;
use rustix::mount::MountFlags;

use azlin_proto::node_toml::NodeToml;

use self::jobs::{Jobs, Reply};
use self::power::Request;
use self::sys::Power;
use self::worker::worker;
use crate::{initlog, initwarn};

/// init's runtime directory on tmpfs. It stays root's; s3d gets its own subdirectories
/// ([`S3D_DIRS`]).
pub const RUN_DIR: &str = crate::contract::files::RUN_DIR;
/// init's copy of node.toml, which root alone reads. s3d and logship get their part of it at each start.
pub const NODE_TOML: &str = crate::contract::files::NODE_TOML;
/// logship's directory: what it shipped (`ring::SHIPPED_FILE`) and the block's addresses.
pub const LOGSHIP_DIR: &str = crate::contract::files::LOGSHIP_DIR;

/// The directories under `/run/azlin` that s3d writes, each its own (uid 1000, 0700). `/run/azlin`
/// itself stays root's (0755), so s3d cannot replace node.toml, the ESP mount points or the log
/// ring with a symlink. init reads what s3d leaves there only through `util::safe_fs`.
pub const S3D_DIRS: [&str; 5] = [
    crate::s3d::upgrade::NEXT_DIR,
    crate::s3d::disks::REQUEST_DIR,
    crate::s3d::admin::CONFIG_DIR,
    // The block's peers for the node firewall.
    firewall::PEERS_DIR,
    // The orders of the operator to the machine.
    crate::contract::orders::passed_on::FOLDER,
];

/// Makes `path` a directory owned by `uid` with `mode`. An existing one must be a real directory,
/// not a symlink.
pub fn make_dir(path: &str, uid: u32, mode: u32) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir_all(path)?;
    if !std::fs::symlink_metadata(path)?.is_dir() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("{path}: not a directory"),
        ));
    }
    sys::chown(path, uid, uid)?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
}

/// The directories whose content only init changes: s3d and logship read them, and a mount goes below
/// some of them.
const ROOTS_DIRS: [&str; 5] = [
    RUN_DIR,
    // the ring, which its writer may not have made yet
    crate::contract::files::LOG_RING,
    // s3d reads the disks' readings and cannot forge them
    crate::s3d::health::HEALTH_DIR,
    // the rings on the data disks, for logship
    crate::contract::files::DISK_RINGS,
    // the data disks and the metadata SSD: it is there before s3d names it in its locks, also when the
    // node has no disk yet
    disks::DATA_ROOT,
];

/// Makes the folders of [`ROOTS_DIRS`], [`S3D_DIRS`] and logship, each with its owner. A folder that
/// cannot be made is said: the program that names it in its locks does not start then.
pub fn prepare_run_dirs() {
    let roots = ROOTS_DIRS.map(|d| (d, 0, 0o755));
    let s3ds = S3D_DIRS.map(|d| (d, supervisor::S3D_UID, 0o700));
    let logships = [(LOGSHIP_DIR, supervisor::LOGSHIP_UID, 0o700)];
    for (d, uid, mode) in roots.into_iter().chain(s3ds).chain(logships) {
        if let Err(e) = make_dir(d, uid, mode) {
            initwarn!("{d}: {e}");
        }
    }
}

/// Writes `/run/azlin/node.toml`, init's copy, which each start of s3d and logship reads through init.
fn install_node_toml(text: &str) -> std::io::Result<()> {
    install_node_toml_as(NODE_TOML, text, ROOT)
}

/// Root's user and group.
const ROOT: (u32, u32) = (0, 0);

/// [`install_node_toml`] for the file `path`, which belongs to `owner` (user, group).
pub(crate) fn install_node_toml_as(
    path: &str,
    text: &str,
    owner: (u32, u32),
) -> std::io::Result<()> {
    crate::util::durable::DurableFile::secret(std::path::Path::new(path))
        .replace(text.as_bytes())?;
    keep_for_init(path, owner)
}

/// Makes the node.toml at `path` a file that `owner` alone reads (0400). It holds the seed of the node,
/// the token of the control database and the one of the log, and no other program needs all three. A
/// change goes through init ([`config::answer_node_toml_changes`]). The install at boot and the rewrite
/// for a change both end here (the image passes [`ROOT`]; a test passes its own user).
pub(crate) fn keep_for_init(path: &str, owner: (u32, u32)) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    sys::chown(path, owner.0, owner.1)?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o400))
}

/// One of the mounts init makes first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EarlyMount {
    /// mount(2)'s source: the file system's name, for these virtual ones.
    pub source: &'static str,
    /// Where it goes. [`mounts_to_do`] skips a target that has this file system already.
    pub target: &'static str,
    /// The file system type.
    pub fstype: &'static str,
    /// The `MS_*` mount flags.
    pub flags: MountFlags,
    /// File system options, like `mode=0755`.
    pub data: &'static str,
}

/// What init mounts first, in this order. A program starts from the image alone: what somebody writes
/// into `/run`, `/tmp` or `/dev/shm` does not start. The flags are joined with `union`, because `|` on
/// rustix's flag types is not available in a constant.
pub const EARLY_MOUNTS: [EarlyMount; 6] = [
    EarlyMount {
        source: "proc",
        target: "/proc",
        fstype: "proc",
        flags: MountFlags::NOSUID
            .union(MountFlags::NOEXEC)
            .union(MountFlags::NODEV),
        data: "",
    },
    EarlyMount {
        source: "sysfs",
        target: "/sys",
        fstype: "sysfs",
        flags: MountFlags::NOSUID
            .union(MountFlags::NOEXEC)
            .union(MountFlags::NODEV),
        data: "",
    },
    EarlyMount {
        source: "devtmpfs",
        target: "/dev",
        fstype: "devtmpfs",
        flags: MountFlags::NOSUID,
        data: "mode=0755",
    },
    EarlyMount {
        source: "tmpfs",
        target: "/run",
        fstype: "tmpfs",
        flags: MountFlags::NOSUID
            .union(MountFlags::NOEXEC)
            .union(MountFlags::NODEV),
        data: "mode=0755",
    },
    EarlyMount {
        source: "tmpfs",
        target: "/tmp",
        fstype: "tmpfs",
        flags: MountFlags::NOSUID
            .union(MountFlags::NOEXEC)
            .union(MountFlags::NODEV),
        data: "mode=1777",
    },
    EarlyMount {
        source: "tmpfs",
        target: "/dev/shm",
        fstype: "tmpfs",
        flags: MountFlags::NOSUID
            .union(MountFlags::NOEXEC)
            .union(MountFlags::NODEV),
        data: "mode=1777",
    },
];

/// The early mounts still to make, given `/proc/self/mounts` (None: not readable, because /proc
/// is not mounted yet). A second run of init (after a panic, or `azinit init` by hand) must not
/// mount a new tmpfs over `/run`, which would hide node.toml, s3d's directories and the log ring.
pub fn mounts_to_do(mounts: Option<&str>) -> Vec<EarlyMount> {
    EARLY_MOUNTS
        .iter()
        .filter(|m| !mounts.is_some_and(|t| parse::mounts_lists(t, m.target, Some(m.fstype))))
        .copied()
        .collect()
}

/// Re-executions of init in one boot before a panic is left to reboot the node.
pub const MAX_RUNS: u32 = 3;

/// The arguments init re-executes itself with after a panic in run `run`. None when the runs of
/// this boot are used up; then the abort panics the kernel, which reboots the node.
pub fn next_run_argv(exe: &str, run: u32) -> Option<Vec<String>> {
    let next = run.checked_add(1)?;
    (next <= MAX_RUNS).then(|| vec![exe.to_string(), format!("--run={next}")])
}

/// Makes the early mounts that are not there yet. Returns what went wrong, for the log, which can
/// start only once `/dev` is mounted.
fn early_mounts() -> Vec<String> {
    let mut problems = Vec::new();
    let mounted = std::fs::read_to_string("/proc/self/mounts").ok();
    for m in mounts_to_do(mounted.as_deref()) {
        if let Err(e) = std::fs::create_dir_all(m.target) {
            problems.push(format!("{}: {e}", m.target));
        }
        if let Err(e) = sys::mount(m.source, m.target, m.fstype, m.flags, m.data) {
            problems.push(format!("mount {} at {}: {e}", m.fstype, m.target));
        }
    }
    problems
}

/// The kernel settings init makes at boot. The memory ones scale with the RAM: see
/// `s3d::memory::kernel::vm_settings`.
pub const SYSCTLS: [(&str, &str); 25] = [
    // fq and BBR, with large socket buffers, for fast transfers over long distances.
    ("net.core.default_qdisc", "fq"),
    ("net.ipv4.tcp_congestion_control", "bbr"),
    ("net.core.rmem_max", "16777216"),
    ("net.core.wmem_max", "16777216"),
    ("net.ipv4.tcp_rmem", "4096 262144 16777216"),
    ("net.ipv4.tcp_wmem", "4096 262144 16777216"),
    ("net.ipv4.tcp_notsent_lowat", "131072"),
    // s3d opens 443 and 80 as an ordinary user: with the capability for it, it could do more than that.
    // Ports below 80 stay root's, and its locks name the ports it opens (`locks`).
    ("net.ipv4.ip_unprivileged_port_start", "80"),
    // Reboot 10 s after a kernel panic.
    ("kernel.panic", "10"),
    // An oops leaves a half-dead kernel serving. Panic and reboot instead; a new release that
    // was not promoted yet then falls back to the old one.
    ("kernel.panic_on_oops", "1"),
    // Without this the kernel rate-limits writes to /dev/kmsg and would cut init's burst of boot
    // lines.
    ("kernel.printk_devkmsg", "on"),
    // The console shows levels 0-4 (emergency to warning). init's own kmsg lines use 5 and 6, so
    // the kernel does not print them on the console a second time. The ring keeps everything.
    ("kernel.printk", "5 4 1 7"),
    ("fs.file-max", "1048576"),
    // Root never follows a symlink or a hard link that s3d planted in its own directories.
    ("fs.protected_symlinks", "1"),
    ("fs.protected_hardlinks", "1"),
    // The S3 port is open to everyone by design: a flood of half-open connections must not fill
    // the SYN queue and turn real clients away (kernel/common.config CONFIG_SYN_COOKIES).
    ("net.ipv4.tcp_syncookies", "1"),
    // A node is a host, not a router: a redirect or a router advertisement from the wire
    // (on-path or the same L2 segment) does not re-route it. Loose reverse-path filtering: strict
    // would break the asymmetric routing over the vSwitch's VLAN. `default` reaches the interfaces
    // made later (the VLAN link), and for IPv4 the ones that exist too (a copy the kernel makes while
    // an interface's own value was never written). The IPv6 `all` keys are read by neither setting
    // in the kernels we know (their code reads the interface's own value): they are written in case
    // a kernel does read them, and what the interfaces that exist must show is written to each of
    // them and read back ([`per_interface_settings`], [`readback_per_interface`]). The rp_filter keys
    // are written after the network is configured ([`SYSCTLS_AFTER_NETWORK`]).
    ("net.ipv4.conf.all.accept_redirects", "0"),
    ("net.ipv4.conf.default.accept_redirects", "0"),
    ("net.ipv6.conf.all.accept_redirects", "0"),
    ("net.ipv6.conf.default.accept_redirects", "0"),
    ("net.ipv4.conf.all.send_redirects", "0"),
    ("net.ipv4.conf.all.rp_filter", "2"),
    ("net.ipv4.conf.default.rp_filter", "2"),
    ("net.ipv6.conf.all.accept_ra", "0"),
    ("net.ipv6.conf.default.accept_ra", "0"),
];

/// The keys of [`SYSCTLS`] init writes AFTER the network is configured, not at the start
/// (REVIEW28 X-DELTA-NODE-DATA-6): with `rp_filter` set, the kernel calls a packet whose source it
/// has no route to a martian, and a DHCP client with no address and no route has none to the
/// server. init's client receives on a plain UDP socket (an AF_PACKET client would not see the
/// check), so the offer was dropped and every node that takes its address from DHCP - virtual
/// servers, the kernel boot test - stayed without one. With the lease applied the route to the
/// server is there and the filter holds. `default` is for the interfaces made later (the VLAN link).
pub const SYSCTLS_AFTER_NETWORK: [&str; 2] = [
    "net.ipv4.conf.all.rp_filter",
    "net.ipv4.conf.default.rp_filter",
];

/// [`SYSCTLS`] by when they are written: (at the start, after the network is configured).
pub fn sysctl_phases() -> (
    Vec<(&'static str, &'static str)>,
    Vec<(&'static str, &'static str)>,
) {
    SYSCTLS
        .iter()
        .copied()
        .partition(|(k, _)| !SYSCTLS_AFTER_NETWORK.contains(k))
}

/// One write the interfaces that exist get ([`per_interface_settings`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IfaceWrite {
    /// `net.<family>.conf.<iface>.<key> = <value>`.
    Set {
        family: &'static str,
        iface: String,
        key: &'static str,
        value: &'static str,
    },
    /// IPv6 off and on again on a link: what it learned from advertisements is dropped
    /// ([`flush_ipv6`]).
    Flush { iface: String },
}

/// What init writes to the interfaces that exist: `ifaces` are those that exist now, `static_v6` the
/// ones node.toml gives an IPv6 address, `up` those of them whose link is up already.
/// - No redirects on any, IPv4 and IPv6. `default` does not reach a NIC whose driver is built in (it
///   registered before PID 1: for IPv6 never, for IPv4 only by a copy the kernel makes while the
///   interface's own value was never written), and `all` is read by neither IPv6 setting in the
///   kernels we know. Each interface gets its own, whichever way a kernel does it, and the values
///   are read back ([`readback_per_interface`]).
/// - No router advertisements on `static_v6` (the others keep them - a virtual server's IPv6 is the
///   advertisement alone). A link that is up has heard some already, and switching them off flushes
///   nothing (from the kernel's code, not run): on those, what an advertisement taught the interface
///   is dropped too ([`IfaceWrite::Flush`]), so a router heard in the seconds before the switch
///   cannot keep a default route for the lifetime it announced (up to 18 hours).
pub fn per_interface_settings(
    ifaces: &[String],
    static_v6: &[String],
    up: &[String],
) -> Vec<IfaceWrite> {
    let set = |family, iface: &String, key, value| IfaceWrite::Set {
        family,
        iface: iface.clone(),
        key,
        value,
    };
    let mut out = Vec::new();
    for i in ifaces {
        out.push(set("ipv4", i, "accept_redirects", "0"));
        out.push(set("ipv6", i, "accept_redirects", "0"));
    }
    for i in static_v6 {
        out.push(set("ipv6", i, "accept_ra", "0"));
        if up.contains(i) {
            out.push(IfaceWrite::Flush { iface: i.clone() });
        }
    }
    out
}

/// The kernel's settings of one interface: the real ones ([`ProcSys`]), a recorder in the tests.
trait IfaceSysctl {
    /// The first line of `net/<family>/conf/<iface>/<key>`.
    fn read(&mut self, family: &str, iface: &str, key: &str) -> std::io::Result<String>;
    /// Writes `value` to it.
    fn write(&mut self, family: &str, iface: &str, key: &str, value: &str) -> std::io::Result<()>;
}

/// `/proc/sys`, or a copy of its tree under `root`.
struct ProcSys<'a>(&'a std::path::Path);

impl IfaceSysctl for ProcSys<'_> {
    fn read(&mut self, family: &str, iface: &str, key: &str) -> std::io::Result<String> {
        sys::sysctl_iface_get_at(self.0, family, iface, key)
    }
    fn write(&mut self, family: &str, iface: &str, key: &str, value: &str) -> std::io::Result<()> {
        sys::sysctl_iface_at(self.0, family, iface, key, value)
    }
}

/// The real `/proc/sys`.
fn proc_sys() -> ProcSys<'static> {
    ProcSys(std::path::Path::new("/proc/sys"))
}

/// Writes the settings of [`per_interface_settings`].
fn apply_per_interface(plan: &[IfaceWrite]) {
    apply_per_interface_to(&mut proc_sys(), plan);
}

/// [`apply_per_interface`] on `kernel`.
fn apply_per_interface_to(kernel: &mut dyn IfaceSysctl, plan: &[IfaceWrite]) {
    for w in plan {
        match w {
            IfaceWrite::Set {
                family,
                iface,
                key,
                value,
            } => {
                if let Err(e) = kernel.write(family, iface, key, value) {
                    initwarn!("sysctl net.{family}.conf.{iface}.{key}: {e}");
                }
            }
            IfaceWrite::Flush { iface } => flush_ipv6(kernel, iface),
        }
    }
}

/// Drops what the IPv6 stack of `iface` learned: IPv6 off and on again clears the interface's
/// addresses, routes and neighbours (its link-local address comes back). An interface that has IPv6
/// off stays off: the flush restores nothing it did not find.
fn flush_ipv6(kernel: &mut dyn IfaceSysctl, iface: &str) {
    match kernel.read("ipv6", iface, "disable_ipv6") {
        Ok(on) if on.trim() == "0" => {
            for value in ["1", "0"] {
                if let Err(e) = kernel.write("ipv6", iface, "disable_ipv6", value) {
                    initwarn!("sysctl net.ipv6.conf.{iface}.disable_ipv6: {e}");
                    return;
                }
            }
        }
        Ok(_) => {}
        Err(e) => initwarn!("sysctl net.ipv6.conf.{iface}.disable_ipv6: {e}"),
    }
}

/// The lines for the settings of `plan` that `kernel` shows as something else, or does not show:
/// each is a warning that starts with `sysctl `, which the kernel boot test fails on
/// (`testing::kernel::sysctl_warnings`). A write the kernel accepted can still have reached nothing.
fn readback(kernel: &mut dyn IfaceSysctl, plan: &[IfaceWrite]) -> Vec<String> {
    let mut out = Vec::new();
    for w in plan {
        let IfaceWrite::Set {
            family,
            iface,
            key,
            value,
        } = w
        else {
            continue;
        };
        match kernel.read(family, iface, key) {
            Ok(got) if got.trim() == *value => {}
            Ok(got) => out.push(format!(
                "sysctl read-back net.{family}.conf.{iface}.{key}: reads {:?}, was set to {value:?}",
                got.trim()
            )),
            Err(e) => out.push(format!(
                "sysctl read-back net.{family}.conf.{iface}.{key}: does not read ({e})"
            )),
        }
    }
    out
}

/// Reads back the per-interface settings of the interfaces that exist now, and warns of each that is
/// not as set (X-DELTA-NODE-INIT-23: nothing noticed a write that reached nothing).
fn readback_per_interface(static_v6: &[String]) {
    let plan = per_interface_settings(&net::interfaces(), static_v6, &[]);
    for line in readback(&mut proc_sys(), &plan) {
        initwarn!("{line}");
    }
}

/// The settings that need the network: [`SYSCTLS_AFTER_NETWORK`].
fn sysctls_after_network() {
    for (k, v) in sysctl_phases().1 {
        if let Err(e) = sys::sysctl(k, v) {
            initwarn!("sysctl {k}: {e}");
        }
    }
}

fn sysctls() {
    for (k, v) in sysctl_phases().0 {
        if let Err(e) = sys::sysctl(k, v) {
            initwarn!("sysctl {k}: {e}");
        }
    }
    // the interfaces that exist now: redirects off on each (`default` does not reach a NIC whose
    // driver is built in, for IPv6, and `all` is read by no IPv6 setting)
    apply_per_interface(&per_interface_settings(&net::interfaces(), &[], &[]));
    // the free-page floor, reclaim, the inode caches and writeback, scaled to the RAM
    match crate::s3d::memory::budget::mem_total() {
        Ok(total) => {
            for (k, v) in crate::s3d::memory::kernel::vm_settings(total.get()) {
                if let Err(e) = sys::sysctl(k, &v) {
                    initwarn!("sysctl {k}: {e}");
                }
            }
        }
        Err(e) => initwarn!(
            "the memory of this machine is not known, so the kernel keeps its own settings: {e}"
        ),
    }
    // a kernel built without transparent huge pages has no file to set
    set_thp(
        crate::s3d::memory::kernel::THP_ENABLED,
        crate::s3d::memory::kernel::THP_POLICY,
    );
    // The kernel's orderly power-off (thermal, hardware protection) asks init (power.rs). Otherwise
    // it would run a /sbin/poweroff the image does not have, and then cut the power unsynced.
    let exe = std::env::current_exe()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|_| "/init".into());
    if let Err(e) = sys::sysctl(
        "kernel.poweroff_cmd",
        &format!("{exe} {}", crate::contract::roles::POWEROFF),
    ) {
        initwarn!("sysctl kernel.poweroff_cmd: {e}");
    }
}

/// The transparent-huge-pages `policy` into the knob at `path`. A kernel built without them has no knob (NotFound: nothing
/// to set); a knob that cannot be looked at (the stat fails) is said and left as it is: it was read as "has none" and the
/// tuning skipped without a word (X-ARCH30-3A-17).
fn set_thp(path: &str, policy: &str) {
    match crate::util::present::present(std::path::Path::new(path)) {
        Ok(true) => {
            if let Err(e) = sys::write_file(path, policy) {
                initwarn!("{path}: {e}");
            }
        }
        Ok(false) => {}
        Err(e) => initwarn!(
            "{path}: cannot be looked at ({e}): the huge-pages policy {policy} is not set"
        ),
    }
}

/// Where node.toml came from and what came with it.
struct Config {
    /// node.toml, parsed. None when it does not parse; then s3d is not started.
    node: Option<NodeToml>,
    /// The text as it came, even when it does not parse: logship reads what it can of it.
    text: String,
    /// The network is configured already, because the metadata service needed it.
    net_done: bool,
    /// Where node.toml came from. It decides whether s3d's node.toml changes can be stored.
    source: Option<config::Source>,
    /// The DHCP leases the metadata path took, so they renew too.
    leases: Vec<(String, net::Lease)>,
    /// The DNS resolvers the metadata path's leases gave.
    resolvers: Vec<String>,
}

/// The boot's `Config` of node.toml as `config_source` found it: parsed when it parses.
fn config_of(found: config_source::Found) -> Config {
    let what = match found.source {
        config::Source::Metadata => "metadata",
        config::Source::FwCfg | config::Source::Esp => "local",
    };
    initlog!("node.toml from {:?}", found.source);
    let node = match NodeToml::parse(&found.text) {
        Ok(n) => Some(n),
        Err(e) => {
            initwarn!("node.toml ({what}): {e}");
            None
        }
    };
    let (net_done, leases, resolvers) = match found.net {
        Some(up) => (true, up.leases, up.resolvers),
        None => (false, Vec::new(), Vec::new()),
    };
    Config {
        node,
        text: found.text,
        net_done,
        source: Some(found.source),
        leases,
        resolvers,
    }
}

/// Lets `delay` pass while init answers what comes in: a power request ends the wait (`Err`), an
/// exited child is reaped. Feeds the watchdog.
fn idle_for(rx: &mpsc::Receiver<Request>, delay: Duration) -> Result<(), Power> {
    let end = std::time::Instant::now() + delay;
    loop {
        watchdog::alive();
        let left = end.saturating_duration_since(std::time::Instant::now());
        if left.is_zero() {
            return Ok(());
        }
        match rx.recv_timeout(left.min(Duration::from_secs(1))) {
            Ok(Request::Power(p)) => return Err(p),
            // no s3d yet, so nothing to kill
            Ok(Request::KillHung) | Err(mpsc::RecvTimeoutError::Timeout) => {}
            // an orphan the kernel gave init; nothing of ours runs yet
            Ok(Request::Child) => {
                sys::reap();
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => return Err(Power::Off),
        }
    }
}

/// Waits for node.toml (REVIEW28 B7-5): the sources - the disks, and the metadata service once the
/// network is up - are looked at again and again by `config_source`'s reconciler at the boot's pace,
/// for an hour ([`crate::contract::exit::CONFIG_WAIT_DEADLINE`]). A medium that enumerates late, an ESP
/// whose mount failed once, or a second volume that holds the file no longer ends in a node that idles
/// until an operator comes - and neither does one that finds nothing: it says that it waits, with its
/// boot phase and a warning every ten minutes, and gives the boot up with a reboot an hour in
/// (X-NODE-INIT-AWAIT-1: it waited for ever, and its boot status said "kernel"). Meanwhile init answers
/// the power button and reaps. `Err`: a shutdown was asked for first, or the wait's end (a reboot).
fn await_config(rx: &mpsc::Receiver<Request>) -> Result<Config, Power> {
    await_config_from(rx, config_source::RealSources, reconcile::PACE)
}

/// [`await_config`] over `sources`, at `pace`.
fn await_config_from(
    rx: &mpsc::Receiver<Request>,
    sources: impl config_source::Sources,
    pace: reconcile::Pace,
) -> Result<Config, Power> {
    use crate::contract::exit::{ConfigStep, ConfigWait};
    let mut source = config_source::ConfigSource::new(sources);
    let mut waiting = ConfigWait::begin(azlin_proto::units::Secs::new(liveness::mono()));
    loop {
        reconcile::until_settled(&mut source, &mut (), pace, |delay| {
            // the decision is `contract::exit::ConfigWait`'s (tested on the host); this acts on it
            let step = waiting.at(azlin_proto::units::Secs::new(liveness::mono()));
            if let Some(words) = step.words() {
                initwarn!("{words}");
            }
            match step {
                ConfigStep::Wait => {}
                ConfigStep::Say { .. } => status::set_phase(status::CONFIG),
                ConfigStep::GiveUp { .. } => return Err(Power::Reboot),
            }
            idle_for(rx, delay)
        })?;
        if let Some(found) = source.take() {
            return Ok(config_of(found));
        }
    }
}

/// How long the boot waits for the disk worker to mount the disks (the worker goes on after that).
/// A pass of twelve data disks can take longer (a mount may take 120 s, one after another), and a
/// disk that mounts after s3d started is opened by s3d's look every 30 seconds
/// (`s3d::disks::adopt_loop`, X-DELTA-NODE-INIT-24): its placed disk counts out only if it is still
/// not mounted ten minutes after s3d started. The metadata SSD is mounted first, so it is there when
/// s3d starts.
const BOOT_DISKS_LIMIT: Duration = Duration::from_secs(600);

/// Follows the kernel's table of mounts: the data disks mounted now are the ones s3d is started
/// with, whichever job of the disk worker mounted them (and a job that finished after the boot
/// stopped waiting for it). `known` is what s3d has been given.
fn follow_mounts(known: &mut Vec<String>, s3d: Option<&mut supervisor::Supervisor>) {
    let Some(now) = disks::mounted_data_dirs() else {
        return;
    };
    if now != *known {
        initlog!("data disks mounted: {} (were {})", now.len(), known.len());
        *known = now;
        if let Some(s) = s3d {
            s.set_data_dirs(known);
        }
    }
}

/// The kernel's boot id (`/proc/sys/kernel/random/boot_id`), with `.<run>` after init re-executed
/// itself: the key of this run's lines in the ring and in Turso.
fn boot_key(run: u32) -> String {
    let id = std::fs::read_to_string("/proc/sys/kernel/random/boot_id")
        .map(|s| s.trim().to_string())
        .ok()
        .filter(|s| {
            !s.is_empty() && s.len() <= 64 && s.chars().all(|c| c.is_ascii_hexdigit() || c == '-')
        })
        .unwrap_or_else(|| format!("t{}", crate::util::now()));
    if run == 0 {
        id
    } else {
        format!("{id}.{run}")
    }
}

/// Whether the node has an address of its own: a lease, or a static address in node.toml.
fn has_address(node: Option<&NodeToml>, leases: &[(String, net::Lease)]) -> bool {
    !leases.is_empty() || node.is_some_and(|n| n.net.iter().any(|net| !net.addr.is_empty()))
}

/// The node's own addresses (node.toml's, its gateways and resolvers, the leases'): the log
/// scrubber keeps them.
fn own_addresses(
    node: Option<&NodeToml>,
    leases: &[(String, net::Lease)],
    resolvers: &[String],
) -> Vec<std::net::IpAddr> {
    use std::net::IpAddr;
    let mut v: Vec<IpAddr> = Vec::new();
    if let Some(n) = node {
        for net in &n.net {
            for a in &net.addr {
                if let Ok(ip) = a.split('/').next().unwrap_or("").parse() {
                    v.push(ip);
                }
            }
            for g in [&net.gateway4, &net.gateway6].into_iter().flatten() {
                if let Ok(ip) = g.parse() {
                    v.push(ip);
                }
            }
        }
        v.extend(n.dns.iter().filter_map(|d| d.parse::<IpAddr>().ok()));
    }
    for (_, l) in leases {
        v.push(IpAddr::V4(l.addr));
        v.extend(l.router.map(IpAddr::V4));
        v.extend(l.server.map(IpAddr::V4));
        v.extend(l.dns.iter().map(|d| IpAddr::V4(*d)));
    }
    v.extend(resolvers.iter().filter_map(|r| r.parse::<IpAddr>().ok()));
    v
}

/// The boot's first look at the disks is done (or given up): the phase moves on, and the data disks'
/// SMART is read for s3d (which may not talk to a disk's firmware).
fn disks_are_ready() {
    status::set_phase(status::DISKS);
    smartd::start();
}

/// Starts s3d: supervised from now on, with its liveness judge and its health probe. The main loop
/// calls it when [`start::may_start_s3d`] says so.
fn start_s3d(
    children: &mut children::Children,
    n: &NodeToml,
    data_dirs: &[String],
    tx: &mpsc::Sender<Request>,
    hold_wd: &std::sync::Arc<std::sync::atomic::AtomicBool>,
) {
    let started = children.start_store(data_dirs).started.clone();
    // s3d's admin port speaks TLS with the node's identity key: the one probe loop pins it
    let probe = health::Probe::of(n);
    // A hung s3d is killed; one stuck in the kernel resets the machine. The judge reads what
    // the probe loop saw, so "serving" and "hung" are one answer (X-AR4-1).
    liveness::thread(started, tx.clone(), hold_wd.clone());
    status::set_phase(status::S3D_STARTED);
    health::start(probe);
}

/// PID 1's entry point. `--run=<n>` in `args` means init re-executed itself after a panic.
pub fn main(args: &[String]) {
    let run = args
        .iter()
        .find_map(|a| a.strip_prefix("--run="))
        .and_then(|n| n.parse::<u32>().ok())
        .unwrap_or(0);
    let mount_problems = early_mounts();
    log::open();
    let boot = boot_key(run);
    panic::install(run);
    status::init(&boot, crate::s3d::upgrade::cmdline_value("azlin.slot"));
    // what this server is and what it waits for, on its screen from here on
    screen::start(run);
    // Start the log ring, and copy the kernel's lines into it, before anything else can go wrong.
    ring::start(boot.clone());
    log::start_kmsg_reader();
    initlog!(
        "azlin init {} starting (pid {}, boot {boot})",
        azlin_proto::version(),
        std::process::id()
    );
    for p in &mount_problems {
        initwarn!("{p}");
    }
    // R05: PID 1 raises the open-file limit, the hard one too, before s3d and logship start:
    // they inherit it (s3d's shard store and S3 connections ran out at the kernel's 1024)
    match crate::util::raise_nofile(crate::util::NOFILE) {
        Ok(n) => initlog!("open files: up to {n} for init and its children"),
        Err(e) => initwarn!("{e}"),
    }
    // An earlier run of this boot may have left its panic in the tmpfs ring.
    ring::report_panics(std::path::Path::new(ring::TMP_ROOT));
    // The kernel's own crash before this boot, from the firmware's store (M42).
    pstore::harvest();
    // The watchdog starts before anything that can hang: config, DHCP, the metadata service,
    // SNTP, the disks. The liveness probe sets `hold_wd` when a killed s3d does not go away, and
    // then the machine resets.
    let hold_wd = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let wd = watchdog::start(hold_wd.clone());
    if let Err(e) = sys::set_hostname("azlin") {
        initwarn!("hostname: {e}");
    }
    sysctls();
    prepare_run_dirs();

    let (tx, rx) = mpsc::channel::<Request>();
    power::install_signals(tx.clone());
    power::watch_power_button(tx.clone());

    // a server that was started from the ISO is no node: it takes the orders that set it up, or starts its disk
    if installer::started_from() == installer::StartedFrom::Iso {
        let power = installer::run(&rx);
        shutdown(power, children::Children::new(NODE_TOML), &[], wd);
    }

    let cfg = match await_config(&rx) {
        Ok(cfg) => cfg,
        // asked to go down while there was no node.toml: nothing runs but init
        Err(power) => shutdown(power, children::Children::new(NODE_TOML), &[], wd),
    };
    let node = cfg.node.as_ref();
    match node {
        Some(n) => status::set_node(n.node_id),
        None => status::settings_unreadable(),
    }
    let (dns, ntp) = node
        .map(|n| (n.dns.clone(), n.ntp.clone()))
        .unwrap_or_default();
    let addressed;
    // the interfaces node.toml gives an IPv6 address: none when the metadata path configured the
    // network (its node.toml's `[[net]]` is not applied then)
    let static_v6 = if cfg.net_done {
        Vec::new()
    } else {
        net::static_ipv6_interfaces(node.map(|n| n.net.as_slice()).unwrap_or(&[]))
    };
    let addresses = if !cfg.net_done {
        // an interface node.toml gives an IPv6 address takes it from there: router advertisements
        // are switched off on it BEFORE its link comes up (an advertisement heard first would stay);
        // when the link is up already - a look for node.toml that went on to the network path
        // brought every link up - what it heard is dropped too (X-DELTA-NODE-INIT-23)
        let up: Vec<String> = static_v6
            .iter()
            .filter(|i| !net::link_known_down(i))
            .cloned()
            .collect();
        apply_per_interface(&per_interface_settings(&[], &static_v6, &up));
        let net::Configured {
            resolvers,
            leases,
            wanting,
        } = net::configure(node.map(|n| n.net.as_slice()).unwrap_or(&[]), &dns);
        let addresses = own_addresses(node, &leases, &resolvers);
        addressed = has_address(node, &leases);
        // an interface that got no lease asks again (and the settings that need an address wait for
        // the first one it gets)
        net::renewal_thread(leases, wanting, dns.clone(), sysctls_after_network);
        addresses
    } else {
        if !dns.is_empty() {
            // The metadata path wrote the lease's resolvers; node.toml's come first.
            net::write_resolv_conf(&dns);
        }
        // The metadata path's leases must renew too.
        addressed = has_address(node, &cfg.leases);
        net::renewal_thread(
            cfg.leases.clone(),
            Vec::new(),
            dns.clone(),
            sysctls_after_network,
        );
        own_addresses(node, &cfg.leases, &cfg.resolvers)
    };
    log::keep_addresses(&addresses);
    status::set_phase(status::NET);
    // what the per-interface writes were meant to reach, read back from the interfaces
    readback_per_interface(&static_v6);
    // the network is configured (the lease applied): the reverse-path filter can hold now - once the
    // node has an address. With none (a DHCP server that was not ready) the filter would call the
    // offer of the retry a martian, as it did the first one; the retry thread writes it after the
    // first lease it gets (X-DELTA-NODE-INIT-22).
    if addressed {
        sysctls_after_network();
    }
    if let Some(name) = node.map(|n| format!("n{}", n.node_id)) {
        if let Err(e) = sys::set_hostname(&name) {
            initwarn!("hostname {name}: {e}");
        }
    }
    // The vSwitch VLAN and the node firewall come before anything listens. Both are opt-in in
    // node.toml, and neither ever stops the boot: a failure is logged and tried again.
    let mut extras = netx::NetExtras::boot(node);

    // init's copy of node.toml, even of one that does not parse: logship's part is read all the same.
    let have_text = !cfg.text.trim().is_empty();
    if have_text {
        if let Err(e) = install_node_toml(&cfg.text) {
            initwarn!("{NODE_TOML}: {e}: s3d and logship cannot get their settings");
        }
    }
    if node.is_some_and(|n| n.logs.is_none()) {
        initwarn!("logs-share-the-token: node.toml has no [logs]: logship holds the token of the control database, and whoever takes logship over can do what the node can do there");
    }
    // logship starts before SNTP and the disks, so the logs ship as soon as the network and the
    // token allow.
    let mut children = children::Children::new(NODE_TOML);
    if have_text {
        children.start_logs();
    }

    // node.toml's `ntp`, else the defaults; `["off"]`: none (a VM keeps its host's clock), in a
    // dev build only
    let (ntp, off_ignored) = time_servers(&ntp);
    if off_ignored {
        initwarn!("sntp: node.toml ntp = [\"off\"] is for a local VM: a release build keeps time");
    }
    // the clock is set on a thread of its own: the disks, the firewall's retries and the rest of
    // the boot do not wait for it (REVIEW28 X-AR4-30); s3d does, below
    let sntp_began = std::time::Instant::now();
    if ntp.is_empty() {
        initlog!("sntp: off (node.toml); keeping the hardware clock");
        status::set_clock_ok();
    } else {
        sntp::start(ntp.clone(), node.map(|n| n.node_id));
    }
    status::set_phase(status::TIME);

    // the disks: the first pass of the disk reconcilers is the old boot (data disks, metadata SSD,
    // blank disks, log ring), a job of the disk worker that the main loop below starts at its
    // first pass and looks for like any other: this thread opens no disk path itself (REVIEW28
    // B7-16, X-AR4-26), and a disk that hangs stalls the disk work and nothing else. s3d waits for
    // it ([`start`]) so it starts with the data disks that are there.
    let formats = format::Formats::default();
    let disk_recs = disk_reconcile::DiskReconcilers::new(
        supervisor::S3D_UID,
        node.is_some_and(|n| n.meta.dir.is_some()),
    );
    let mut orders = orders::Orders::at_the_start(std::time::Instant::now());
    let disks_began = std::time::Instant::now();
    let mut disks_ready = false;
    let mut data_dirs: Vec<String> = Vec::new();

    // s3d starts in the main loop, when its gate opens (`start`): the loop reaps, restarts logship,
    // retries the firewall and answers the power button while s3d waits for the clock or the
    // firewall, instead of the boot standing still for them (REVIEW28 X-AR4-30, B7-8)
    let mut gate_said = reconcile::Once::default();
    if node.is_none() {
        initlog!("ready: s3d not started (no node.toml that parses)");
    }

    // The release keys a hand-over must be signed with: the image's, plus node.toml's `[dev]` keys
    // in a dev build only. s3d uses the same rule.
    let release_keys = crate::s3d::upgrade::trusted_release_keys(
        node.map(|n| n.dev.release_pubkeys.as_slice())
            .unwrap_or(&[]),
    );
    // The main loop: reap children, restart them, and act on shutdown requests. What is to be done
    // on a disk is a job of the disk worker (`jobs`), one at a time: the loop starts it and looks
    // for its answer at the next pass, so a disk that hangs stalls the disk work and nothing else.
    let mut allow_read: Option<std::time::Instant> = None;
    // the upgrade's bookkeeping (due at the first pass, whatever s3d is doing), the release this boot
    // runs while it is pending its promotion (what the bookkeeping found), and when the rollback was
    // last asked for (X-DELTA-NODE2-2, X-DELTA-NODE2-3)
    let mut upgrade = crate::contract::exit::Upgrade::new();
    let mut jobs = Jobs::new(worker());
    let power = 'main: loop {
        watchdog::alive();
        // The block's node addresses logship found: the scrubber keeps them (read every minute).
        if allow_read.is_none_or(|t| t.elapsed() >= Duration::from_secs(60)) {
            allow_read = Some(std::time::Instant::now());
            log::keep_allow_file(
                &std::path::Path::new(LOGSHIP_DIR).join(self::logship::ALLOW_FILE),
            );
        }
        let now = std::time::Instant::now();
        let timeout = children
            .all()
            .filter_map(supervisor::Supervisor::next_due)
            // a pass of the disk reconcilers is only waited for when the worker could take it
            .chain(if jobs.idle() {
                disk_recs.next_due()
            } else {
                None
            })
            .min()
            .map(|t| t.saturating_duration_since(now))
            .unwrap_or(Duration::from_secs(5))
            .min(Duration::from_secs(5));
        // a job of the disk worker is looked for twice a second, the idle loop every 5 s
        let timeout = if jobs.idle() {
            timeout
        } else {
            timeout.min(Duration::from_millis(500))
        };
        // a child closes its locks within milliseconds, and serves when init has looked at it
        let timeout = if children.all().any(supervisor::Supervisor::is_locking) {
            Duration::ZERO
        } else {
            timeout
        };
        // the gate of s3d's start is asked four times a second
        let timeout = if children.store().is_none() && node.is_some() {
            timeout.min(Duration::from_millis(250))
        } else {
            timeout
        };
        match rx.recv_timeout(timeout.max(Duration::from_millis(100))) {
            Ok(Request::Power(p)) => break p,
            Ok(Request::KillHung) => {
                if let Some(s) = children.store_mut() {
                    s.kill_hung();
                }
            }
            Ok(Request::Child) | Err(mpsc::RecvTimeoutError::Timeout) => {
                // a child that says its locks are closed gets its sockets; before the reaping, so that
                // no other process can have its number yet
                for s in children.all_mut() {
                    s.look();
                }
                health::set_door(children.door());
                // the answer of the job on the disk worker, if it is there
                match jobs.poll() {
                    Some(Reply::Handoff(version, Ok(()))) => {
                        status::set_upgrade(Some(format!("handover:{version}")));
                        // The old release's last lines reach Turso before the kexec.
                        ring::sync();
                        if !ring::wait_shipped(ring::counters().0, Duration::from_secs(20)) {
                            initwarn!(
                                "upgrade: logship did not confirm the last lines within 20 s; kexec anyway"
                            );
                        }
                        break Power::Kexec;
                    }
                    Some(Reply::Handoff(version, Err(e))) => {
                        initwarn!("upgrade to {version}: {e}");
                        upgrade::record_failure(&e);
                    }
                    Some(Reply::Rollback(Some(p))) => break 'main p,
                    // the release this boot runs is pending its promotion: its deadline is watched
                    Some(Reply::AfterBoot(found)) => {
                        upgrade.bookkeeping_done(found, std::time::Instant::now());
                        // a `pending` file that did not read counts as pending for the word s3d
                        // tells its Raft group, until a look reads it (X-DELTA-NODE3-5)
                        status::set_pending_unknown(upgrade.unknown());
                    }
                    // the first pass of the disk reconcilers is the boot's look at the disks
                    Some(Reply::Reconciled) if !disks_ready => {
                        disks_ready = true;
                        disks_are_ready();
                    }
                    // a rollback that stays is asked for again after
                    // `contract::exit::ROLLBACK_RECHECK` (counted from the ask: `upgrade` holds
                    // when it was made)
                    // node.toml is another one: a child's part of it may be too
                    Some(Reply::Changes) => {
                        for s in children.all_mut() {
                            s.renew();
                        }
                    }
                    Some(Reply::Orders(looked)) => {
                        orders.done(looked.waits, std::time::Instant::now());
                        match looked.node_toml {
                            orders::NodeTomlIs::Written => {
                                for s in children.all_mut() {
                                    s.renew();
                                }
                            }
                            orders::NodeTomlIs::AsBefore => {}
                        }
                    }
                    Some(
                        Reply::Rollback(None)
                        | Reply::Requests
                        | Reply::Formatted
                        | Reply::Reconciled,
                    )
                    | None => {}
                }
                // a first look at the disks that does not come (a hung disk, a worker that did not
                // start) does not hold s3d back for ever: it starts with what the kernel shows mounted
                if !disks_ready
                    && (disks_began.elapsed() >= BOOT_DISKS_LIMIT || !worker().available())
                {
                    initwarn!(
                        "the boot's disks: no first look within {} s or no disk worker; going on with what the kernel shows mounted",
                        disks_began.elapsed().as_secs()
                    );
                    disks_ready = true;
                    disks_are_ready();
                }
                // the data disks mounted now, whichever job mounted them
                follow_mounts(&mut data_dirs, children.store_mut());
                // The firewall's peers from s3d, and retries of the firewall and the VLAN.
                extras.tick();
                formats.tick();
                // s3d starts when the clock is set (or its window is over) and, in a release build,
                // the firewall's ruleset is in the kernel (or the minimal table is)
                if let (None, Some(n)) = (children.store(), node) {
                    match start::may_start_s3d(
                        extras.firewall.start_verdict(),
                        disks_ready,
                        status::clock_ok(),
                        sntp_began.elapsed(),
                        sntp::FIRST_SYNC,
                    ) {
                        start::Gate::Wait(why) => {
                            status::set_waits_for(&why);
                            if gate_said.fresh(&why, now) {
                                initlog!("s3d waits for {why}");
                            }
                        }
                        start::Gate::Go { notes } => {
                            for note in notes {
                                initwarn!("{note}");
                            }
                            start_s3d(&mut children, n, &data_dirs, &tx, &hold_wd);
                            initlog!("ready: {} data dir(s), s3d supervised", data_dirs.len());
                        }
                    }
                }
                // Every exited child is reaped here: ours, and the orphans the kernel gives init.
                for (pid, status) in sys::reap() {
                    for s in children.all_mut() {
                        s.on_child_exit(pid, status);
                    }
                    if let Some(ended) = formats.exited(pid) {
                        jobs.format_ended(ended, status.exit_status() == Some(0));
                    }
                }
                // A crash-looping release rolls back to the other slot: five failed starts in ten
                // minutes, or three that hung in three hours (a hung start takes 20 minutes to end);
                // so does a pending release that has not served for its soak by its deadline,
                // whatever s3d exits with - or does not exit (X-DELTA-NODE-INIT-5)
                let rollback_due = upgrade.rollback_due(
                    children.crashes(),
                    azlin_proto::units::Secs::new(liveness::mono()),
                    azlin_proto::units::Secs::new(sys::boottime_us() / 1_000_000),
                    health::healthy_for().map(azlin_proto::units::Secs::from_duration),
                    std::time::Instant::now(),
                );
                // the next job, when the worker is free: a release s3d handed over first, then
                // what s3d asked for, the end of a format, and the rollback
                if jobs.idle() {
                    if let Some(version) = upgrade::pending_handoff() {
                        jobs.handoff(version, release_keys.clone());
                    } else if upgrade.bookkeeping_due(std::time::Instant::now()) {
                        // the upgrade's bookkeeping (the soak, a rollback seen), from the first
                        // pass: a release that never gets s3d started still has its deadline
                        upgrade.bookkeeping_asked(jobs.after_boot());
                    } else if config::changes_pending() {
                        jobs.changes(cfg.source);
                    } else if disks::requests_waiting() {
                        jobs.requests(supervisor::S3D_UID, formats.clone());
                    } else if jobs.formats_waiting() {
                        jobs.format_done(supervisor::S3D_UID);
                    } else if let Some(reason) = rollback_due {
                        upgrade.rollback_asked(jobs.rollback(reason), std::time::Instant::now());
                    } else if disk_recs.due(now) {
                        // the disks again: a metadata SSD or a data disk that enumerated late, a
                        // log ring that fell back to tmpfs (REVIEW28 B7-6, B7-14)
                        jobs.reconcile(disk_recs.clone());
                    } else if orders.due(now) && jobs.orders(cfg.source) {
                        // the last one: the store hands orders on, and one after the other must not hold up a rollback
                        orders.asked(now);
                    }
                }
                children.start_due();
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break Power::Off,
        }
    };
    shutdown(power, children, &data_dirs, wd);
}

/// The way down: the store and the programs beside it drained, logship's last lines out, the ring off the disks, a bounded sync, the
/// unmounts, the watchdog finished as `power` needs, then the reboot call. Never returns.
fn shutdown(
    power: Power,
    mut children: children::Children,
    data_dirs: &[String],
    wd: Option<watchdog::Handle>,
) -> ! {
    initlog!("shutdown requested: {power:?}");
    status::set_phase(status::STOPPING);
    // The drain (40 s, and a few for the programs beside the store), the last lines, the sync and the
    // unmounts all have time limits. A shutdown that hangs past this is reset by the watchdog.
    watchdog::shutting_down(Duration::from_secs(180));
    children.stop_work();
    ring::sync();
    if children.logs().is_some() {
        if !ring::wait_shipped(ring::counters().0, Duration::from_secs(10)) {
            initwarn!("shutdown: logship did not confirm the last lines within 10 s");
        }
        children.stop_logs(Duration::from_secs(5));
    }
    // a job of the disk worker that still runs (a mount, a flush of the ESP) is waited for a
    // moment, so the unmounts below do not run beside it
    let idle_by = std::time::Instant::now() + Duration::from_secs(10);
    while worker().busy_with().is_some() && std::time::Instant::now() < idle_by {
        std::thread::sleep(Duration::from_millis(100));
    }
    if let Some((doing, for_how_long)) = worker().busy_with() {
        initwarn!(
            "shutdown: the disk worker is still busy with {doing} ({} s); going on",
            for_how_long.as_secs()
        );
    }
    for d in data_dirs {
        ring::detach(d);
    }
    // outside the pool of bounded calls: with eight hung ones it would be refused unflushed
    let flush_limit = Duration::from_secs(30);
    if let Some(said) = sys::sync_all(flush_limit).unanswered("shutdown: sync", flush_limit) {
        initwarn!("{said}; going on");
    }
    disks::unmount_all(data_dirs);
    // the metadata SSD after s3d stopped (R01)
    let meta = format!("{}/{}", disks::DATA_ROOT, disks::META_LABEL);
    if disks::is_mounted(&meta) != Some(false) {
        disks::unmount_all(std::slice::from_ref(&meta));
    }
    match sys::umount(config::ESP_MOUNT) {
        Ok(()) => {}
        // Not mounted (a direct kernel boot, QEMU's fw_cfg).
        Err(e) if matches!(Errno::from_io_error(&e), Some(Errno::INVAL | Errno::NOENT)) => {}
        Err(e) => initwarn!("umount {}: {e}", config::ESP_MOUNT),
    }
    if let Some(h) = wd {
        h.finish(power);
    }
    if let Err(e) = sys::reboot(power) {
        initwarn!("reboot({power:?}): {e}");
        if power == Power::Kexec {
            if let Err(e) = sys::reboot(Power::Reboot) {
                initwarn!("reboot(Reboot): {e}");
            }
        }
    }
    sys::sleep_forever();
}

/// The NTP servers init asks: node.toml's `ntp` as this build takes it (`["off"]` only in a dev
/// build, [`crate::s3d::BUILD`]), and whether it ignored an `off`.
fn time_servers(configured: &[String]) -> (Vec<String>, bool) {
    azlin_proto::node_toml::ntp_servers_for(configured, !crate::s3d::BUILD.is_dev())
}

#[cfg(test)]
mod init_gate_tests;

#[cfg(test)]
mod tests {
    use super::*;

    /// K10 (BuildKind): the time servers init asks: `["off"]` switches time off exactly in a dev
    /// build (a local VM); a release build asks the defaults and says it ignored the switch.
    #[test]
    fn k10_init_keeps_time_in_a_release_build_whatever_node_toml_says() {
        let (servers, ignored) = time_servers(&["off".to_string()]);
        let dev = cfg!(feature = "dev");
        assert_eq!(servers.is_empty(), dev, "{servers:?}");
        assert_eq!(ignored, !dev);
        assert!(
            !time_servers(&[]).0.is_empty(),
            "the defaults in either build"
        );
    }

    #[test]
    fn a_second_run_of_init_mounts_nothing_twice() {
        let all: Vec<&str> = mounts_to_do(None).iter().map(|m| m.target).collect();
        assert_eq!(
            all,
            vec!["/proc", "/sys", "/dev", "/run", "/tmp", "/dev/shm"]
        );
        let mounted =
            "proc /proc proc rw 0 0\nsysfs /sys sysfs rw 0 0\ndevtmpfs /dev devtmpfs rw 0 0\n\
                       tmpfs /run tmpfs rw 0 0\n/dev/vdb /data/azlin-data0 xfs rw 0 0\n";
        let left: Vec<&str> = mounts_to_do(Some(mounted))
            .iter()
            .map(|m| m.target)
            .collect();
        assert_eq!(left, vec!["/tmp", "/dev/shm"]);
        // another file system at a target is not the one init wants there
        let other = "none /tmp ramfs rw 0 0\n";
        assert!(mounts_to_do(Some(other)).iter().any(|m| m.target == "/tmp"));
    }

    #[test]
    fn an_oops_reboots_the_node_and_inits_kmsg_lines_are_not_rate_limited() {
        let has = |k: &str, v: &str| SYSCTLS.iter().any(|(sk, sv)| *sk == k && *sv == v);
        assert!(
            has("kernel.panic_on_oops", "1"),
            "an oops leaves a half-dead kernel serving"
        );
        assert!(has("kernel.panic", "10"));
        assert!(
            has("kernel.printk_devkmsg", "on"),
            "init's boot burst into /dev/kmsg"
        );
        assert!(has("fs.protected_symlinks", "1"));
        assert!(has("fs.protected_hardlinks", "1"));
    }

    /// REVIEW28 B7-13: the built kernel had no SYN cookies (`# CONFIG_SYN_COOKIES is not set` in
    /// the 2026-10-17 build), so a few hundred spoofed SYNs a second kept the listen queue of the
    /// public S3 port full and turned every new client away. The setting is made, and the kernel
    /// fragment has the option it needs (the key does not exist without it): a key whose option is
    /// missing logs `sysctl ...: No such file or directory` at every boot, which `azctl test
    /// kernel` now fails on.
    #[test]
    fn b7_13_a_flood_of_syns_does_not_turn_clients_away_and_the_wire_does_not_re_route_the_node() {
        let value = |k: &str| SYSCTLS.iter().find(|(sk, _)| *sk == k).map(|(_, v)| *v);
        assert_eq!(value("net.ipv4.tcp_syncookies"), Some("1"));
        for k in [
            "net.ipv4.conf.all.accept_redirects",
            "net.ipv4.conf.default.accept_redirects",
            "net.ipv6.conf.all.accept_redirects",
            "net.ipv6.conf.default.accept_redirects",
            "net.ipv4.conf.all.send_redirects",
            "net.ipv6.conf.all.accept_ra",
            "net.ipv6.conf.default.accept_ra",
        ] {
            assert_eq!(value(k), Some("0"), "{k}");
        }
        // loose, never strict: the vSwitch's VLAN carries asymmetric routes
        for k in [
            "net.ipv4.conf.all.rp_filter",
            "net.ipv4.conf.default.rp_filter",
        ] {
            assert_eq!(value(k), Some("2"), "{k}");
        }
        let common = include_str!("../../../../kernel/common.config");
        assert!(
            common.lines().any(|l| l.trim() == "CONFIG_SYN_COOKIES=y"),
            "net.ipv4.tcp_syncookies does not exist in a kernel without CONFIG_SYN_COOKIES"
        );
        // no key twice
        let mut keys: Vec<&str> = SYSCTLS.iter().map(|(k, _)| *k).collect();
        keys.sort_unstable();
        let n = keys.len();
        keys.dedup();
        assert_eq!(keys.len(), n, "a sysctl is set twice");
    }

    /// X-DELTA-NODE-INIT-22: the settings that need an address are written once the node has one - a
    /// lease or a static address - and the DHCP retry writes them after the first lease it gets. With
    /// the reverse-path filter set before an address exists, the offer of the retry is a martian, as
    /// the first one was (X-DELTA-NODE-DATA-6).
    #[test]
    fn x_delta_node_init_22_a_node_has_an_address_with_a_lease_or_a_static_one() {
        let toml = |net: &str| {
            NodeToml::parse(&format!(
                "node_id = 7\nseed = \"base64:AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8=\"\ncontrol_token = \"t\"\n{net}"
            ))
            .unwrap()
        };
        let lease = (
            "eth0".to_string(),
            net::Lease {
                addr: std::net::Ipv4Addr::new(203, 0, 113, 10),
                mask: std::net::Ipv4Addr::new(255, 255, 255, 0),
                router: None,
                dns: Vec::new(),
                server: None,
                lease: azlin_proto::units::Secs::new(3600),
            },
        );
        let dhcp_only = toml("[[net]]\niface = \"eth0\"\ndhcp = true\n");
        let fixed = toml("[[net]]\niface = \"eth0\"\naddr = [\"203.0.113.10/32\"]\n");
        assert!(
            !has_address(Some(&dhcp_only), &[]),
            "a DHCP node without a lease"
        );
        assert!(!has_address(None, &[]));
        assert!(has_address(Some(&dhcp_only), std::slice::from_ref(&lease)));
        assert!(has_address(None, std::slice::from_ref(&lease)));
        assert!(
            has_address(Some(&fixed), &[]),
            "a static address is an address"
        );
    }

    /// A valid node.toml (the one the config tests parse).
    const NODE_TOML_TEXT: &str = r#"node_id = 7
seed = "base64:AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8="
control_token = "eyJhbGciOiJFZERTQSJ9.eyJhIjoicncifQ.c2ln"
admin_token_sha256 = "9f2c"
master_keys = ["g0:AAAA"]
dns = ["185.12.64.1", "9.9.9.9"]
ntp = ["ntp.example"]

[[net]]
iface = "eth0"
addr = ["203.0.113.10/32", "2a01:4f8::2/64"]
gateway4 = "203.0.113.1"
gateway6 = "fe80::1"

[ports]
s3 = 443
cluster = 7000
admin = 9100
"#;

    /// Sources whose disks hold node.toml from the `finds_at`-th look on (a medium that
    /// enumerates late); `u32::MAX`: never.
    struct Late {
        looks: u32,
        finds_at: u32,
    }

    impl config_source::Sources for Late {
        fn local(&mut self) -> config::Looked {
            self.looks += 1;
            // a boot that waits for ever fails the test instead of hanging it
            assert!(self.looks <= 100, "looked 100 times: the wait does not end");
            if self.looks >= self.finds_at {
                config::Looked::Found(config::Source::Esp, NODE_TOML_TEXT.to_string())
            } else {
                config::Looked::Nothing(Vec::new())
            }
        }
        fn network(&mut self) -> config_source::NetUp {
            config_source::NetUp::default()
        }
        fn restore_resolvers(&mut self, _: &config_source::NetUp) {}
        fn metadata(&mut self) -> Option<(config::Source, String)> {
            None
        }
    }

    const QUICK: reconcile::Pace = reconcile::Pace {
        window: Duration::from_secs(120),
        quick: Duration::from_millis(1),
        steady: Duration::from_millis(1),
    };

    /// REVIEW28 B7-5, through the function the boot calls: node.toml turns up on the third look, and
    /// the boot goes on with it - parsed, from an ESP, its own network still to be configured. On the
    /// old code the first look was the only one and the node idled until an operator came.
    #[test]
    fn b7_5_the_boot_goes_on_with_a_node_toml_that_turns_up_after_the_first_looks() {
        let (_tx, rx) = mpsc::channel();
        let late = Late {
            looks: 0,
            finds_at: 3,
        };
        let Ok(cfg) = await_config_from(&rx, late, QUICK) else {
            panic!("a shutdown was asked for");
        };
        assert_eq!(cfg.node.as_ref().map(|n| n.node_id), Some(7));
        assert_eq!(cfg.source, Some(config::Source::Esp));
        assert!(!cfg.net_done, "node.toml's own network is configured");
        assert_eq!(cfg.text, NODE_TOML_TEXT);
    }

    /// While init waits for node.toml it still answers the power button: a request that comes in
    /// ends the wait at once, and so does a closed channel (init has no one to take requests from).
    #[test]
    fn b7_5_a_power_request_ends_the_wait_for_node_toml() {
        let never = || Late {
            looks: 0,
            finds_at: u32::MAX,
        };
        let (tx, rx) = mpsc::channel();
        tx.send(Request::Power(Power::Reboot)).unwrap();
        let began = std::time::Instant::now();
        let waited = await_config_from(&rx, never(), QUICK);
        assert!(matches!(waited, Err(Power::Reboot)));
        assert!(
            began.elapsed() < Duration::from_secs(5),
            "{:?}",
            began.elapsed()
        );
        drop(tx);
        assert!(matches!(
            await_config_from(&rx, never(), QUICK),
            Err(Power::Off)
        ));
        // a request for the kill of a hung s3d, with no s3d, is nothing; the wait goes on
        let (tx, rx) = mpsc::channel();
        tx.send(Request::KillHung).unwrap();
        tx.send(Request::Power(Power::Off)).unwrap();
        assert!(matches!(
            await_config_from(&rx, never(), QUICK),
            Err(Power::Off)
        ));
    }

    /// node.toml that does not parse, and stayed so for [`config_source::UNPARSEABLE_FOR`] of looks
    /// (a copy still being written is looked at again), is found all the same: logship reads what it
    /// can of the text, s3d is not started, and nothing looks again.
    #[test]
    fn a_node_toml_that_does_not_parse_is_found_and_has_no_node() {
        let found = config_source::Found {
            source: config::Source::Esp,
            text: "node_id = [".to_string(),
            net: None,
        };
        let cfg = config_of(found);
        assert!(cfg.node.is_none());
        assert_eq!(cfg.text, "node_id = [");
    }

    /// node.toml from the metadata service comes with the network it needed.
    #[test]
    fn node_toml_from_the_metadata_service_is_taken_with_its_network() {
        let found = config_source::Found {
            source: config::Source::Metadata,
            text: NODE_TOML_TEXT.to_string(),
            net: Some(config_source::NetUp {
                resolvers: vec!["192.0.2.53".to_string()],
                leases: Vec::new(),
            }),
        };
        let cfg = config_of(found);
        assert!(cfg.net_done);
        assert_eq!(cfg.resolvers, ["192.0.2.53"]);
        assert!(cfg.node.is_some());
    }

    /// REVIEW28 X-DELTA-NODE-DATA-6: `rp_filter` is not among the settings init writes at the
    /// start - before the network is configured, with the filter on, the DHCP offer (received on a
    /// plain UDP socket, from a server the interface has no route to yet) is a martian and every
    /// DHCP node stays without an address - but among those it writes after the network is
    /// configured, with the same values; and the two phases are all of `SYSCTLS`, once each.
    #[test]
    fn x_delta_node_data_6_the_reverse_path_filter_is_set_after_the_network_is_configured() {
        let (early, late) = sysctl_phases();
        assert!(
            early.iter().all(|(k, _)| !k.contains("rp_filter")),
            "{early:?}"
        );
        assert_eq!(
            late,
            [
                ("net.ipv4.conf.all.rp_filter", "2"),
                ("net.ipv4.conf.default.rp_filter", "2")
            ]
        );
        assert_eq!(early.len() + late.len(), SYSCTLS.len(), "each key once");
        for key in SYSCTLS_AFTER_NETWORK {
            assert!(
                SYSCTLS.iter().any(|(k, _)| *k == key),
                "{key} is no sysctl of init's"
            );
        }
        // the other hardening is at the start, before anything listens
        assert!(early
            .iter()
            .any(|(k, v)| *k == "net.ipv4.tcp_syncookies" && *v == "1"));
    }

    /// REVIEW28 X-DELTA-NODE-DATA-26: the IPv6 writes of `all` and `default` do not reach a NIC that
    /// registered before PID 1, so the interfaces that exist get their own: no redirects on any of
    /// them (IPv4 and IPv6, X-DELTA-NODE-INIT-23), no router advertisements on those node.toml gives
    /// an IPv6 address (a virtual server's IPv6 is the advertisement alone and keeps it).
    #[test]
    fn x_delta_node_data_26_the_ipv6_settings_reach_the_interfaces_that_exist() {
        let ifaces = vec![
            "eth0".to_string(),
            "eth1".to_string(),
            "eth0.100".to_string(),
        ];
        let plan = per_interface_settings(&ifaces, &["eth0".to_string()], &[]);
        let has = |family: &str, i: &str, k: &str| {
            plan.iter().any(|w| {
                matches!(w, IfaceWrite::Set { family: f, iface, key, value }
                    if *f == family && iface == i && *key == k && *value == "0")
            })
        };
        for i in &ifaces {
            assert!(has("ipv6", i, "accept_redirects"), "{i}");
            assert!(has("ipv4", i, "accept_redirects"), "{i}");
        }
        assert!(
            has("ipv6", "eth0", "accept_ra"),
            "a static IPv6 address: no advertisements"
        );
        assert!(!has("ipv6", "eth1", "accept_ra"), "the others keep them");
        assert!(!has("ipv6", "eth0.100", "accept_ra"));
        assert_eq!(plan.len(), 7);
        assert!(plan.iter().all(|w| matches!(w, IfaceWrite::Set { .. })));
        assert!(per_interface_settings(&[], &[], &[]).is_empty());
    }

    /// A kernel whose per-interface settings are a map of `family/iface/key` to a value, that records
    /// the writes in order. A write sets the value, as the real one does - except for the keys in
    /// `ignores`, which the kernel accepts and does nothing with.
    #[derive(Default)]
    struct FakeKernel {
        values: std::collections::BTreeMap<String, String>,
        writes: Vec<String>,
        ignores: Vec<String>,
    }

    impl FakeKernel {
        fn with(mut self, path: &str, value: &str) -> FakeKernel {
            self.values.insert(path.to_string(), value.to_string());
            self
        }
    }

    impl IfaceSysctl for FakeKernel {
        fn read(&mut self, family: &str, iface: &str, key: &str) -> std::io::Result<String> {
            self.values
                .get(&format!("{family}/{iface}/{key}"))
                .cloned()
                .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::NotFound))
        }
        fn write(
            &mut self,
            family: &str,
            iface: &str,
            key: &str,
            value: &str,
        ) -> std::io::Result<()> {
            let path = format!("{family}/{iface}/{key}");
            self.writes.push(format!("{path}={value}"));
            if !self.ignores.contains(&path) {
                self.values.insert(path, value.to_string());
            }
            Ok(())
        }
    }

    /// X-DELTA-NODE-INIT-23 (a): a node.toml with a static IPv6 address that is found late - the look
    /// for it went on to the network path, which brought every link up - finds the interface up, with
    /// the advertisements it heard. Switching them off flushes nothing, so on a link that is up the
    /// IPv6 stack of the interface is switched off and on again right after, and a router heard in
    /// those seconds cannot keep a default route for the lifetime it announced. A link that is down
    /// (the normal path) is not touched beyond the switch; one with IPv6 switched off stays off.
    #[test]
    fn x_delta_node_init_23_a_link_that_is_up_already_has_what_it_heard_dropped() {
        let v6 = vec!["eth0".to_string(), "eth3".to_string()];
        let up = vec!["eth0".to_string(), "eth9".to_string()];
        let plan = per_interface_settings(&[], &v6, &up);
        let at = |w: &IfaceWrite| plan.iter().position(|x| x == w).expect("in the plan");
        let ra = |i: &str| IfaceWrite::Set {
            family: "ipv6",
            iface: i.to_string(),
            key: "accept_ra",
            value: "0",
        };
        let flush = |i: &str| IfaceWrite::Flush {
            iface: i.to_string(),
        };
        assert_eq!(
            at(&flush("eth0")),
            at(&ra("eth0")) + 1,
            "the switch first, the flush right after it"
        );
        assert!(!plan.contains(&flush("eth3")), "a link that is down");
        assert!(!plan.contains(&flush("eth9")), "no static IPv6 on it");
        assert_eq!(plan.len(), 3);
        // applied: accept_ra, then IPv6 off, then on
        let mut kernel = FakeKernel::default()
            .with("ipv6/eth0/disable_ipv6", "0")
            .with("ipv6/eth0/accept_ra", "1")
            .with("ipv6/eth3/accept_ra", "1");
        apply_per_interface_to(&mut kernel, &plan);
        assert_eq!(
            kernel.writes,
            [
                "ipv6/eth0/accept_ra=0",
                "ipv6/eth0/disable_ipv6=1",
                "ipv6/eth0/disable_ipv6=0",
                "ipv6/eth3/accept_ra=0",
            ]
        );
        assert_eq!(kernel.values["ipv6/eth0/disable_ipv6"], "0");
        // an interface the operator switched IPv6 off on stays off: no write to disable_ipv6 at all
        let mut off = FakeKernel::default()
            .with("ipv6/eth0/disable_ipv6", "1")
            .with("ipv6/eth0/accept_ra", "1");
        apply_per_interface_to(
            &mut off,
            &per_interface_settings(&[], &["eth0".into()], &["eth0".into()]),
        );
        assert_eq!(off.writes, ["ipv6/eth0/accept_ra=0"]);
        assert_eq!(off.values["ipv6/eth0/disable_ipv6"], "1");
    }

    /// X-DELTA-NODE-INIT-23 (b, c): a write the kernel accepts can reach nothing - the IPv6 `all`
    /// keys are read by no setting, and a NIC whose driver is built in keeps what it copied before
    /// init - and nothing noticed, the boot test only caught a REFUSED write. init reads back what it
    /// set on the interfaces that exist; a setting that reads as something else, or does not read, is a
    /// warning that starts with `sysctl `, which the boot test already fails on.
    #[test]
    fn x_delta_node_init_23_a_write_the_kernel_accepts_and_ignores_is_found_by_the_read_back() {
        let ifaces = vec!["eth0".to_string()];
        let plan = per_interface_settings(&ifaces, &["eth0".to_string()], &[]);
        let start = |kernel: FakeKernel| {
            kernel
                .with("ipv4/eth0/accept_redirects", "1")
                .with("ipv6/eth0/accept_redirects", "1")
                .with("ipv6/eth0/accept_ra", "1")
        };
        // a kernel that does as it is told: nothing to say
        let mut honest = start(FakeKernel::default());
        apply_per_interface_to(&mut honest, &plan);
        assert_eq!(readback(&mut honest, &plan), Vec::<String>::new());
        // one that takes the IPv6 write of the NIC's own redirects and drops it
        let mut deaf = start(FakeKernel {
            ignores: vec!["ipv6/eth0/accept_redirects".to_string()],
            ..FakeKernel::default()
        });
        apply_per_interface_to(&mut deaf, &plan);
        let said = readback(&mut deaf, &plan);
        assert_eq!(said.len(), 1, "{said:?}");
        assert!(said[0].starts_with("sysctl "), "{said:?}");
        assert!(
            said[0].contains("net.ipv6.conf.eth0.accept_redirects") && said[0].contains("\"1\""),
            "{said:?}"
        );
        // a setting that is not there (a kernel without IPv6) is said too, not taken for right
        let mut bare = FakeKernel::default().with("ipv4/eth0/accept_redirects", "0");
        let said = readback(&mut bare, &plan);
        assert_eq!(said.len(), 2, "{said:?}");
        assert!(said.iter().all(|l| l.contains("does not read")), "{said:?}");
        // the real files: written and read as the kernel's tree is (a copy of it under a temp dir)
        let root = tempfile::tempdir().unwrap();
        for (family, key) in [
            ("ipv4", "accept_redirects"),
            ("ipv6", "accept_redirects"),
            ("ipv6", "accept_ra"),
        ] {
            let dir = root
                .path()
                .join("net")
                .join(family)
                .join("conf")
                .join("eth0");
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join(key), "1\n").unwrap();
        }
        let mut files = ProcSys(root.path());
        assert_eq!(readback(&mut files, &plan).len(), 3, "all three read 1");
        apply_per_interface_to(&mut files, &plan);
        assert_eq!(readback(&mut files, &plan), Vec::<String>::new());
    }

    #[test]
    fn a_panicking_init_runs_again_three_times_a_boot_then_lets_the_kernel_reboot() {
        assert_eq!(
            next_run_argv("/init", 0),
            Some(vec!["/init".to_string(), "--run=1".to_string()])
        );
        assert_eq!(
            next_run_argv("/init", 2),
            Some(vec!["/init".to_string(), "--run=3".to_string()])
        );
        assert_eq!(next_run_argv("/init", 3), None);
        assert_eq!(next_run_argv("/init", u32::MAX), None);
    }

    /// X-ARCH30-3A-17 (init/mod.rs, the huge-pages knob; Linux-only like `init/`): the knob was looked at with
    /// `Path::exists`, which reads a stat that FAILS as "this kernel has no such knob" and skipped the tuning without a
    /// word. `set_thp` asks `util::present` (found, not there, could not look): a knob that is there is written, a kernel
    /// without one is left alone (nothing is made in its sysfs), and a knob whose look fails is NOT written - a planted EIO
    /// on the look (the old `exists` never consulted it, and wrote). RED by reasoning: the old look was `Path::exists`.
    #[test]
    fn x_arch30_3a_17_the_huge_pages_knob_is_looked_at_three_way() {
        let dir = tempfile::tempdir().unwrap();
        let knob = dir.path().join("enabled");
        let path = knob.to_str().unwrap();
        // no such knob: nothing is made
        set_thp(path, "never");
        assert!(!knob.exists(), "a knob that is not there was made");
        // the knob is there: the policy is written
        std::fs::write(&knob, "always\n").unwrap();
        set_thp(path, "never");
        assert_eq!(std::fs::read_to_string(&knob).unwrap(), "never");
        // the look fails: the knob is left as it is, and the look was the typed one
        std::fs::write(&knob, "always\n").unwrap();
        let planted = crate::util::present::fault::plant(&knob);
        set_thp(path, "never");
        assert_eq!(
            planted.fired(),
            1,
            "the look did not go through util::present"
        );
        assert_eq!(
            std::fs::read_to_string(&knob).unwrap(),
            "always\n",
            "a knob whose look failed was written (a stat that fails is no 'there')"
        );
        drop(planted);
        // a path below a regular file cannot be looked at either (ENOTDIR, as root too): nothing is made there
        let below = knob.join("deeper");
        set_thp(below.to_str().unwrap(), "never");
        assert_eq!(std::fs::read_to_string(&knob).unwrap(), "always\n");
    }
}
