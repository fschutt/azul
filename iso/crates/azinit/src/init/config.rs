//! Finds `node.toml`, the node's configuration. init tries three places in order: QEMU's fw_cfg
//! (the local dev VMs), the boot partition (ESP) labelled `AZLINESP`, and, once DHCP has given the
//! node an address, a cloud's link-local metadata service (the server's user data at the
//! EC2-style `/latest/user-data`). Provisioning writes node.toml to the ESP, so the metadata
//! service is the fallback of a server created with its node.toml as user data.
//!
//! s3d may ask to change node.toml while the node runs. It cannot write the ESP itself, so it
//! leaves requests in a directory and init applies them ([`answer_node_toml_changes`]).

use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Duration;

use rustix::mount::MountFlags;

use super::census::Census;
use super::disks;
use super::sys::Bounded;

pub const FW_CFG: &str = "/sys/firmware/qemu_fw_cfg/by_name/opt/azlin/node.toml/raw";
pub const ESP_MOUNT: &str = "/boot/esp";
pub const METADATA_URL: &str = "169.254.169.254:80";
pub const METADATA_PATH: &str = "/latest/user-data";
/// How long one mount of an ESP may take.
const ESP_MOUNT_LIMIT: Duration = Duration::from_secs(30);

/// Where node.toml came from. [`answer_node_toml_changes`] uses it to decide whether a change can
/// be stored at all.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// QEMU's fw_cfg, set on the host. The node cannot change it.
    FwCfg,
    /// `azlin/node.toml` on the ESP. The only source init can write changes back to.
    Esp,
    /// A cloud's metadata service. The node cannot change it.
    Metadata,
}

/// node.toml from fw_cfg or, failing that, the ESP. Neither needs the network. The ESP is mounted
/// read-only at [`ESP_MOUNT`] if it is not mounted yet.
pub fn local() -> Option<(Source, String)> {
    if let Ok(s) = crate::util::safe_fs::read_regular_string(std::path::Path::new(FW_CFG), 1 << 20)
    {
        if !s.trim().is_empty() {
            return Some((Source::FwCfg, s));
        }
    }
    let esps = Census::take().fat_volumes(azlin_proto::node_toml::labels::ESP);
    if esps.len() > 1 {
        // We cannot tell which one the firmware booted from, so we take the first and warn.
        crate::initwarn!(
            "several AZLINESP volumes ({}): node.toml and upgrades use {}",
            esps.join(", "),
            esps.first().map(String::as_str).unwrap_or("?")
        );
    }
    let dev = esps.first()?;
    // After a panic init runs again in the same boot, and the earlier run may have mounted it.
    if disks::mounted_as(ESP_MOUNT, Some("vfat")) != Some(true) {
        if let Err(e) = std::fs::create_dir_all(ESP_MOUNT) {
            crate::initwarn!("{ESP_MOUNT}: {e}");
        }
        let src = dev.clone();
        let limit = ESP_MOUNT_LIMIT;
        let mounted = super::sys::run_bounded(
            &format!("mount:{ESP_MOUNT}"),
            "mount-esp",
            limit,
            move || {
                super::sys::mount(
                    &src,
                    ESP_MOUNT,
                    "vfat",
                    MountFlags::RDONLY | MountFlags::NOATIME,
                    "",
                )
            },
        );
        match mounted {
            Bounded::Done(Ok(())) => {}
            Bounded::Done(Err(e)) => {
                crate::initwarn!("mount {dev} at {ESP_MOUNT}: {e}");
                return None;
            }
            other => {
                if let Some(said) = other.unanswered(&format!("mount {dev} at {ESP_MOUNT}"), limit)
                {
                    crate::initwarn!("{said}");
                }
                return None;
            }
        }
    }
    let path = std::path::PathBuf::from(format!("{ESP_MOUNT}/azlin/node.toml"));
    match crate::util::safe_fs::read_regular_string(&path, 1 << 20) {
        Ok(s) => Some((Source::Esp, s)),
        Err(e) => {
            crate::initwarn!("{}: {e}", path.display());
            None
        }
    }
}

