//! `init`, PID 1 of the image (§4.8): mounts, the kernel log, `node.toml` from fw_cfg / the ESP / the
//! metadata service, the network (DHCP or static with on-link gateways), SNTP, the data disks, the
//! hardware watchdog, then `s3d` under supervision until a power button, a signal or a kexec request.
//!
//! It never panics: the binary is built with `panic = "abort"`, so every step here returns a `Result`
//! that is logged and retried or skipped. With nothing to run it still reaps and answers the button.

pub mod config;
pub mod disks;
pub mod liveness;
pub mod log;
pub mod net;
pub mod power;
pub mod sntp;
pub mod supervisor;
pub mod sys;
pub mod upgrade;
mod watchdog;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::Arc;
use std::time::Duration;

use azlin_proto::node_toml::NodeToml;

use self::power::Request;
use self::sys::Power;
use crate::{initlog, initwarn};

pub const RUN_DIR: &str = "/run/azlin";
pub const NODE_TOML: &str = "/run/azlin/node.toml";

fn early_mounts() {
    let _ = std::fs::create_dir_all("/proc");
    let _ = std::fs::create_dir_all("/sys");
    let _ = std::fs::create_dir_all("/dev");
    let _ = std::fs::create_dir_all("/run");
    let _ = std::fs::create_dir_all("/tmp");
    let _ = sys::mount(
        "proc",
        "/proc",
        "proc",
        libc::MS_NOSUID | libc::MS_NOEXEC | libc::MS_NODEV,
        "",
    );
    let _ = sys::mount(
        "sysfs",
        "/sys",
        "sysfs",
        libc::MS_NOSUID | libc::MS_NOEXEC | libc::MS_NODEV,
        "",
    );
    let _ = sys::mount("devtmpfs", "/dev", "devtmpfs", libc::MS_NOSUID, "mode=0755");
    let _ = sys::mount(
        "tmpfs",
        "/run",
        "tmpfs",
        libc::MS_NOSUID | libc::MS_NODEV,
        "mode=0755",
    );
    let _ = sys::mount(
        "tmpfs",
        "/tmp",
        "tmpfs",
        libc::MS_NOSUID | libc::MS_NODEV,
        "mode=1777",
    );
    let _ = std::fs::create_dir_all("/dev/pts");
    let _ = std::fs::create_dir_all("/dev/shm");
    let _ = sys::mount(
        "tmpfs",
        "/dev/shm",
        "tmpfs",
        libc::MS_NOSUID | libc::MS_NODEV,
        "mode=1777",
    );
}

fn sysctls() {
    for (k, v) in [
        ("vm.dirty_background_bytes", "67108864"),
        ("vm.dirty_bytes", "536870912"),
        ("net.core.default_qdisc", "fq"),
        ("net.ipv4.tcp_congestion_control", "bbr"),
        ("net.core.rmem_max", "16777216"),
        ("net.core.wmem_max", "16777216"),
        ("net.ipv4.tcp_rmem", "4096 262144 16777216"),
        ("net.ipv4.tcp_wmem", "4096 262144 16777216"),
        ("net.ipv4.tcp_notsent_lowat", "131072"),
        ("net.ipv4.ip_unprivileged_port_start", "1024"),
        ("kernel.panic", "10"),
        // console gets emerg..warning (init logs at warning), the ring keeps everything
        ("kernel.printk", "5 4 1 7"),
        ("fs.file-max", "1048576"),
    ] {
        if let Err(e) = sys::sysctl(k, v) {
            initwarn!("sysctl {k}: {e}");
        }
    }
}

/// Where node.toml came from, and what the metadata path's DHCP left (its leases: they renew).
struct Loaded {
    node: Option<NodeToml>,
    text: String,
    /// The network is up already (the metadata path ran DHCP).
    net_done: bool,
    source: Option<config::Source>,
    leases: Vec<(String, net::Lease)>,
}

