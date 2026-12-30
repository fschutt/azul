//! Packages of the system that an order needs and a small server does not have, on Debian, Ubuntu and the systems made from them.
//!
//! The package manager runs as a service of systemd (`systemd-run`) and not below this program. It then has the rights that the scripts in the packages
//! need, this program does not have them, and a connection that breaks does not stop it in the middle.

use std::{path::Path, time::Duration};

use azlin_orders::{server::Place, Shown};
use azlin_run_program::Input;

use super::system::{as_nobody, Answered, Said, System};
use crate::{mail::program::Waiting, Seen};

/// A slow server with a slow mirror. The packages are small.
const TIME: Duration = Duration::from_secs(20 * 60);
const TO_COUNT: Duration = Duration::from_secs(30);

/// Whether a package is on the server.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stands {
    Installed,
    /// Never there, or removed with its settings left behind.
    Missing,
    /// The server does not say it, for example because it is no Debian.
    NotKnown,
}

/// How a package came to be there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Came {
    WasThere,
    Installed,
}

/// Why a package is not on the server.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoPackage {
    /// Not a system that this program knows.
    OtherSystem,
    /// The package manager did not install it.
    Refused,
}

pub fn stands(system: &dyn System, name: &str) -> Stands {
    match system.ask("dpkg-query", &["-W", "-f", "${db:Status-Status}", name]) {
        Answered::Well(text) if text.trim() == "installed" => Stands::Installed,
        Answered::Well(_) | Answered::Badly => Stands::Missing,
        Answered::NotThere | Answered::NoAnswer => Stands::NotKnown,
    }
}

/// The version of a package that is on the server.
pub fn version(system: &dyn System, name: &str) -> Seen<Shown> {
    match system.ask("dpkg-query", &["-W", "-f", "${Version}", name]) {
        Answered::Well(text) if !text.trim().is_empty() => Seen::Known(text.trim().into()),
        Answered::Well(_) | Answered::Badly | Answered::NotThere | Answered::NoAnswer => Seen::NotKnown,
    }
}

/// The packages that have a newer version. Without the lists of the packages apt says that there is none, so they have to be there.
pub fn waiting(system: &dyn System, place: &Place) -> Seen<Waiting> {
    let Ok(lists) = std::fs::read_dir(place.at(Path::new("/var/lib/apt/lists"))) else { return Seen::NotKnown };
    if !lists.flatten().any(|list| list.file_name().as_encoded_bytes().ends_with(b"Release")) {
        return Seen::NotKnown;
    }
    match as_nobody(system, &["apt", "list", "--upgradable"], Input::Closed, TO_COUNT) {
        Said::Code { code: 0, printed } => {
            // openssl/stable-security 3.5.4-1 amd64 [upgradable from: 3.5.1-1]
            let suites = || printed.lines().filter_map(|line| line.split_whitespace().next()?.split_once('/'));
            let (all, security) = (suites().count(), suites().filter(|(_, suite)| suite.contains("security")).count());
            Seen::Known(Waiting { all: all as u64, security: security as u64 })
        }
        Said::Code { .. } | Said::NotThere | Said::NoAnswer => Seen::NotKnown,
    }
}

fn apt(system: &dyn System, words: &[&str]) -> Answered {
    let as_service = ["--wait", "--collect", "--quiet", "--pipe", "--setenv=DEBIAN_FRONTEND=noninteractive", "apt-get", "-o", "DPkg::Lock::Timeout=600"];
    system.run("systemd-run", &[&as_service[..], words].concat(), "", TIME)
}

/// Installs a package, when it is not there yet.
///
/// A server that was made a minute ago fetches the lists of its packages by itself, and only one program at a time can do that. So a fetch that fails
/// here means nothing yet: the lists may just be coming. Whether the package is there decides, and all of it is tried twice.
pub fn install(system: &dyn System, name: &str) -> Result<Came, NoPackage> {
    match stands(system, name) {
        Stands::Installed => return Ok(Came::WasThere),
        Stands::Missing => {}
        Stands::NotKnown => return Err(NoPackage::OtherSystem),
    }
    for _ in 0..2 {
        let _fetched: Answered = apt(system, &["update"]);
        // this one waits until no other program installs something
        let _installed: Answered = apt(system, &["install", "--yes", "--no-install-recommends", name]);
        if stands(system, name) == Stands::Installed {
            return Ok(Came::Installed);
        }
    }
    Err(NoPackage::Refused)
}

#[cfg(test)]
#[path = "packages_test.rs"]
mod packages_test;