/// Whether s3d asked for a node.toml change: a `.json` request in `/run/azlin/config` (tmpfs, so
/// the main loop may look). The change itself is [`answer_node_toml_changes`], a job of the disk
/// worker.
pub fn changes_pending() -> bool {
    changes_pending_in(std::path::Path::new(crate::s3d::admin::CONFIG_DIR))
}

/// [`changes_pending`] of the request directory `dir`.
fn changes_pending_in(dir: &std::path::Path) -> bool {
    std::fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .any(|e| e.path().extension().is_some_and(|x| x == "json"))
        })
        // policy: a request directory that does not read has no request in it; the loop looks again
        .unwrap_or(false)
}

/// Applies the node.toml changes s3d asked for. s3d leaves each request as a JSON file in
/// `/run/azlin/config/`. init writes the change into `azlin/node.toml` on every ESP, so all disks
/// boot with the same file, and into `/run/azlin/node.toml`, which s3d reads. When node.toml did
/// not come from an ESP there is nowhere to keep a change, so every request is refused.
///
/// The booted ESP is read-write only while this runs. The ESPs of the other disks are mounted on
/// the side and unmounted again. It runs on the disk worker, never on init's main thread: the
/// remount, the writes and the flush of the ESP can wait for a dying disk (REVIEW28 B7-16,
/// X-AR4-26).
pub fn answer_node_toml_changes(source: Option<Source>) {
    let dir = std::path::Path::new(crate::s3d::admin::CONFIG_DIR);
    if !changes_pending_in(dir) {
        return;
    }
    sweep_non_regular(dir);
    let refuse = match source {
        Some(Source::Esp) => None,
        Some(Source::FwCfg) => Some("node.toml comes from QEMU's fw_cfg: change it on the host"),
        Some(Source::Metadata) => Some("node.toml comes from the cloud's metadata service"),
        None => Some("this node has no node.toml"),
    };
    if let Some(why) = refuse {
        crate::s3d::admin::answer_requests(dir, &[], Some(why));
        return;
    }
    let hold = match super::upgrade::ESP.hold() {
        Ok(h) => h,
        Err(e) => {
            let why = format!("the ESP could not be remounted read-write: {e}");
            crate::s3d::admin::answer_requests(dir, &[], Some(&why));
            return;
        }
    };
    let mut targets = vec![std::path::Path::new(ESP_MOUNT).join("azlin/node.toml")];
    let main = disks::mounted_source(ESP_MOUNT);
    let mut side = Vec::new();
    for (i, dev) in Census::take()
        .fat_volumes(azlin_proto::node_toml::labels::ESP)
        .iter()
        .enumerate()
    {
        if main.as_deref() == Some(dev.as_str()) {
            continue;
        }
        let at = format!("{}/esp{i}", super::RUN_DIR);
        if let Err(e) = std::fs::create_dir_all(&at) {
            crate::initwarn!("{at}: {e}");
            continue;
        }
        let (src, to) = (dev.clone(), at.clone());
        let mounted = super::sys::run_bounded(
            &format!("mount:{at}"),
            "mount-esp",
            ESP_MOUNT_LIMIT,
            move || super::sys::mount(&src, &to, "vfat", MountFlags::NOATIME, ""),
        );
        if !matches!(mounted, Bounded::Done(Ok(()))) {
            crate::initwarn!("mount {dev} at {at}: {mounted:?}; its node.toml is not changed");
        }
        if matches!(mounted, Bounded::Done(Ok(()))) {
            let p = std::path::Path::new(&at).join("azlin/node.toml");
            if p.exists() {
                targets.push(p);
            }
            side.push(at);
        }
    }
    targets.push(std::path::PathBuf::from(super::NODE_TOML));
    let n = crate::s3d::admin::answer_requests(dir, &targets, None);
    let uid = super::supervisor::S3D_UID;
    // answer_requests wrote a new root-owned /run/azlin/node.toml. s3d must be able to read it,
    // but not change it.
    if let Err(e) = super::sys::chown(super::NODE_TOML, uid, uid).and_then(|()| {
        std::fs::set_permissions(
            super::NODE_TOML,
            std::os::unix::fs::PermissionsExt::from_mode(0o400),
        )
    }) {
        crate::initwarn!(
            "{}: {e}: s3d may not read the changed node.toml",
            super::NODE_TOML
        );
    }
    // each side ESP is flushed alone before it goes (the booted one is, when the hold is dropped):
    // the files are fsynced already, and a flush of every disk waits for the dead one
    for at in side {
        if let Err(e) = super::sys::syncfs(&at) {
            crate::initwarn!("{at}: flush: {e}");
        }
        if let Err(e) = super::sys::umount(&at) {
            crate::initwarn!("umount {at}: {e}");
        }
    }
    drop(hold);
    crate::initlog!(
        "node.toml: {n} change(s) from s3d, {} file(s)",
        targets.len()
    );
}

