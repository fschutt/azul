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
    if let Ok(s) = std::fs::read_to_string(FW_CFG) {
        if !s.trim().is_empty() {
            return Some((Source::FwCfg, s));
        }
    }
    if let Some(dev) = disks::find_fat_label("AZLINESP") {
        let _ = std::fs::create_dir_all(ESP_MOUNT);
        if super::sys::mount(
            &dev,
            ESP_MOUNT,
            "vfat",
            libc::MS_RDONLY | libc::MS_NOATIME,
            "",
        )
        .is_ok()
        {
            if let Ok(s) = std::fs::read_to_string(format!("{ESP_MOUNT}/azlin/node.toml")) {
                return Some((Source::Esp, s));
            }
        }
    }
    None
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
    if let Err(e) = super::upgrade::remount(true) {
        let why = format!("the ESP could not be remounted read-write: {e}");
        crate::s3d::admin::answer_requests(dir, &[], Some(&why));
        return;
    }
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
    let _ = super::sys::chown(super::NODE_TOML, uid, uid);
    let _ = std::fs::set_permissions(
        super::NODE_TOML,
        std::os::unix::fs::PermissionsExt::from_mode(0o400),
    );
    super::sys::sync();
    for at in side {
        let _ = super::sys::umount(&at);
    }
    let _ = super::upgrade::remount(false);
    crate::initlog!(
        "node.toml: {n} change(s) from s3d, {} file(s)",
        targets.len()
    );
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
