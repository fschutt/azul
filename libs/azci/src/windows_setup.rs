//! `azci native server`: this Windows machine becomes a server of a network, with one line in a PowerShell of the administrator. The script does what the
//! system needs (`windows_setup.ps1`: the accounts, the folders, the firewall, the service that starts with the machine); then azci asks to join, and
//! a person accepts at the other machine. The service starts last, when the machine is a member.

use std::{
    io::{BufRead, IsTerminal, Read},
    net::SocketAddr,
    process::{Command, Stdio},
    time::Duration,
};

use crate::{
    defender_set::{self, Choice},
    machine_check::{self, Door, Facts, Level, Switch, Way},
};

const CLOSE: &str = include_str!("windows_close.ps1");
const CLOSE_TIME: Duration = Duration::from_secs(120);
const MOST_ANSWER: u64 = 64 * 1024;
const SCRIPT: &str = include_str!("windows_setup.ps1");
const USAGE: &str = "usage: azci native server --join NAME --at IP[:PORT] [--id SHORT] [--name MACHINE] [--allow-programs MACHINE] [--folder D:\\azci], and later azci native server, azci native server --close rdp, azci native server --defender full|jobs-left-out, or azci native server --undo";

/// What the person asked for.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Wanted {
    Undo,
    /// The machine is a server already: a newer program, new passwords, the same network.
    Again,
    /// One way in is closed in the firewall, after a yes.
    Close(Remote),
    /// What Defender does with the folder of the jobs.
    Defender(Choice),
    Join { network: String, at: String, id: Option<String>, name: Option<String>, programs: Option<String>, folder: Option<String> },
}

/// A way in for remote work that azci does not need.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Remote {
    Rdp,
    WinRm,
}

impl Remote {
    fn of(word: &str) -> Option<Remote> {
        match word {
            "rdp" => Some(Remote::Rdp),
            "winrm" => Some(Remote::WinRm),
            _ => None,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Remote::Rdp => "Remote Desktop",
            Remote::WinRm => "WinRM",
        }
    }

    fn door(self, facts: &Facts) -> Option<Door> {
        match self {
            Remote::Rdp => facts.rdp,
            Remote::WinRm => facts.winrm,
        }
    }

    fn may_close(self, facts: &Facts) -> May {
        let (way, in_use) = match self {
            Remote::Rdp => (Way::Rdp, facts.rdp_in_use),
            Remote::WinRm => (Way::WinRm, facts.winrm_in_use),
        };
        match (self.door(facts), in_use) {
            (None, _) => May::NotKnown,
            (Some(Door::Off | Door::Closed), _) => May::ClosedAlready,
            // named addresses were let in by somebody on purpose
            (Some(Door::Some), _) => May::NamedOnly,
            (Some(Door::Open), _) if facts.came == Some(way) => May::InUse,
            (Some(Door::Open), Some(Switch::On)) => May::InUse,
            (Some(Door::Open), Some(Switch::Off)) if facts.came.is_some() => May::Yes,
            // who is signed in, or how this person came in, is not known: closing it could shut the person out
            (Some(Door::Open), Some(Switch::Off) | None) => May::NotKnown,
        }
    }
}

/// Whether a way in may be closed, before the person is asked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use]
enum May {
    Yes,
    ClosedAlready,
    NamedOnly,
    InUse,
    NotKnown,
}

fn parse(args: &[&str]) -> Result<Wanted, String> {
    match args {
        [] => return Ok(Wanted::Again),
        ["--undo"] => return Ok(Wanted::Undo),
        ["--close", word] => return Remote::of(word).map(Wanted::Close).ok_or_else(|| format!("{word:?}: azci closes rdp or winrm")),
        ["--defender", word] => return Choice::of(word).map(Wanted::Defender).ok_or_else(|| format!("{word:?}: Defender looks at every file (full), or leaves the folder of the jobs out (jobs-left-out)")),
        _ => {}
    }
    let (mut network, mut at, mut id, mut name, mut programs, mut folder) = (None, None, None, None, None, None);
    let mut args = args.iter();
    while let Some(flag) = args.next() {
        let value = args.next().filter(|value| !value.starts_with('-')).ok_or(USAGE)?.to_string();
        match *flag {
            "--join" => network = Some(value),
            "--at" => at = Some(value),
            "--id" => id = Some(value),
            "--name" => name = Some(value),
            "--allow-programs" => programs = Some(value),
            "--folder" => folder = Some(value),
            _ => return Err(USAGE.to_string()),
        }
    }
    let at = at.ok_or(USAGE)?;
    address(&at)?;
    Ok(Wanted::Join { network: network.ok_or(USAGE)?, at, id, name, programs, folder })
}

