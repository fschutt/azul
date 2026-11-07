//! `init`, PID 1 of the node image. It brings the machine up in this order:
//!
//! 1. The early mounts (`/proc`, `/sys`, `/dev`, `/run`, ...), the log ring and the kernel log.
//! 2. The hardware watchdog, before anything that can hang.
//! 3. node.toml, from fw_cfg, the ESP or a cloud's metadata service.
//! 4. The network (DHCP, or static addresses with on-link gateways), then the optional VLAN and
//!    firewall.
//! 5. logship, the clock (SNTP) and the data disks.
//! 6. s3d, supervised, until a power button, a signal or a kexec request ends the boot.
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

pub mod config;
pub mod disks;
pub mod firewall;
pub mod format;
pub mod health;
pub mod liveness;
pub mod log;
pub mod logship;
pub mod net;
pub mod netx;
pub mod nl;
pub mod panic;
pub mod parse;
pub mod power;
pub mod pstore;
pub mod ring;
pub use crate::util::scrub;
pub mod smartd;
pub mod sntp;
pub mod status;
pub mod supervisor;
pub mod sys;
pub mod upgrade;
pub mod vlan;
mod watchdog;

use std::sync::mpsc;
use std::time::Duration;

use rustix::io::Errno;
use rustix::mount::MountFlags;

use azlin_proto::node_toml::NodeToml;

use self::power::Request;
use self::sys::Power;
use crate::{initlog, initwarn};

/// init's runtime directory on tmpfs. It stays root's; s3d gets its own subdirectories
/// ([`S3D_DIRS`]).
pub const RUN_DIR: &str = crate::contract::files::RUN_DIR;
/// The node.toml s3d and logship read: init's copy, owned by s3d's user and read-only.
pub const NODE_TOML: &str = crate::contract::files::NODE_TOML;
/// s3d's HOME: its own directory, since `/run/azlin` itself is root's.
pub const S3D_HOME: &str = crate::contract::files::S3D_HOME;
/// logship's directory: what it shipped (`ring::SHIPPED_FILE`) and the block's addresses.
pub const LOGSHIP_DIR: &str = crate::contract::files::LOGSHIP_DIR;

/// The directories under `/run/azlin` that s3d writes, each its own (uid 1000, 0700). `/run/azlin`
/// itself stays root's (0755), so s3d cannot replace node.toml, the ESP mount points or the log
/// ring with a symlink. init reads what s3d leaves there only through `util::safe_fs`.
pub const S3D_DIRS: [&str; 6] = [
    crate::s3d::upgrade::NEXT_DIR,
    crate::s3d::disks::REQUEST_DIR,
    crate::s3d::admin::CONFIG_DIR,
    S3D_HOME,
    LOGSHIP_DIR,
    // The block's peers for the node firewall.
    firewall::PEERS_DIR,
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

fn prepare_run_dirs() {
    if let Err(e) = make_dir(RUN_DIR, 0, 0o755) {
        initwarn!("{RUN_DIR}: {e}");
    }
    // root's, so s3d reads the disks' readings but cannot forge them
    if let Err(e) = make_dir(crate::s3d::health::HEALTH_DIR, 0, 0o755) {
        initwarn!("{}: {e}", crate::s3d::health::HEALTH_DIR);
    }
    for d in S3D_DIRS {
        if let Err(e) = make_dir(d, supervisor::S3D_UID, 0o700) {
            initwarn!("{d}: {e}");
        }
    }
}

/// Writes `/run/azlin/node.toml` for s3d and logship. It is written atomically with mode 0600, so
/// only root can read it while it is incomplete, and then it is given to s3d's user, read-only
/// (0400).
fn install_node_toml(text: &str) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    crate::util::durable::DurableFile::secret(std::path::Path::new(NODE_TOML))
        .replace(text.as_bytes())?;
    sys::chown(NODE_TOML, supervisor::S3D_UID, supervisor::S3D_UID)?;
    std::fs::set_permissions(NODE_TOML, std::fs::Permissions::from_mode(0o400))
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

/// What init mounts first, in this order. The flags are joined with `union`, because `|` on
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
        flags: MountFlags::NOSUID.union(MountFlags::NODEV),
        data: "mode=0755",
    },
    EarlyMount {
        source: "tmpfs",
        target: "/tmp",
        fstype: "tmpfs",
        flags: MountFlags::NOSUID.union(MountFlags::NODEV),
        data: "mode=1777",
    },
    EarlyMount {
        source: "tmpfs",
        target: "/dev/shm",
        fstype: "tmpfs",
        flags: MountFlags::NOSUID.union(MountFlags::NODEV),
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
    // Ports below 1024 need CAP_NET_BIND_SERVICE, which only s3d gets.
    ("net.ipv4.ip_unprivileged_port_start", "1024"),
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
    // (on-path or the same L2 segment) does not re-route it. Addresses and routes come from
    // node.toml (static, or DHCP for IPv4) only. Loose reverse-path filtering: strict would break
    // the asymmetric routing over the vSwitch's VLAN. `default` is for the interfaces made later
    // (the VLAN link); this runs before the network is configured.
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

fn sysctls() {
    for (k, v) in SYSCTLS {
        if let Err(e) = sys::sysctl(k, v) {
            initwarn!("sysctl {k}: {e}");
        }
    }
    // the free-page floor, reclaim, the inode caches and writeback, scaled to the RAM
    let mem_total = crate::s3d::s3::limits::mem_total();
    for (k, v) in crate::s3d::memory::kernel::vm_settings(mem_total) {
        if let Err(e) = sys::sysctl(k, &v) {
            initwarn!("sysctl {k}: {e}");
        }
    }
    // a kernel built without transparent huge pages has no file to set
    let thp = crate::s3d::memory::kernel::THP_ENABLED;
    if std::path::Path::new(thp).exists() {
        if let Err(e) = sys::write_file(thp, crate::s3d::memory::kernel::THP_POLICY) {
            initwarn!("{thp}: {e}");
        }
    }
    // The kernel's orderly power-off (thermal, hardware protection) asks init (power.rs). Otherwise
    // it would run a /sbin/poweroff the image does not have, and then cut the power unsynced.
    let exe = std::env::current_exe()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|_| "/init".into());
    if let Err(e) = sys::sysctl("kernel.poweroff_cmd", &format!("{exe} poweroff")) {
        initwarn!("sysctl kernel.poweroff_cmd: {e}");
    }
}