/// node.toml: the local sources first; otherwise DHCP on the first interface, then the metadata service.
/// Also says where it came from (only an ESP's can change at runtime, §4.8).
fn load_config() -> Loaded {
    if let Some((src, text)) = config::local() {
        initlog!("node.toml from {src:?}");
        let node = match NodeToml::parse(&text) {
            Ok(n) => Some(n),
            Err(e) => {
                initwarn!("node.toml: {e}");
                None
            }
        };
        return Loaded {
            node,
            text,
            net_done: false,
            source: Some(src),
            leases: Vec::new(),
        };
    }
    initlog!("no local node.toml; trying DHCP and the metadata service");
    // the leases renew like the ones of a configured network (AZINITREVIEW gap 9: they did not)
    let (_, leases) = net::configure(&[], &[]);
    for attempt in 1..=10 {
        if let Some((src, text)) = config::metadata() {
            initlog!("node.toml from {src:?}");
            let node = match NodeToml::parse(&text) {
                Ok(n) => Some(n),
                Err(e) => {
                    initwarn!("node.toml (metadata): {e}");
                    None
                }
            };
            return Loaded {
                node,
                text,
                net_done: true,
                source: Some(src),
                leases,
            };
        }
        std::thread::sleep(Duration::from_secs(attempt.min(5)));
    }
    initwarn!("no node.toml anywhere: s3d cannot start; waiting for a shutdown request");
    Loaded {
        node: None,
        text: String::new(),
        net_done: true,
        source: None,
        leases,
    }
}