/// Removes every entry in `dir` that is not a regular file (a symlink, a FIFO, a device, a
/// directory). s3d owns `dir`, and init runs as root: a symlink planted there could make init read
/// or write some other file. s3d could still swap an entry after this sweep, so `answer_requests`
/// also reads and writes only through `util::safe_fs`.
fn sweep_non_regular(dir: &std::path::Path) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let path = e.path();
        let regular = std::fs::symlink_metadata(&path)
            .map(|m| m.file_type().is_file())
            .unwrap_or(false);
        if regular {
            continue;
        }
        let removed = if path.is_dir() && !path.is_symlink() {
            std::fs::remove_dir_all(&path)
        } else {
            std::fs::remove_file(&path)
        };
        match removed {
            Ok(()) => crate::initwarn!("{}: not a regular file; removed", path.display()),
            Err(err) => crate::initwarn!("{}: not a regular file: {err}", path.display()),
        }
    }
}

/// node.toml from a cloud's metadata service: the server's user data, over plain HTTP on
/// the link-local address. Needs the network.
pub fn metadata() -> Option<(Source, String)> {
    let addr: std::net::SocketAddr = METADATA_URL.parse().ok()?;
    fetch_metadata(addr, Duration::from_secs(20)).map(|body| (Source::Metadata, body))
}

/// The largest user_data init takes (a node.toml is a few KiB).
const METADATA_CAP: usize = 1 << 20;

/// Fetches [`METADATA_PATH`] from `addr` and returns the body of a 200 answer, if it is not blank.
/// The whole read must finish within `total` and stay under [`METADATA_CAP`], so a slow or flooding
/// server cannot hold up the boot.
pub fn fetch_metadata(addr: std::net::SocketAddr, total: Duration) -> Option<String> {
    let deadline = std::time::Instant::now() + total;
    let mut s = TcpStream::connect_timeout(&addr, Duration::from_secs(5).min(total)).ok()?;
    s.set_write_timeout(Some(Duration::from_secs(5))).ok()?;
    s.write_all(
        format!(
            "GET {METADATA_PATH} HTTP/1.0\r\nHost: 169.254.169.254\r\nConnection: close\r\n\r\n"
        )
        .as_bytes(),
    )
    .ok()?;
    let mut buf = Vec::new();
    let mut chunk = [0u8; 16 * 1024];
    loop {
        let left = deadline.saturating_duration_since(std::time::Instant::now());
        if left.is_zero() {
            return None;
        }
        s.set_read_timeout(Some(left)).ok()?;
        match s.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                buf.extend_from_slice(chunk.get(..n)?);
                if buf.len() > METADATA_CAP {
                    return None;
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => return None,
        }
    }
    let body = String::from_utf8_lossy(super::parse::http_ok_body(&buf)?).to_string();
    (!body.trim().is_empty()).then_some(body)
}

#[cfg(test)]
mod tests {
    use super::*;
    use azlin_proto::node_toml::NodeToml;
    use std::time::Instant;

    /// A metadata service on 127.0.0.1 that answers with `serve`.
    fn server(serve: fn(TcpStream)) -> std::net::SocketAddr {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap();
        std::thread::spawn(move || {
            if let Ok((s, _)) = l.accept() {
                serve(s);
            }
        });
        addr
    }

