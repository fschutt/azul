//! Where `node.toml` comes from (§4.8): QEMU's fw_cfg, the ESP labelled `AZLINESP`, or the Hetzner Cloud
//! metadata service after DHCP.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Duration;

use super::disks;

pub const FW_CFG: &str = "/sys/firmware/qemu_fw_cfg/by_name/opt/azlin/node.toml/raw";
pub const ESP_MOUNT: &str = "/boot/esp";
pub const METADATA_URL: &str = "169.254.169.254:80";
pub const METADATA_PATH: &str = "/hetzner/v1/userdata";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    FwCfg,
    Esp,
    Metadata,
}

/// The sources that need no network, in order.
pub fn local() -> Option<(Source, String)> {
    if let Ok(s) = crate::util::safe_fs::read_regular_string(std::path::Path::new(FW_CFG), 1 << 20)
    {
        if !s.trim().is_empty() {
            return Some((Source::FwCfg, s));
        }
    }
    let esps = disks::find_fat_labels("AZLINESP");
    if esps.len() > 1 {
        // which one the firmware booted cannot be told here: the first, and a warning (I16)
        crate::initwarn!(
            "several AZLINESP volumes ({}): node.toml and upgrades use {}",
            esps.join(", "),
            esps.first().map(String::as_str).unwrap_or("?")
        );
    }
    let dev = esps.first()?;
    // a run before this one (I1) mounted it already (I18)
    if !disks::mounted_as(ESP_MOUNT, Some("vfat")) {
        if let Err(e) = std::fs::create_dir_all(ESP_MOUNT) {
            crate::initwarn!("{ESP_MOUNT}: {e}");
        }
        let src = dev.clone();
        let mounted =
            super::sys::run_bounded("mount-esp", std::time::Duration::from_secs(30), move || {
                super::sys::mount(
                    &src,
                    ESP_MOUNT,
                    "vfat",
                    libc::MS_RDONLY | libc::MS_NOATIME,
                    "",
                )
            });
        match mounted {
            Some(Ok(())) => {}
            Some(Err(e)) => {
                crate::initwarn!("mount {dev} at {ESP_MOUNT}: {e}");
                return None;
            }
            None => {
                crate::initwarn!("mount {dev} at {ESP_MOUNT} did not finish within 30 s");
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

/// s3d's node.toml changes (`/run/azlin/config/`, §4.8 "node.toml changes at runtime"): every ESP's
/// `azlin/node.toml` and `/run/azlin/node.toml` rewritten, or every request refused when node.toml did
/// not come from an ESP. The mounted ESP is read-write only for the moment; the other disks' ESPs are
/// mounted on the side and unmounted again.
pub fn answer_node_toml_changes(source: Option<Source>) {
    let dir = std::path::Path::new(crate::s3d::admin::CONFIG_DIR);
    let pending = std::fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .any(|e| e.path().extension().is_some_and(|x| x == "json"))
        })
        .unwrap_or(false);
    if !pending {
        return;
    }
    sweep_non_regular(dir);
    let refuse = match source {
        Some(Source::Esp) => None,
        Some(Source::FwCfg) => Some("node.toml comes from QEMU's fw_cfg: change it on the host"),
        Some(Source::Metadata) => Some("node.toml comes from the Hetzner Cloud metadata service"),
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
    for (i, dev) in disks::find_fat_labels("AZLINESP").iter().enumerate() {
        if main.as_deref() == Some(dev.as_str()) {
            continue;
        }
        let at = format!("{}/esp{i}", super::RUN_DIR);
        let _ = std::fs::create_dir_all(&at);
        if super::sys::mount(dev, &at, "vfat", libc::MS_NOATIME, "").is_ok() {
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
    // /run/azlin is root's (I4): node.toml there is the file answer_requests just wrote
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
    super::sys::sync();
    for at in side {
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

/// Removes every entry of s3d's `dir` that is not a regular file (a symlink, a FIFO, a device, a
/// directory) before init reads or answers anything there (I4). s3d could still swap an entry
/// after this sweep: `answer_requests` itself must read and write through `util::safe_fs` (the
/// review's O1).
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

/// Hetzner Cloud: `user_data` from the metadata service (plain HTTP, link-local).
pub fn metadata() -> Option<(Source, String)> {
    let mut s =
        TcpStream::connect_timeout(&METADATA_URL.parse().ok()?, Duration::from_secs(5)).ok()?;
    let _ = s.set_read_timeout(Some(Duration::from_secs(10)));
    s.write_all(
        format!(
            "GET {METADATA_PATH} HTTP/1.0\r\nHost: 169.254.169.254\r\nConnection: close\r\n\r\n"
        )
        .as_bytes(),
    )
    .ok()?;
    let mut buf = Vec::new();
    s.read_to_end(&mut buf).ok()?;
    let text = String::from_utf8_lossy(&buf);
    let (head, body) = text.split_once("\r\n\r\n")?;
    if !head.starts_with("HTTP/1.") || !head.contains(" 200 ") {
        return None;
    }
    (!body.trim().is_empty()).then(|| (Source::Metadata, body.to_string()))
}