/// Where node.toml came from and what came with it.
struct Config {
    /// node.toml, parsed. None when there is none or it does not parse; then s3d is not started.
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

/// Finds node.toml: the local sources first, otherwise DHCP and then the metadata service, tried
/// 10 times. Also says where it came from, because only an ESP's node.toml can change at runtime.
fn load_config() -> Config {
    let parsed = |text: &str, what: &str| match NodeToml::parse(text) {
        Ok(n) => Some(n),
        Err(e) => {
            initwarn!("node.toml ({what}): {e}");
            None
        }
    };
    if let Some((src, text)) = config::local() {
        initlog!("node.toml from {src:?}");
        return Config {
            node: parsed(&text, "local"),
            text,
            net_done: false,
            source: Some(src),
            leases: Vec::new(),
            resolvers: Vec::new(),
        };
    }
    initlog!("no local node.toml; trying DHCP and the metadata service");
    let (resolvers, leases) = net::configure(&[], &[]);
    for attempt in 1..=10 {
        watchdog::alive();
        if let Some((src, text)) = config::metadata() {
            initlog!("node.toml from {src:?}");
            return Config {
                node: parsed(&text, "metadata"),
                text,
                net_done: true,
                source: Some(src),
                leases,
                resolvers,
            };
        }
        std::thread::sleep(Duration::from_secs(attempt.min(5)));
    }
    initwarn!("no node.toml anywhere: s3d cannot start; waiting for a shutdown request");
    Config {
        node: None,
        text: String::new(),
        net_done: true,
        source: None,
        leases,
        resolvers,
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

/// Waits until the clock is set (`status::clock_ok`) or [`sntp::FIRST_SYNC`] has passed since
/// `began`, feeding the watchdog. Returns at once when SNTP is off.
fn wait_for_clock(began: std::time::Instant) {
    while !status::clock_ok() && began.elapsed() < sntp::FIRST_SYNC {
        watchdog::alive();
        std::thread::sleep(Duration::from_millis(250));
    }
    if !status::clock_ok() {
        initwarn!(
            "sntp: no agreeing servers yet; s3d starts with the hardware clock, SNTP goes on"
        );
    }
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

    let cfg = load_config();
    let node = cfg.node.as_ref();
    if let Some(n) = node {
        status::set_node(n.node_id);
    }
    let (dns, ntp) = node
        .map(|n| (n.dns.clone(), n.ntp.clone()))
        .unwrap_or_default();
    let addresses = if !cfg.net_done {
        let (resolvers, leases) =
            net::configure(node.map(|n| n.net.as_slice()).unwrap_or(&[]), &dns);
        let addresses = own_addresses(node, &leases, &resolvers);
        net::renewal_thread(leases, dns.clone());
        addresses
    } else {
        if !dns.is_empty() {
            // The metadata path wrote the lease's resolvers; node.toml's come first.
            net::write_resolv_conf(&dns);
        }
        // The metadata path's leases must renew too.
        net::renewal_thread(cfg.leases.clone(), dns.clone());
        own_addresses(node, &cfg.leases, &cfg.resolvers)
    };
    log::keep_addresses(&addresses);
    status::set_phase(status::NET);
    if let Some(name) = node.map(|n| format!("n{}", n.node_id)) {
        if let Err(e) = sys::set_hostname(&name) {
            initwarn!("hostname {name}: {e}");
        }
    }
    // The vSwitch VLAN and the node firewall come before anything listens. Both are opt-in in
    // node.toml, and neither ever stops the boot: a failure is logged and tried again.
    let mut extras = netx::NetExtras::boot(node);

    // node.toml for s3d and logship, even one that does not parse, so logship can still report.
    let have_text = !cfg.text.trim().is_empty();
    if have_text {
        if let Err(e) = install_node_toml(&cfg.text) {
            initwarn!("{NODE_TOML}: {e}: s3d and logship cannot read their configuration");
        }
    }
    // logship starts before SNTP and the disks, so the logs ship as soon as the network and the
    // token allow.
    let mut logship: Option<supervisor::Supervisor> = None;
    if have_text {
        let mut l = supervisor::Supervisor::logship(NODE_TOML);
        l.start();
        logship = Some(l);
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
        sntp::start(ntp.clone());
    }
    status::set_phase(status::TIME);

    disks::mount_data(supervisor::S3D_UID);
    // the metadata SSD by its label (R01): node.toml's [meta] dir, never a data disk
    disks::mount_meta(supervisor::S3D_UID);
    // what s3d may offer the operator to format: disks that arrived without a file system
    format::publish_blank("");
    let mut formats = format::Formats::default();
    // Every data disk that is mounted now, including those an earlier run of init mounted.
    let mut data_dirs = std::fs::read_to_string("/proc/self/mounts")
        .map(|m| parse::data_mounts(&m))
        .unwrap_or_default();
    if let Some(first) = data_dirs.first() {
        ring::attach(first);
        // A panic of an earlier boot's init (the abort after its third run) sits in the disk ring.
        ring::report_panics(&std::path::Path::new(first).join(ring::DISK_DIR));
    } else {
        initwarn!("no azlin-data* filesystem found; s3d will run without disks");
    }
    status::set_phase(status::DISKS);
    // the data disks' SMART, for s3d (which may not talk to a disk's firmware)
    smartd::start();

    let mut s3d: Option<supervisor::Supervisor> = None;
    if let Some(n) = node {
        // s3d starts with the clock SNTP set, or when the first sync's window is over: TLS to Turso
        // and to the other nodes needs a right clock, and a start without one only ends in an exit
        // of the environment that is tried again
        wait_for_clock(sntp_began);
        let mut s = supervisor::Supervisor::s3d(NODE_TOML, &data_dirs);
        s.start();
        // s3d's admin port speaks TLS with the node's identity key: the one probe loop pins it
        let probe = health::Probe::of(n);
        // A hung s3d is killed; one stuck in the kernel resets the machine. The judge reads what
        // the probe loop saw, so "serving" and "hung" are one answer (X-AR4-1).
        liveness::thread(s.started.clone(), tx.clone(), hold_wd.clone());
        s3d = Some(s);
        status::set_phase(status::S3D_STARTED);
        health::start(probe);
        upgrade::after_boot();
    }
    initlog!(
        "ready: {} data dir(s), s3d {}",
        data_dirs.len(),
        if s3d.is_some() {
            "supervised"
        } else {
            "not started"
        }
    );

    // The release keys a hand-over must be signed with: the image's, plus node.toml's `[dev]` keys
    // in a dev build only. s3d uses the same rule.
    let release_keys = crate::s3d::upgrade::trusted_release_keys(
        node.map(|n| n.dev.release_pubkeys.as_slice())
            .unwrap_or(&[]),
    );
    // The main loop: reap children, restart them, and act on shutdown requests.
    let mut allow_read: Option<std::time::Instant> = None;
    let mut rolled_back = false;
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
        let timeout = [s3d.as_ref(), logship.as_ref()]
            .into_iter()
            .flatten()
            .filter_map(supervisor::Supervisor::next_due)
            .min()
            .map(|t| t.saturating_duration_since(now))
            .unwrap_or(Duration::from_secs(5))
            .min(Duration::from_secs(5));
        match rx.recv_timeout(timeout.max(Duration::from_millis(100))) {
            Ok(Request::Power(p)) => break p,
            Ok(Request::KillHung) => {
                if let Some(s) = s3d.as_mut() {
                    s.kill_hung();
                }
            }
            Ok(Request::Child) | Err(mpsc::RecvTimeoutError::Timeout) => {
                if let Some(version) = upgrade::pending_handoff() {
                    match upgrade::stage_and_load(&version, &release_keys) {
                        Ok(()) => {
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
                        Err(e) => {
                            initwarn!("upgrade to {version}: {e}");
                            upgrade::record_failure(&e);
                        }
                    }
                }
                config::answer_node_toml_changes(cfg.source);
                // The firewall's peers from s3d, and retries of the firewall and the VLAN.
                extras.tick();
                let mut new_disks =
                    disks::handle_requests(supervisor::S3D_UID, &mut data_dirs, &mut formats);
                formats.tick();
                // Every exited child is reaped here: ours, and the orphans the kernel gives init.
                for (pid, status) in sys::reap() {
                    for s in [s3d.as_mut(), logship.as_mut()].into_iter().flatten() {
                        s.on_child_exit(pid, status);
                    }
                    let formatted = formats.on_child_exit(
                        pid,
                        status.exit_status() == Some(0),
                        supervisor::S3D_UID,
                    );
                    data_dirs.extend(formatted.iter().cloned());
                    new_disks.extend(formatted);
                }
                if !new_disks.is_empty() {
                    if let Some(s) = s3d.as_mut() {
                        s.set_data_dirs(&data_dirs);
                    }
                }
                if let Some(s) = s3d.as_mut() {
                    // A crash-looping release rolls back to the other slot.
                    let failures = s
                        .crashes
                        .count(azlin_proto::units::Secs::new(liveness::mono()));
                    if !rolled_back && failures >= supervisor::CRASH_LOOP_STARTS {
                        rolled_back = true;
                        if let Some(p) = upgrade::crash_loop_rollback(failures) {
                            break 'main p;
                        }
                    }
                }
                for s in [s3d.as_mut(), logship.as_mut()].into_iter().flatten() {
                    if s.due() {
                        s.start();
                    }
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break Power::Off,
        }
    };
    shutdown(power, s3d, logship, &data_dirs, wd);
}

/// The way down: s3d drained, logship's last lines out, the ring off the disks, a bounded sync, the
/// unmounts, the watchdog finished as `power` needs, then the reboot call. Never returns.
fn shutdown(
    power: Power,
    mut s3d: Option<supervisor::Supervisor>,
    mut logship: Option<supervisor::Supervisor>,
    data_dirs: &[String],
    wd: Option<watchdog::Handle>,
) -> ! {
    initlog!("shutdown requested: {power:?}");
    status::set_phase(status::STOPPING);
    // The drain (40 s), the last lines, the sync and the unmounts all have time limits. A
    // shutdown that hangs past this is reset by the watchdog.
    watchdog::shutting_down(Duration::from_secs(150));
    if let Some(s) = s3d.as_mut() {
        s.stop(Duration::from_secs(40));
    }
    ring::sync();
    if let Some(l) = logship.as_mut() {
        if !ring::wait_shipped(ring::counters().0, Duration::from_secs(10)) {
            initwarn!("shutdown: logship did not confirm the last lines within 10 s");
        }
        l.stop(Duration::from_secs(5));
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
    azlin_proto::node_toml::ntp_servers_for(configured, !crate::s3d::dev_build())
}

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
}