    fn within(secs: u64, addr: std::net::SocketAddr) -> Option<Option<String>> {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(fetch_metadata(addr, Duration::from_secs(2)));
        });
        rx.recv_timeout(Duration::from_secs(secs)).ok()
    }

    const NODE_TOML: &str = r#"node_id = 7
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

    /// Mangles node.toml the way a half-written file, a hand edit or a hostile metadata service
    /// might. Neither the strict parser (used by s3d) nor logship's lenient reader may panic, and
    /// where the strict one succeeds, the lenient one must agree with it.
    #[test]
    fn node_toml_and_its_lenient_reading_never_panic_on_mangled_files() {
        assert!(NodeToml::parse(NODE_TOML).is_ok(), "the base file parses");
        let mut x: u64 = 0x5DEE_CE66_D1CE_4E5B;
        let mut next = move || {
            x ^= x >> 12;
            x ^= x << 25;
            x ^= x >> 27;
            x.wrapping_mul(0x2545_F491_4F6C_DD1D)
        };
        let pool: Vec<char> = "=[]{}\"'#\n\t ,.0123456789abcxyz_-:\u{0}\u{FEFF}é😀"
            .chars()
            .collect();
        for _ in 0..5_000 {
            let mut text: Vec<char> = NODE_TOML.chars().collect();
            for _ in 0..(1 + next() % 4) {
                let at = (next() % (text.len() as u64 + 1)) as usize;
                match next() % 4 {
                    0 => {
                        let end = (at + (next() % 40) as usize).min(text.len());
                        let _cut: Vec<char> = text.drain(at..end).collect();
                    }
                    1 => {
                        let c = pool[(next() % pool.len() as u64) as usize];
                        text.insert(at.min(text.len()), c);
                    }
                    2 => text.truncate(at),
                    _ => {
                        let from = (next() % (text.len() as u64 + 1)) as usize;
                        let piece: Vec<char> = text[from..(from + 30).min(text.len())].to_vec();
                        let at = at.min(text.len());
                        let _none: Vec<char> = text.splice(at..at, piece).collect();
                    }
                }
            }
            let text: String = text.into_iter().collect();
            let strict = NodeToml::parse(&text);
            let lenient = super::super::logship::ship_config(&text);
            if let Ok(n) = strict {
                if !n.control_token.expose().trim().is_empty() {
                    let l = lenient.expect("the lenient reading of a file the strict one took");
                    assert_eq!(
                        (l.node_id, l.token.expose().as_str()),
                        (n.node_id, n.control_token.expose().trim())
                    );
                }
            }
        }
    }

    #[test]
    fn the_metadata_answer_is_its_body() {
        let addr = server(|mut s| {
            let mut req = [0u8; 512];
            let _ = s.read(&mut req);
            let _ =
                s.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\n\r\nnode_id = 3\n");
        });
        assert_eq!(within(10, addr), Some(Some("node_id = 3\n".to_string())));
    }

    #[test]
    fn a_metadata_service_that_trickles_or_floods_does_not_hold_the_boot() {
        let start = Instant::now();
        let trickle = server(|mut s| {
            let _ = s.write_all(b"HTTP/1.1 200 OK\r\n\r\n");
            for _ in 0..60 {
                std::thread::sleep(Duration::from_millis(500));
                if s.write_all(b"x").is_err() {
                    return;
                }
            }
        });
        assert_eq!(
            within(10, trickle),
            Some(None),
            "a trickle past the total deadline"
        );
        assert!(start.elapsed() < Duration::from_secs(8));
        let flood = server(|mut s| {
            let _ = s.write_all(b"HTTP/1.1 200 OK\r\n\r\n");
            let chunk = vec![b'y'; 64 * 1024];
            for _ in 0..64 {
                if s.write_all(&chunk).is_err() {
                    return;
                }
            }
        });
        assert_eq!(
            within(10, flood),
            Some(None),
            "4 MiB is more than node.toml can be"
        );
    }
}