pub fn main(_args: &[String]) {
    early_mounts();
    log::open();
    initlog!(
        "azlin init {} starting (pid {})",
        azlin_proto::version(),
        std::process::id()
    );
    let _ = sys::set_hostname("azlin");
    sysctls();
    let _ = std::fs::create_dir_all(RUN_DIR);

    let (tx, rx) = mpsc::channel::<Request>();
    power::install_signals(tx.clone());
    power::watch_power_button(tx.clone());

    let Loaded {
        node,
        text,
        net_done,
        source,
        leases,
    } = load_config();
    let (dns, ntp) = node
        .as_ref()
        .map(|n| (n.dns.clone(), n.ntp.clone()))
        .unwrap_or_default();
    if !net_done {
        let (_, leases) =
            net::configure(node.as_ref().map(|n| n.net.as_slice()).unwrap_or(&[]), &dns);
        net::renewal_thread(leases);
    } else {
        if !dns.is_empty() {
            // the metadata path wrote the lease's resolvers; node.toml's come first
            net::write_resolv_conf(&dns);
        }
        net::renewal_thread(leases);
    }
    if let Some(name) = node.as_ref().map(|n| format!("n{}", n.node_id)) {
        let _ = sys::set_hostname(&name);
    }
    // node.toml's `ntp`, else the defaults; `["off"]`: none (a VM keeps its host's clock).
    let ntp = azlin_proto::node_toml::ntp_servers(&ntp);
    if ntp.is_empty() {
        initlog!("sntp: off (node.toml); keeping the hardware clock");
    } else {
        if !sntp::sync(&ntp, Duration::from_secs(90)) {
            initwarn!("sntp: no server answered; continuing with the hardware clock");
        }
        sntp::thread(ntp.clone());
    }

    let mut data_dirs = disks::mount_data(supervisor::S3D_UID);
    if data_dirs.is_empty() {
        initwarn!("no azlin-data* filesystem found; s3d will run without disks");
    }
    let _ = std::fs::create_dir_all(crate::s3d::disks::REQUEST_DIR);
    let _ = sys::chown(
        crate::s3d::disks::REQUEST_DIR,
        supervisor::S3D_UID,
        supervisor::S3D_UID,
    );
    // s3d's node.toml changes (the admin token, the token-master anchors, §4.8)
    let _ = std::fs::create_dir_all(crate::s3d::admin::CONFIG_DIR);
    let _ = sys::chown(
        crate::s3d::admin::CONFIG_DIR,
        supervisor::S3D_UID,
        supervisor::S3D_UID,
    );
    let stop_wd = Arc::new(AtomicBool::new(false));
    // held by the liveness probe when a killed s3d does not go: the machine resets
    let hold_wd = Arc::new(AtomicBool::new(false));
    let wd = watchdog::start(stop_wd.clone(), hold_wd.clone());

    let mut sup = None;
    if node.is_some() {
        let _ = std::fs::write(NODE_TOML, &text);
        let _ = sys::chown(NODE_TOML, supervisor::S3D_UID, supervisor::S3D_UID);
        let _ = std::fs::set_permissions(
            NODE_TOML,
            std::os::unix::fs::PermissionsExt::from_mode(0o400),
        );
        let _ = sys::chown(RUN_DIR, supervisor::S3D_UID, supervisor::S3D_UID);
        let mut s = supervisor::Supervisor::new(NODE_TOML, &data_dirs);
        s.start();
        let admin_port = node.as_ref().map(|n| n.ports.admin).unwrap_or(9100);
        liveness::thread(admin_port, s.started.clone(), tx.clone(), hold_wd.clone());
        sup = Some(s);
        upgrade::after_boot(admin_port);
    }
    initlog!(
        "ready: {} data dir(s), s3d {}",
        data_dirs.len(),
        if sup.is_some() {
            "supervised"
        } else {
            "not started"
        }
    );

    // the main loop: reap children, restart s3d, act on shutdown requests
    let mut restart_at: Option<std::time::Instant> = None;
    let mut rolled_back = false;
    let power = 'main: loop {
        let timeout = restart_at
            .map(|t| t.saturating_duration_since(std::time::Instant::now()))
            .unwrap_or(Duration::from_secs(5));
        match rx.recv_timeout(timeout.max(Duration::from_millis(100))) {
            Ok(Request::Power(p)) => break p,
            Ok(Request::KillHung) => {
                if let Some(s) = sup.as_mut() {
                    s.kill_hung();
                }
            }
            Ok(Request::Child) | Err(mpsc::RecvTimeoutError::Timeout) => {
                if let Some(version) = upgrade::pending_handoff() {
                    match upgrade::stage_and_load(&version) {
                        Ok(()) => break Power::Kexec,
                        Err(e) => {
                            initwarn!("upgrade to {version}: {e}");
                            upgrade::record_failure(&e);
                        }
                    }
                }
                config::answer_node_toml_changes(source);
                let new_disks = disks::handle_requests(supervisor::S3D_UID, &mut data_dirs);
                if let (false, Some(s)) = (new_disks.is_empty(), sup.as_mut()) {
                    s.set_data_dirs(&data_dirs);
                }
                for (pid, status) in sys::reap() {
                    if let Some(s) = sup.as_mut() {
                        if s.on_child_exit(pid, status) {
                            restart_at = Some(std::time::Instant::now() + s.backoff());
                        }
                    }
                }
                if let Some(s) = sup.as_mut() {
                    // a crash-looping release rolls back to the other slot (AZINITREVIEW gap 9)
                    let failures = s.crashes.count(liveness::mono());
                    if !rolled_back && failures >= supervisor::CRASH_LOOP_STARTS {
                        rolled_back = true;
                        if let Some(p) = upgrade::crash_loop_rollback(failures) {
                            break 'main p;
                        }
                    }
                    // a failed spawn leaves nothing to reap: schedule the next try
                    restart_at = s.restart_at(restart_at, std::time::Instant::now());
                }
                if let (Some(at), Some(s)) = (restart_at, sup.as_mut()) {
                    if std::time::Instant::now() >= at && s.child.is_none() {
                        restart_at = None;
                        s.start();
                    }
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break Power::Off,
        }
    };

    initlog!("shutdown requested: {power:?}");
    if let Some(s) = sup.as_mut() {
        s.stop(Duration::from_secs(40));
    }
    stop_wd.store(true, Ordering::Relaxed);
    if let Some(h) = wd {
        let _ = h.join();
    }
    sys::sync();
    disks::unmount_all(&data_dirs);
    let _ = sys::umount(config::ESP_MOUNT);
    if let Err(e) = sys::reboot(power) {
        initwarn!("reboot({power:?}): {e}");
        if power == Power::Kexec {
            let _ = sys::reboot(Power::Reboot);
        }
    }
    sys::sleep_forever();
}
