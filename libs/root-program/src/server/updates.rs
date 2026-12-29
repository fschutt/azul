//! Security updates that the system installs by itself: `unattended-upgrades` on Debian, Ubuntu and the systems made from them.
//!
//! The package manager runs as a service of systemd (`systemd-run`) and not below this program. It then has the rights that the scripts in the packages
//! need, this program does not have them, and a connection that breaks does not stop it in the middle.

use std::{path::Path, time::Duration};

use azlin_known::Read;
use azlin_orders::server::{Content, Place};
use zeroize::Zeroizing;

use super::system::{Answered, System};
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
/// A slow server with a slow mirror. The package is small.
const TIME: Duration = Duration::from_secs(20 * 60);

fn installed(system: &dyn System) -> Answered {
    match system.ask("dpkg-query", &["-W", "-f", "${db:Status-Status}", "unattended-upgrades"]) {
        Answered::Well(text) if text.trim() == "installed" => Answered::Well(text),
        // removed, with its settings left behind
        Answered::Well(_) => Answered::Badly,
        other => other,
    }
}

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
    match installed(system) {
        Answered::Well(_) => {}
        Answered::Badly => return Some(Updates::Off),
        // no Debian
        Answered::NotThere | Answered::NoAnswer => return None,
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

fn apt(system: &dyn System, words: &[&str]) -> Result<(), UpdatesNo> {
    let as_service = ["--wait", "--collect", "--quiet", "--pipe", "--setenv=DEBIAN_FRONTEND=noninteractive", "apt-get", "-o", "DPkg::Lock::Timeout=600"];
    match system.run("systemd-run", &[&as_service[..], words].concat(), "", TIME) {
        Answered::Well(_) => Ok(()),
        Answered::Badly | Answered::NotThere | Answered::NoAnswer => Err(UpdatesNo::NotInstalled),
    }
}

pub fn switch_on(system: &dyn System, place: &Place) -> Result<(), UpdatesNo> {
    match installed(system) {
        Answered::Well(_) => {}
        Answered::Badly => {
            apt(system, &["update"])?;
            apt(system, &["install", "--yes", "--no-install-recommends", "unattended-upgrades"])?;
        }
        Answered::NotThere | Answered::NoAnswer => return Err(UpdatesNo::OtherSystem),
    }
    let file = Content { bytes: Zeroizing::new(TEXT.as_bytes().to_vec()), mode: 0o644 };
    place.put(Path::new(SETTINGS), &file).map_err(|_| UpdatesNo::NotWritten)?;
    match system.ask("systemctl", &[&["enable", "--now", "--quiet"][..], &TIMERS].concat()) {
        Answered::Well(_) => {}
        Answered::Badly | Answered::NotThere | Answered::NoAnswer => return Err(UpdatesNo::NotOn),
    }
    match stand(system) {
        Some(Updates::On) => Ok(()),
        Some(Updates::Off) | None => Err(UpdatesNo::NotOn),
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
