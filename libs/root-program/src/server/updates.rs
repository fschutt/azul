//! Security updates that the system installs by itself: `unattended-upgrades` on Debian, Ubuntu and the systems made from them.

use std::path::Path;

use azlin_known::Read;
use azlin_orders::{
    server::{Content, Place},
    Left,
};
use zeroize::Zeroizing;

use super::{
    packages::{self, Came, NoPackage, Stands},
    system::{Answered, System},
};
use crate::{Restart, Updates, UpdatesNo};

/// Its name sorts behind the files of the packages, and apt takes the last value that it finds.
const SETTINGS: &str = "/etc/apt/apt.conf.d/90azlin-updates";
const TEXT: &str = "\
// Written by azlin-root: security updates are installed each day.
APT::Periodic::Enable \"1\";
APT::Periodic::Update-Package-Lists \"1\";
APT::Periodic::Unattended-Upgrade \"1\";
";
const TIMERS: [&str; 2] = ["apt-daily.timer", "apt-daily-upgrade.timer"];
const PACKAGE: &str = "unattended-upgrades";

/// Whether the settings of apt say that security updates are installed.
fn settings_say(dump: &str) -> Updates {
    let value = |name: &str| dump.lines().filter_map(|line| line.strip_prefix(name)?.trim().strip_prefix('"')?.strip_suffix("\";")).next_back();
    let on = |name: &str| value(name).is_some_and(|value| !matches!(value, "" | "0" | "false" | "no"));
    let enabled = value("APT::Periodic::Enable ").is_none_or(|value| value != "0");
    let of_security = dump.lines().any(|line| line.starts_with("Unattended-Upgrade::") && line.contains("Origins") && line.to_ascii_lowercase().contains("security"));
    if enabled && of_security && on("APT::Periodic::Update-Package-Lists ") && on("APT::Periodic::Unattended-Upgrade ") { Updates::On } else { Updates::Off }
}

/// Whether the system installs security updates by itself.
pub fn stand(system: &dyn System) -> Option<Updates> {
    match packages::stands(system, PACKAGE) {
        Stands::Installed => {}
        Stands::Missing => return Some(Updates::Off),
        Stands::NotKnown => return None,
    }
    match system.ask("apt-config", &["dump"]) {
        Answered::Well(dump) if settings_say(&dump) == Updates::On => {}
        Answered::Well(_) => return Some(Updates::Off),
        Answered::Badly | Answered::NotThere | Answered::NoAnswer => return None,
    }
    for timer in TIMERS {
        match system.ask("systemctl", &["is-active", "--quiet", timer]) {
            Answered::Well(_) => {}
            Answered::Badly => return Some(Updates::Off),
            Answered::NotThere | Answered::NoAnswer => return None,
        }
    }
    Some(Updates::On)
}

/// Why the updates are not on, and what the try left behind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NotOn {
    pub why: UpdatesNo,
    pub left: Left,
}

pub fn switch_on(system: &dyn System, place: &Place) -> Result<(), NotOn> {
    let came = packages::install(system, PACKAGE).map_err(|no| match no {
        NoPackage::OtherSystem => NotOn { why: UpdatesNo::OtherSystem, left: Left::AsBefore },
        // the package manager may have done a part of its work
        NoPackage::Refused => NotOn { why: UpdatesNo::NotInstalled, left: Left::Changed },
    })?;
    let file = Content { bytes: Zeroizing::new(TEXT.as_bytes().to_vec()), mode: 0o644 };
    place.put(Path::new(SETTINGS), &file).map_err(|_| match came {
        Came::WasThere => NotOn { why: UpdatesNo::NotWritten, left: Left::AsBefore },
        Came::Installed => NotOn { why: UpdatesNo::NotWritten, left: Left::Changed },
    })?;
    let not_on = NotOn { why: UpdatesNo::NotOn, left: Left::Changed };
    match system.ask("systemctl", &[&["enable", "--now", "--quiet"][..], &TIMERS].concat()) {
        Answered::Well(_) => {}
        Answered::Badly | Answered::NotThere | Answered::NoAnswer => return Err(not_on),
    }
    match stand(system) {
        Some(Updates::On) => Ok(()),
        Some(Updates::Off) | None => Err(not_on),
    }
}

/// Whether an update waits for a restart. Debian writes this file; other systems do not say it.
pub fn restart(system: &dyn System, place: &Place) -> Option<Restart> {
    match (place.open(Path::new("/run/reboot-required")), system.path("dpkg-query")) {
        (Read::Known(_), _) => Some(Restart::Needed),
        (Read::NotThere, Read::Known(_)) => Some(Restart::NotNeeded),
        (Read::NotThere, Read::NotThere | Read::NotKnown(_)) | (Read::NotKnown(_), _) => None,
    }
}

#[cfg(test)]
#[path = "updates_test.rs"]
mod updates_test;