/// The address of `--at`: the firewall lets this one in beside the local network.
#[cfg(feature = "mesh")]
fn address(at: &str) -> Result<SocketAddr, String> {
    crate::mesh::net::network::address_of(at)
}

#[cfg(not(feature = "mesh"))]
fn address(_at: &str) -> Result<SocketAddr, String> {
    Err("this build of azci has no network".to_string())
}

pub fn command(args: &[&str]) -> Result<(), String> {
    let wanted = parse(args)?;
    if !cfg!(windows) {
        return Err("this sets up a Windows machine; on Linux: azci join NAME, and sudo azci native box".to_string());
    }
    if let Wanted::Close(remote) = wanted {
        return close(remote);
    }
    if let Wanted::Defender(choice) = wanted {
        return defender_set::choose(choice);
    }
    // first, since the set-up forgets with its last step where the folder is
    let defender = if wanted == Wanted::Undo { defender_set::undo() } else { Ok(()) };
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut more = Vec::new();
    match &wanted {
        Wanted::Undo => more.push("-Undo".to_string()),
        Wanted::Again | Wanted::Close(_) | Wanted::Defender(_) => {}
        Wanted::Join { at, .. } => more.extend(["-From".to_string(), address(at)?.ip().to_string(), "-Port".to_string(), crate::mesh::settings::LISTENER_PORT.to_string(), "-Later".to_string()]),
    }
    let root = match &wanted {
        Wanted::Join { folder: Some(folder), .. } => std::path::PathBuf::from(folder),
        Wanted::Join { folder: None, .. } | Wanted::Undo | Wanted::Again | Wanted::Close(_) | Wanted::Defender(_) => std::env::var_os("ProgramData").map(std::path::PathBuf::from).ok_or("the variable ProgramData is not set")?.join("Azlin"),
    };
    if matches!(wanted, Wanted::Join { .. }) {
        // the script refuses it when the service of this machine has another folder already
        more.extend(["-Folder".to_string(), root.display().to_string()]);
    }
    let done = run_script(&me, &more);
    // the script printed its own reasons, so the one of Defender is the one to give back
    defender?;
    done?;
    let Wanted::Join { network, at, id, name, programs, folder: _ } = wanted else { return Ok(()) };
    // from here on azci speaks of the service: the same folders, and no task of its own, since the script made one
    let program = root.join("bin").join("azci.exe");
    let azci = |words: &[&str]| -> Result<(), String> {
        let mut command = Command::new(&program);
        command.args(words).env("AZCI_HOME", root.join("azci")).env("AZCI_NODE_HOME", root.join("node")).env("AZ_KEYRING", "file").env("AZCI_SERVICE", "off");
        let status = command.status().map_err(|e| format!("{}: {e}", program.display()))?;
        if status.success() { Ok(()) } else { Err(format!("azci {} ended with {status}", words.join(" "))) }
    };
    let mut join = vec!["join", network.as_str(), "--at", at.as_str(), "--firewall", "no"];
    if let Some(id) = &id {
        join.extend(["--id", id]);
    }
    if let Some(name) = &name {
        join.extend(["--name", name]);
    }
    azci(&join)?;
    if let Some(sender) = &programs {
        azci(&["native", "allow", "programs", sender])?;
    }
    run_script(&me, &["-Start".to_string()])?;
    crate::say("this machine is a server of the network now, also after a restart");
    look_around();
    Ok(())
}

/// What is worth a look on the machine, and one key press for each way in that is open to everybody. The machine is a server already, so an error here
/// is printed and the set-up still counts as done.
fn look_around() {
    let facts = match machine_check::here() {
        Ok(facts) => facts,
        Err(why) => return eprintln!("AzCI: the check of the machine: {why}"),
    };
    for finding in machine_check::judge(&facts, &[]).iter().filter(|finding| finding.level != Level::Fine) {
        crate::say(&finding.to_string());
    }
    for remote in [Remote::Rdp, Remote::WinRm] {
        if remote.may_close(&facts) == May::Yes && std::io::stdin().is_terminal() {
            if let Err(why) = ask_and_close(remote) {
                eprintln!("AzCI: {why}");
            }
        }
    }
}

fn close(remote: Remote) -> Result<(), String> {
    let name = remote.name();
    match remote.may_close(&machine_check::here()?) {
        May::Yes => ask_and_close(remote),
        May::ClosedAlready => {
            crate::say(&format!("{name} is closed already"));
            Ok(())
        }
        May::NamedOnly => Err(format!("{name} is open for named addresses only, which somebody set here: nothing was changed")),
        May::InUse => Err(format!("somebody is signed in over {name} now: come in another way first. Nothing was changed")),
        May::NotKnown => Err(format!("whether {name} is open and who uses it is not known: nothing was changed. Try again in a PowerShell that was started as administrator")),
    }
}

