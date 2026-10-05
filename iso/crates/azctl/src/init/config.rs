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
