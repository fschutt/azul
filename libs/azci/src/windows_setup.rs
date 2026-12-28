//! `azci native server`: this Windows machine becomes a server of a network, with one line in a PowerShell of the administrator. The script does what the
//! system needs (`windows_setup.ps1`: the accounts, the folders, the firewall, the service that starts with the machine); then azci asks to join, and
//! a person accepts at the other machine.
//!
//! STATE: compiled, and no Windows machine has run it yet.

use std::{
    net::SocketAddr,
    process::{Command, Stdio},
};

const SCRIPT: &str = include_str!("windows_setup.ps1");
const USAGE: &str = "usage: azci native server --join NAME --at ID@IP:PORT [--name MACHINE] [--allow-programs MACHINE], and later azci native server or azci native server --undo";

/// What the person asked for.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Wanted {
    Undo,
    /// The machine is a server already: a newer program, new passwords, the same network.
    Again,
    Join { network: String, at: String, name: Option<String>, programs: Option<String> },
}

fn parse(args: &[&str]) -> Result<Wanted, String> {
    match args {
        [] => return Ok(Wanted::Again),
        ["--undo"] => return Ok(Wanted::Undo),
        _ => {}
    }
    let (mut network, mut at, mut name, mut programs) = (None, None, None, None);
    let mut args = args.iter();
    while let Some(flag) = args.next() {
        let value = args.next().filter(|value| !value.starts_with('-')).ok_or(USAGE)?.to_string();
        match *flag {
            "--join" => network = Some(value),
            "--at" => at = Some(value),
            "--name" => name = Some(value),
            "--allow-programs" => programs = Some(value),
            _ => return Err(USAGE.to_string()),
        }
    }
    let at = at.ok_or(USAGE)?;
    address(&at)?;
    Ok(Wanted::Join { network: network.ok_or(USAGE)?, at, name, programs })
}

/// The address of `ID@IP:PORT`: the firewall lets this one in beside the local network.
fn address(at: &str) -> Result<SocketAddr, String> {
    at.split_once('@').and_then(|(_, address)| address.parse().ok()).ok_or_else(|| format!("{at}: --at takes ID@IP:PORT, as azci network --json prints them on the other machine"))
}

pub fn command(args: &[&str]) -> Result<(), String> {
    let wanted = parse(args)?;
    if !cfg!(windows) {
        return Err("this sets up a Windows machine; on Linux: azci join NAME, and sudo azci native box".to_string());
    }
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut more = Vec::new();
    match &wanted {
        Wanted::Undo => more.push("-Undo".to_string()),
        Wanted::Again => {}
        Wanted::Join { at, .. } => more.extend(["-From".to_string(), address(at)?.ip().to_string(), "-Port".to_string(), crate::mesh::settings::LISTENER_PORT.to_string()]),
    }
    let root = std::env::var_os("ProgramData").map(std::path::PathBuf::from).ok_or("the variable ProgramData is not set")?.join("Azlin");
    run_script(&me, &more)?;
    let Wanted::Join { network, at, name, programs } = wanted else { return Ok(()) };
    // from here on azci speaks of the service: the same folders, and no task of its own, since the script made one
    let program = root.join("bin").join("azci.exe");
    let azci = |words: &[&str]| -> Result<(), String> {
        let mut command = Command::new(&program);
        command.args(words).env("AZCI_HOME", root.join("azci")).env("AZCI_NODE_HOME", root.join("node")).env("AZ_KEYRING", "file").env("AZCI_SERVICE", "off");
        let status = command.status().map_err(|e| format!("{}: {e}", program.display()))?;
        if status.success() { Ok(()) } else { Err(format!("azci {} ended with {status}", words.join(" "))) }
    };
    let mut join = vec!["join", network.as_str(), "--at", at.as_str(), "--firewall", "no"];
    if let Some(name) = &name {
        join.extend(["--name", name]);
    }
    azci(&join)?;
    if let Some(sender) = &programs {
        azci(&["native", "allow", "programs", sender])?;
    }
    crate::say("this machine is a server of the network now, also after a restart");
    Ok(())
}

/// Runs the script from a folder that only this administrator writes: the file could be exchanged before PowerShell reads it otherwise.
fn run_script(me: &std::path::Path, more: &[String]) -> Result<(), String> {
    let folder = std::env::temp_dir().join(format!("azci-setup-{}", crate::clock::now_ns()));
    std::fs::create_dir(&folder).map_err(|e| crate::fsio::io_error(&folder, &e))?;
    let file = folder.join("windows_setup.ps1");
    // PowerShell 5 reads a file without the mark as the old character set
    let done = std::fs::write(&file, format!("\u{feff}{SCRIPT}")).map_err(|e| crate::fsio::io_error(&file, &e)).and_then(|()| {
        let mut command = Command::new("powershell.exe");
        command.args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File"]).arg(&file).arg("-Exe").arg(me).args(more).stdin(Stdio::null());
        command.status().map_err(|e| format!("powershell.exe: {e}"))
    });
    // drop: a script that stays in the temporary folder of the administrator holds nothing secret
    let _ = std::fs::remove_dir_all(&folder);
    let status = done?;
    if status.success() { Ok(()) } else { Err("the machine was not set up: the lines above say why".to_string()) }
}

#[cfg(test)]
#[path = "windows_setup_test.rs"]
mod tests;