/// A yes is a typed y; the end of the input and everything else is a no.
pub(crate) fn is_yes(line: &str) -> bool {
    matches!(line.trim(), "y" | "Y" | "yes" | "Yes")
}

fn ask_and_close(remote: Remote) -> Result<(), String> {
    let name = remote.name();
    if !std::io::stdin().is_terminal() {
        return Err(format!("{name} is closed after a yes at the keyboard only: nothing was changed"));
    }
    crate::say(&format!("Close {name} in the firewall of this machine? y or n"));
    let mut line = String::new();
    std::io::stdin().lock().take(16).read_line(&mut line).map_err(|e| e.to_string())?;
    if !is_yes(&line) {
        crate::say(&format!("{name} stays open"));
        return Ok(());
    }
    let ports: &str = match remote {
        Remote::Rdp => "3389",
        Remote::WinRm => "5985,5986",
    };
    let answer = powershell(CLOSE, &["-Port", ports], CLOSE_TIME)?;
    match remote.door(&machine_check::here()?) {
        Some(Door::Off | Door::Closed) => {
            let rules: Vec<&str> = answer.lines().filter_map(|line| line.trim().strip_prefix("AZ-closed=")).collect();
            crate::say(&format!("{name} is closed. To open it again: {}", rules.iter().map(|rule| format!("Enable-NetFirewallRule -Name '{rule}'")).collect::<Vec<String>>().join("; ")));
            Ok(())
        }
        Some(Door::Some | Door::Open) | None => Err(format!("{name} is not closed: another rule of the firewall lets people in. Look at them with wf.msc")),
    }
}

/// Runs a script and gives what it printed. The script goes in as a file, since PowerShell cuts long command lines.
pub(crate) fn powershell(script: &str, more: &[&str], limit: Duration) -> Result<String, String> {
    let more: Vec<String> = more.iter().map(ToString::to_string).collect();
    with_script(script, |file| {
        // `-Command` and not `-File`: a list like 1,2 is one word for `-File`
        let line = format!("& '{}' {}", file.display().to_string().replace('\'', "''"), more.join(" "));
        let mut child = Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", &line])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .map_err(|e| format!("powershell.exe: {e}"))?;
        let out = child.stdout.take().ok_or("powershell.exe has no output")?;
        let reader = std::thread::spawn(move || {
            let mut bytes = Vec::new();
            out.take(MOST_ANSWER).read_to_end(&mut bytes).map(|_| bytes)
        });
        let end = std::time::Instant::now() + limit;
        let status = loop {
            if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
                break status;
            }
            if std::time::Instant::now() > end {
                child.kill().map_err(|e| format!("powershell.exe does not end: {e}"))?;
                child.wait().map_err(|e| e.to_string())?;
                return Err(format!("PowerShell gave no answer in {} seconds", limit.as_secs()));
            }
            std::thread::sleep(Duration::from_millis(50));
        };
        let bytes = reader.join().map_err(|_| "the answer of PowerShell was not read")?.map_err(|e| e.to_string())?;
        if !status.success() {
            return Err(format!("PowerShell ended with {status}"));
        }
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    })
}

/// Gives `run` the script as a file in a folder that only this person writes: the file could be exchanged before PowerShell reads it otherwise.
fn with_script<T>(script: &str, run: impl FnOnce(&std::path::Path) -> Result<T, String>) -> Result<T, String> {
    let folder = std::env::temp_dir().join(format!("azci-setup-{}", crate::clock::now_ns()));
    std::fs::create_dir(&folder).map_err(|e| crate::fsio::io_error(&folder, &e))?;
    let file = folder.join("azci.ps1");
    // PowerShell 5 reads a file without the mark as the old character set
    let done = std::fs::write(&file, format!("\u{feff}{script}")).map_err(|e| crate::fsio::io_error(&file, &e)).and_then(|()| run(&file));
    // drop: a script that stays in the temporary folder of the person has no secret in it
    let _ = std::fs::remove_dir_all(&folder);
    done
}

fn run_script(me: &std::path::Path, more: &[String]) -> Result<(), String> {
    let status = with_script(SCRIPT, |file| {
        let mut command = Command::new("powershell.exe");
        command.args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File"]).arg(file).arg("-Exe").arg(me).args(more).stdin(Stdio::null());
        command.status().map_err(|e| format!("powershell.exe: {e}"))
    })?;
    if status.success() { Ok(()) } else { Err("the machine was not set up: the lines above say why".to_string()) }
}

#[cfg(test)]
#[path = "windows_setup_test.rs"]
mod tests;
