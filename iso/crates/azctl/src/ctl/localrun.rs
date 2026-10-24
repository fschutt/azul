//! The local settings of this run, and what they resolve to on this machine.
//!
//! A GUI hands its settings with the run (`Io::with_local`): they are the whole truth, and the
//! process's variables do not reach them. The CLI is handed none: its variables are its settings
//! ([`LocalConfig::from_vars`]). What the settings leave open is found ([`crate::localcfg`]), and
//! what is found nowhere is a `not_configured` error in the words of whoever asked: a GUI's
//! names its settings page, the CLI's how to make the program or which variable sets it.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::localcfg::{
    self, LocalConfig, LocalReport, Missing, Need, OnDisk, Places, Role, Tool, ToolReport,
};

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

/// QEMU missing, in plain words with how to get it: the servers then run as processes.
pub const QEMU_MISSING: &str = "QEMU is not installed, so the servers cannot run as VMs here. Get it with Homebrew (brew install qemu) or your system's packages, or run the servers as processes.";

/// Why `program`, started as the part `what`, did not start: one that is not there with what it
/// is for and how to get it, else the system's words with its name.
pub fn spawn_error(what: &str, program: &std::ffi::OsStr, e: &std::io::Error) -> anyhow::Error {
    let shown = program.to_string_lossy();
    if e.kind() != std::io::ErrorKind::NotFound {
        return anyhow::anyhow!("{what} did not start ({shown}): {e}");
    }
    let name = Path::new(program)
        .file_name()
        .map_or_else(|| shown.to_string(), |n| n.to_string_lossy().into_owned());
    let how = match name.as_str() {
        n if n.starts_with("qemu-system") => QEMU_MISSING.to_string(),
        "sqld" => "sqld is not installed: install it, or keep the stack's built-in database (Local testing)".to_string(),
        "node" | "npx" | "npx.cmd" | "wrangler" => {
            "Node.js is not installed, and the Workers run with it: get it from nodejs.org or with Homebrew (brew install node)".to_string()
        }
        "iroh-relay" => "the relay program (iroh-relay) is not installed: local/relay.sh install, or choose it under Local testing".to_string(),
        other => format!("{other} is not found on this computer"),
    };
    out::err(out::NOT_CONFIGURED, format!("{what} did not start: {how}"))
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
        Tool::AzDrive => "AzDrive",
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
        Tool::QemuX86 | Tool::QemuArm => "install it with Homebrew (brew install qemu) or your system's qemu package",
        Tool::Sqld => {
            "install sqld (on x86-64 Linux `azctl build fetch --only sqld`), or keep the built-in database: unset AZLIN_DEV_DB"
        }
        Tool::Node => "install Node.js",
        Tool::Wrangler => "install it with `npm install -g wrangler`",
        Tool::IrohRelay => "install it with `local/relay.sh install` (cargo install iroh-relay --features server)",
        Tool::AzDrive => "build it in the azul checkout, or pass --azul",
        Tool::StateDir => "set a folder",
    }
}

/// `m` as the error the run reports.
pub fn missing(m: &Missing) -> anyhow::Error {
    let gui = from_gui();
    let message = match m {
        Missing::NotFound(Tool::QemuArm | Tool::QemuX86) if gui => QEMU_MISSING.to_string(),
        // sqld is a choice: the built-in database needs nothing
        Missing::NotFound(Tool::Sqld) if gui => format!(
            "AzCtl cannot find {}. Choose it under Settings > Local testing, or use the built-in database there.",
            words(Tool::Sqld)
        ),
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

/// The settings of this run as a settings page shows them: every program and folder with what
/// is used, where else it was looked for and its version, when a start needs it, and what the
/// checks refuse. It runs each used program's `--version` (a few seconds at most each).
pub fn report() -> LocalReport {
    let cfg = settings();
    let places = places();
    let native = super::vm::Target::native();
    let vm_tool = cfg
        .vms
        .profile
        .as_deref()
        .and_then(|p| super::vm::Target::parse(p).ok())
        .unwrap_or(native)
        .qemu_tool();
    let items = Tool::ALL
        .into_iter()
        .map(|tool| {
            let used = localcfg::resolve(tool, &cfg, &places, &OnDisk).ok();
            let version = used.as_ref().and_then(|c| version_of(tool, &c.path));
            ToolReport {
                tool,
                candidates: localcfg::candidates(tool, &cfg, &places, &OnDisk),
                used,
                version,
                need: match tool {
                    // azctl runs a process-mode node itself: a node program is a choice
                    Tool::Azinit => Need::Optional,
                    Tool::VmImage | Tool::VmDisks => Need::Vms,
                    Tool::QemuX86 | Tool::QemuArm if tool == vm_tool => Need::Vms,
                    Tool::QemuX86 | Tool::QemuArm | Tool::Node | Tool::Wrangler | Tool::AzDrive => {
                        Need::Optional
                    }
                    Tool::IrohRelay if cfg.services.on(Role::Relay) => Need::Always,
                    Tool::IrohRelay => Need::Optional,
                    Tool::Sqld if cfg.db.engine() == crate::localcfg::DbEngine::Sqld => {
                        Need::Always
                    }
                    Tool::Sqld => Need::Optional,
                    Tool::StateDir => Need::Always,
                },
            }
        })
        .collect();
    let mut problems = cfg.check_paths(&OnDisk);
    problems.extend(cfg.check());
    if let Some(p) = cfg.vms.profile.as_deref() {
        if super::vm::Target::parse(p).is_err() {
            problems.push(localcfg::Problem {
                field: "vms.profile".to_string(),
                message: format!("{p} is not a VM profile"),
            });
        }
    }
    LocalReport {
        items,
        problems,
        vm_profiles: super::vm::Target::names()
            .into_iter()
            .map(String::from)
            .collect(),
    }
}

/// The report as a person at a terminal reads it: a line per program or folder, then the
/// problems.
pub fn report_text(r: &LocalReport) -> String {
    let mut t = String::new();
    for i in &r.items {
        let used = i.used.as_ref().map_or_else(
            || "not found".to_string(),
            |c| format!("{} ({:?})", c.path.display(), c.source),
        );
        let version = i
            .version
            .as_deref()
            .map(|v| format!(", {v}"))
            .unwrap_or_default();
        t.push_str(&format!("{:<11} {used}{version}\n", i.tool.key()));
    }
    for p in &r.problems {
        t.push_str(&format!("problem: {}: {}\n", p.field, p.message));
    }
    t
}

/// What `path`, a `tool`, says of its version: a program's first line of `--version` (it may
/// take 3 s, then it is stopped), a built image's manifest.
fn version_of(tool: Tool, path: &Path) -> Option<String> {
    match tool {
        Tool::VmImage => {
            let dir = if path.is_dir() { path } else { path.parent()? };
            let m: serde_json::Value =
                serde_json::from_slice(&std::fs::read(dir.join("manifest.json")).ok()?).ok()?;
            m["version"].as_str().map(str::to_string)
        }
        // AzDrive is a window: it is not started to ask its version
        Tool::VmDisks | Tool::StateDir | Tool::AzDrive => None,
        _ => program_version(path),
    }
}

/// The first line `program --version` prints, at most 80 characters.
fn program_version(program: &Path) -> Option<String> {
    let mut child = crate::ctx::command(program)
        .arg("--version")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .ok()?;
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
    let mut text = String::new();
    child.stdout.take()?.read_to_string(&mut text).ok()?;
    text.lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .map(|l| l.chars().take(80).collect())
}

#[cfg(test)]
#[path = "localrun_tests.rs"]
mod tests;
