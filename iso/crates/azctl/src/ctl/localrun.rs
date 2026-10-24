//! The local settings of this run, and what they resolve to on this machine.
//!
//! A GUI hands its settings with the run (`Io::with_local`): they are the whole truth, and the
//! process's variables do not reach them. The CLI is handed none: its variables are its settings
//! ([`LocalConfig::from_vars`]). What the settings leave open is found ([`crate::localcfg`]), and
//! what is found nowhere is a `not_configured` error in the words of whoever asked: a GUI's
//! names its settings page, the CLI's how to make the program or which variable sets it.

use std::path::PathBuf;

use crate::localcfg::{self, LocalConfig, Missing, OnDisk, Places, Tool};

use super::out;

/// Whether this run's settings came from a GUI.
pub fn from_gui() -> bool {
    crate::ctx::local().is_some()
}

/// The settings this run works with.
pub fn settings() -> LocalConfig {
    match crate::ctx::local() {
        Some(c) => (*c).clone(),
        None => LocalConfig::from_vars(|n| crate::ctx::var(n).ok()),
    }
}

/// Where discovery looks on this machine: the program, its checkout, `PATH`, Homebrew, the home
/// folder, azctl's downloads.
pub fn places() -> Places {
    Places::of_this_machine(
        |n| crate::ctx::var(n).ok(),
        super::dev::workspace_root(),
        Some(super::build::cache_dir()),
    )
}

/// The program or folder this run uses for `tool`.
///
/// # Errors
/// Set and gone, or not set and found nowhere (`not_configured`).
pub fn path(tool: Tool) -> anyhow::Result<PathBuf> {
    localcfg::resolve(tool, &settings(), &places(), &OnDisk)
        .map(|c| c.path)
        .map_err(|m| missing(&m))
}

/// What `tool` is, in words.
pub fn words(tool: Tool) -> &'static str {
    match tool {
        Tool::Azinit => "the node program for process mode (azinit)",
        Tool::VmImage => "the system image the VMs boot",
        Tool::VmDisks => "the blank disks the VMs' disks are made from",
        Tool::QemuX86 => "QEMU for x86 VMs",
        Tool::QemuArm => "QEMU for Arm VMs",
        Tool::Sqld => "the database server (sqld)",
        Tool::Node => "Node.js",
        Tool::Wrangler => "wrangler",
        Tool::IrohRelay => "the relay program (iroh-relay)",
        Tool::StateDir => "the state folder",
    }
}

/// The CLI's variable that sets `tool`, if it has one.
fn variable(tool: Tool) -> Option<&'static str> {
    match tool {
        Tool::Azinit => Some("AZLIN_AZINIT"),
        Tool::Sqld => Some("AZLIN_SQLD"),
        Tool::StateDir => Some("AZLIN_DEV_STATE"),
        _ => None,
    }
}

/// How a person at a terminal gets `tool`.
fn cli_hint(tool: Tool) -> &'static str {
    match tool {
        Tool::Azinit => "build it with `cargo build -p azinit --features dev`",
        Tool::VmImage => "build it with `azctl build --kernels`, or download the CI artifact",
        Tool::VmDisks => "build them with `azctl build --images` (Linux), or download the CI artifact",
        Tool::QemuX86 | Tool::QemuArm => "install QEMU",
        Tool::Sqld => "run `azctl build fetch`, or install `turso`",
        Tool::Node => "install Node.js",
        Tool::Wrangler => "install it with `npm install -g wrangler`",
        Tool::IrohRelay => "install it with `local/relay.sh up`",
        Tool::StateDir => "set a folder",
    }
}

/// `m` as the error the run reports.
pub fn missing(m: &Missing) -> anyhow::Error {
    let gui = from_gui();
    let message = match m {
        Missing::NotFound(t) if gui => format!(
            "AzCtl cannot find {}. Choose it under Settings > Local testing.",
            words(*t)
        ),
        Missing::SettingGone(t, p) if gui => format!(
            "AzCtl cannot find {} chosen under Settings > Local testing: {} is not there any more. Choose it again.",
            words(*t),
            p.display()
        ),
        Missing::NotFound(t) => {
            let var = variable(*t)
                .map(|v| format!(", or set {v}"))
                .unwrap_or_default();
            format!("{} not found: {}{var}", words(*t), cli_hint(*t))
        }
        Missing::SettingGone(t, p) => format!(
            "{} not found at {} ({})",
            words(*t),
            p.display(),
            variable(*t).unwrap_or("its setting")
        ),
    };
    out::err(out::NOT_CONFIGURED, message)
}

#[cfg(test)]
#[path = "localrun_tests.rs"]
mod tests;
