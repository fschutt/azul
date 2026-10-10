//! `init`, PID 1 of the image (§4.8): mounts, the kernel log, `node.toml` from fw_cfg / the ESP / the
//! metadata service, the network (DHCP or static with on-link gateways), SNTP, the data disks, the
//! hardware watchdog, then `s3d` under supervision until a power button, a signal or a kexec request.
//!
//! It never panics: the binary is built with `panic = "abort"`, so every step here returns a `Result`
//! that is logged and retried or skipped. With nothing to run it still reaps and answers the button.

pub mod config;
pub mod disks;
pub mod log;
pub mod net;
pub mod parse;
pub mod power;
pub mod ring;
pub mod scrub;
pub mod sntp;
pub mod status;
pub mod supervisor;
pub mod sys;
pub mod upgrade;
mod watchdog;

use std::sync::mpsc;
use std::time::Duration;

use azlin_proto::node_toml::NodeToml;

use self::power::Request;
use self::sys::Power;
use crate::{initlog, initwarn};

pub const RUN_DIR: &str = "/run/azlin";
pub const NODE_TOML: &str = "/run/azlin/node.toml";
/// s3d's HOME: its own directory, since `/run/azlin` itself is root's.
pub const S3D_HOME: &str = "/run/azlin/home";

/// The directories under `/run/azlin` that s3d writes, each its own (uid 1000, 0700); `/run/azlin`
/// itself stays root's (0755), so s3d cannot replace node.toml, the ESP mount points or the log
/// ring with a symlink, and init reads what s3d leaves only through `util::safe_fs` (I4).
pub const S3D_DIRS: [&str; 4] = [
    crate::s3d::upgrade::NEXT_DIR,
    crate::s3d::disks::REQUEST_DIR,
    crate::s3d::admin::CONFIG_DIR,
    S3D_HOME,
];

/// `path` as a directory owned by `uid` with `mode`; an existing one is checked to be a directory
/// (not a symlink) first.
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
    for d in S3D_DIRS {
        if let Err(e) = make_dir(d, supervisor::S3D_UID, 0o700) {
            initwarn!("{d}: {e}");
        }
    }
}

/// `/run/azlin/node.toml` for s3d: written atomically (0600, root's directory), then s3d's, 0400.
fn install_node_toml(text: &str) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    crate::util::safe_fs::write_atomic_mode(
        std::path::Path::new(NODE_TOML),
        text.as_bytes(),
        0o600,
    )?;
    sys::chown(NODE_TOML, supervisor::S3D_UID, supervisor::S3D_UID)?;
    std::fs::set_permissions(NODE_TOML, std::fs::Permissions::from_mode(0o400))
}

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
        // root never follows a symlink or a hard link s3d planted in its own directories (I4)
        ("fs.protected_symlinks", "1"),
        ("fs.protected_hardlinks", "1"),
    ] {
        if let Err(e) = sys::sysctl(k, v) {
            initwarn!("sysctl {k}: {e}");
        }
    }
}

/// node.toml: the local sources first; otherwise DHCP on the first interface, then the metadata service.
/// Also says where it came from (only an ESP's can change at runtime, §4.8).
fn load_config() -> (Option<NodeToml>, String, bool, Option<config::Source>) {
    if let Some((src, text)) = config::local() {
        initlog!("node.toml from {src:?}");
        return match NodeToml::parse(&text) {
            Ok(n) => (Some(n), text, false, Some(src)),
            Err(e) => {
                initwarn!("node.toml: {e}");
                (None, text, false, Some(src))
            }
        };
    }
    initlog!("no local node.toml; trying DHCP and the metadata service");
    let _ = net::configure(&[], &[]);
    for attempt in 1..=10 {
        watchdog::alive();
        if let Some((src, text)) = config::metadata() {
            initlog!("node.toml from {src:?}");
            return match NodeToml::parse(&text) {
                Ok(n) => (Some(n), text, true, Some(src)),
                Err(e) => {
                    initwarn!("node.toml (metadata): {e}");
                    (None, text, true, Some(src))
                }
            };
        }
        std::thread::sleep(Duration::from_secs(attempt.min(5)));
    }
    initwarn!("no node.toml anywhere: s3d cannot start; waiting for a shutdown request");
    (None, String::new(), true, None)
}

pub fn main(_args: &[String]) {
    early_mounts();
    log::open();
    initlog!(
        "azlin init {} starting (pid {})",
        azlin_proto::version(),
        std::process::id()
    );
    // before anything that can hang (I2): config, DHCP, the metadata service, SNTP, the disks
    let wd = watchdog::start();
    let _ = sys::set_hostname("azlin");
    sysctls();
    prepare_run_dirs();

    let (tx, rx) = mpsc::channel::<Request>();
    power::install_signals(tx.clone());
    power::watch_power_button(tx.clone());

    let (node, text, net_done, source) = load_config();
    let (dns, ntp) = node
        .as_ref()
        .map(|n| (n.dns.clone(), n.ntp.clone()))
        .unwrap_or_default();
    if !net_done {
        let (_, leases) =
            net::configure(node.as_ref().map(|n| n.net.as_slice()).unwrap_or(&[]), &dns);
        net::renewal_thread(leases);
    } else if !dns.is_empty() {
        net::write_resolv_conf(&dns);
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

    let mut sup = None;
    if node.is_some() {
        if let Err(e) = install_node_toml(&text) {
            initwarn!("{NODE_TOML}: {e}: s3d cannot read its configuration");
        }
        let mut s = supervisor::Supervisor::new(NODE_TOML, &data_dirs);
        s.start();
        sup = Some(s);
        upgrade::after_boot(node.as_ref().map(|n| n.ports.admin).unwrap_or(9100));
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

    // the release keys a hand-over must be signed with (I3): the image's, and node.toml's `[dev]`
    // ones only in a dev build (as s3d, F27)
    let release_keys = crate::s3d::upgrade::trusted_release_keys(
        node.as_ref()
            .map(|n| n.dev.release_pubkeys.as_slice())
            .unwrap_or(&[]),
    );
    // the main loop: reap children, restart s3d, act on shutdown requests
    let mut restart_at: Option<std::time::Instant> = None;
    let power = loop {
        watchdog::alive();
        let timeout = restart_at
            .map(|t| t.saturating_duration_since(std::time::Instant::now()))
            .unwrap_or(Duration::from_secs(5));
        match rx.recv_timeout(timeout.max(Duration::from_millis(100))) {
            Ok(Request::Power(p)) => break p,
            Ok(Request::Child) | Err(mpsc::RecvTimeoutError::Timeout) => {
                if let Some(version) = upgrade::pending_handoff() {
                    match upgrade::stage_and_load(&version, &release_keys) {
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
    // the drain (40 s), sync and the unmounts, bounded; a shutdown that hangs past this is reset
    watchdog::shutting_down(Duration::from_secs(150));
    if let Some(s) = sup.as_mut() {
        s.stop(Duration::from_secs(40));
    }
    sys::sync();
    disks::unmount_all(&data_dirs);
    let _ = sys::umount(config::ESP_MOUNT);
    if let Some(h) = wd {
        h.finish(power);
    }
    if let Err(e) = sys::reboot(power) {
        initwarn!("reboot({power:?}): {e}");
        if power == Power::Kexec {
            let _ = sys::reboot(Power::Reboot);
        }
    }
    sys::sleep_forever();
}
