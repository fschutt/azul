//! The listener of a machine as a service: the part of azci that takes the jobs of the machines of the network and the requests to
//! join, kept running by the system (a systemd user unit, a launchd agent or a scheduled task) so that a person never starts it.
//!
//! `azci join` and `azci network create` write the unit on this machine once the machine is in a
//! network, and `azci uninstall` takes it away. The unit runs the hidden `azci __serve`, which waits until the machine has a
//! network and then serves on the one fixed UDP port (`[mesh] port` of `ci.toml`, [`settings::LISTENER_PORT`] when it says none).
//! While it serves it renews the file `listening` of the mesh folder every [`BEAT_S`] seconds; `azci status` and `azci list` read
//! that file to say whether the listener runs and on which port.
//!
//! Every function takes the paths and the way to run commands as arguments, so a test reads the unit and the lines without
//! installing anything.
//!
//! The firewall of the machine is the listener's business, too: `install`, `join`, `network create` and `set port` open the one
//! UDP port to the local network, and `remove --service` closes it (`firewall.rs`).

use crate::fsio::write_private;
use std::path::{Path, PathBuf};

use serde_json::json;

use crate::{
    clock::now_s,
    fsio::read_capped,
    job::Store,
    service::{self, Ask, Manager, Run, Unit},
};

use super::{
    firewall::{self, Mode},
    net::{
        members,
        network::Unnamed,
        util::Home,
    },
    settings,
};

/// The name of the unit, the label of the agent and the name of the task.
pub const UNIT_NAME: &str = "azci-listener";
/// The command that takes the service away, as the lines of `install` and `status` print it.
pub const REMOVE_WORD: &str = "azci uninstall";
/// The listener renews its file this often, in seconds.
pub const BEAT_S: u64 = 15;
/// A file that was renewed within this many seconds says the listener runs.
const FRESH_S: u64 = 3 * BEAT_S;
const MOST_BEAT_BYTES: usize = 1024;
/// The bytes of the reason in there.
const MOST_WHY: usize = 600;
/// The hidden word the unit runs.
pub const HIDDEN_WORD: &str = "__serve";

/// Whom a listener that runs lets in.
#[must_use]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LetsIn {
    /// The members of its network.
    Members,
    /// It cannot read the list of the members, and why.
    Nobody(String),
}

impl LetsIn {
    pub fn trouble(&self) -> Option<&str> {
        match self {
            LetsIn::Members => None,
            LetsIn::Nobody(why) => Some(why),
        }
    }
}

/// What the listener writes into the file `listening`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Beat {
    pub port: u16,
    pub pid: u32,
    pub at: u64,
    pub lets_in: LetsIn,
}

impl Beat {
    pub fn to_text(&self) -> String {
        let closed = self.lets_in.trouble().map_or(String::new(), |why| {
            let line: String = why.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
            format!("nobody={}\n", crate::textfmt::cut_bytes(&line, MOST_WHY))
        });
        format!("port={}\npid={}\nat={}\n{closed}", self.port, self.pid, self.at)
    }

    pub fn parse(text: &str) -> Option<Beat> {
        let (mut port, mut pid, mut at, mut lets_in) = (None, None, None, LetsIn::Members);
        for line in text.lines() {
            match line.split_once('=') {
                Some(("port", value)) => port = value.parse().ok(),
                Some(("pid", value)) => pid = value.parse().ok(),
                Some(("at", value)) => at = value.parse().ok(),
                Some(("nobody", why)) => lets_in = LetsIn::Nobody(why.to_string()),
                _ => {}
            }
        }
        Some(Beat { port: port?, pid: pid?, at: at?, lets_in })
    }

    /// Whether it was renewed within [`FRESH_S`] seconds of `now`.
    pub fn fresh(&self, now: u64) -> bool {
        now.abs_diff(self.at) <= FRESH_S
    }
}

/// Renews the file of the listener: this process serves on `port`.
pub fn write_beat(home: &Home, port: u16, lets_in: &LetsIn) -> Result<(), String> {
    write_private(&home.listening_file(), Beat { port, pid: std::process::id(), at: now_s(), lets_in: lets_in.clone() }.to_text().as_bytes())
}

/// The listener stopped: its file goes.
pub fn clear_beat(home: &Home) {
    let _ = std::fs::remove_file(home.listening_file());
}

/// The port the listener serves on, when its file was renewed lately.
pub fn running_port(home: &Home, now: u64) -> Option<u16> {
    beat_of(home, now).map(|beat| beat.port)
}

/// The last sign of life of the listener, when it is not old.
fn beat_of(home: &Home, now: u64) -> Option<Beat> {
    let bytes = read_capped(&home.listening_file(), MOST_BEAT_BYTES).ok()?;
    Beat::parse(&String::from_utf8_lossy(&bytes)).filter(|beat| beat.fresh(now))
}

/// Whether this machine is in a network (it has a list of members).
pub fn has_network(home: &Home) -> bool {
    matches!(members::load(home), Ok(Some(_)))
}

/// The unit of the listener: the program with the hidden word, in the folder of the jobs, with the folders the person's own
/// commands use.
pub fn unit_of(exe: &Path, store: &Store, node_dir: &Path) -> Unit {
    Unit {
        name: UNIT_NAME.to_string(),
        program: exe.to_path_buf(),
        args: vec![HIDDEN_WORD.to_string()],
        folder: store.root.clone(),
        env: service::env_for(store, node_dir),
        about: "azci listener: takes the jobs of the machines of this network".to_string(),
    }
}

/// Where the listener is installed and what is around it.
pub struct Env<'a> {
    pub manager: Manager,
    /// The home folder of the user: the unit files are below it.
    pub user_home: &'a Path,
    pub store: &'a Store,
    pub home: &'a Home,
    /// The name of the user, for the command that starts the service at boot.
    pub user: Option<&'a str>,
}

/// The one line `install` prints: what was installed, the port, and the command that removes it.
pub fn installed_line(manager: Manager, unit: &Unit, port: u16) -> String {
    let starts = match manager {
        Manager::Systemd => "",
        Manager::Launchd | Manager::Schtasks => ", and starts when you log in",
    };
    format!("installed the {} {}: this machine takes jobs from the machines of its network on UDP port {port}{starts}; remove it with: {REMOVE_WORD}", manager.word(), unit.name)
}

/// What `install` did.
#[derive(Debug, PartialEq, Eq)]
pub struct Installed {
    pub line: String,
    pub port: u16,
    pub file: Option<PathBuf>,
    /// The `Next:` lines: what is still to do for the listener to serve.
    pub next: Vec<String>,
    /// What the firewall of the machine does with the port.
    pub firewall: Option<firewall::Report>,
}

impl Installed {
    pub fn json(&self, manager: Manager, unit: &Unit) -> String {
        json!({
            "v": 1, "ok": true, "kind": "listener", "manager": manager.word(), "unit": unit.name, "port": self.port,
            "file": self.file.as_ref().map(|f| f.display().to_string()), "remove": REMOVE_WORD, "next": self.next,
            "firewall": self.firewall.as_ref().map(firewall::Report::json),
        })
        .to_string()
    }
}

/// Whether the user's units start at boot: `Some(false)` when systemd says the user does not linger.
fn lingers(ask: Ask, user: &str) -> Option<bool> {
    let said = ask(&["loginctl".to_string(), "show-user".to_string(), user.to_string(), "-p".to_string(), "Linger".to_string()]).ok()?;
    match said.trim() {
        "Linger=yes" => Some(true),
        "Linger=no" => Some(false),
        _ => None,
    }
}

/// Writes the unit and starts it. A rerun rewrites the file and restarts the service.
pub fn install(env: &Env, unit: &Unit, run: Run, ask: Ask) -> Result<Installed, String> {
    std::fs::create_dir_all(&env.store.root).map_err(|e| format!("{}: {e}", env.store.root.display()))?;
    let file = service::install(env.manager, env.user_home, unit, run)?;
    let port = settings::load(env.store).listener_port();
    let mut line = installed_line(env.manager, unit, port);
    let mut next = Vec::new();
    if !has_network(env.home) {
        next.push("Next: azci network create (on the first machine of the network) or azci join (on a machine that joins one)".to_string());
    }
    if env.manager == Manager::Systemd {
        if let Some(user) = env.user {
            if lingers(ask, user) == Some(false) {
                let enable = ["loginctl".to_string(), "enable-linger".to_string(), user.to_string()];
                match run(&enable) {
                    Ok(()) => line.push_str(&format!("; ran loginctl enable-linger {user}, so the service starts at boot, before a login (undo: loginctl disable-linger {user})")),
                    Err(_) => next.push(format!("Next: loginctl enable-linger {user}   (the service then starts at boot, before a login; undo: loginctl disable-linger {user})")),
                }
            }
        }
    }
    Ok(Installed { line, port, file, next, firewall: None })
}

/// Stops the service and removes its file and the file `listening`. A machine with no listener service says so.
pub fn remove(env: &Env, unit: &Unit, run: Run, ask: Ask) -> Result<String, String> {
    if !service::is_installed(env.manager, env.user_home, unit, ask) {
        clear_beat(env.home);
        return Ok("no listener service is installed on this machine".to_string());
    }
    service::remove(env.manager, env.user_home, unit, run)?;
    clear_beat(env.home);
    Ok(format!("removed the {} {}; the machines of the network cannot send jobs here until `azci network create NAME` or `azci join NAME` is run again", env.manager.word(), unit.name))
}

/// What the machine says about its listener.
#[derive(Debug, PartialEq, Eq)]
pub struct State {
    pub installed: bool,
    /// The port it serves on, when it runs.
    pub running: Option<u16>,
    pub lets_in: LetsIn,
    /// Installed, and the machine is in no network yet.
    pub waiting: bool,
    /// The port of `ci.toml` (or the default).
    pub port: u16,
}

pub fn state(env: &Env, unit: &Unit, ask: Ask, now: u64) -> State {
    let installed = service::is_installed(env.manager, env.user_home, unit, ask);
    let beat = beat_of(env.home, now);
    let running = beat.as_ref().map(|beat| beat.port);
    State { installed, running, lets_in: beat.map_or(LetsIn::Members, |beat| beat.lets_in), waiting: installed && running.is_none() && matches!((members::load(env.home), Unnamed::of(env.home)), (Ok(None), Ok(Unnamed::Nothing))), port: settings::load(env.store).listener_port() }
}

/// The line `azci status` prints for the listener.
pub fn status_line(manager: Manager, unit: &Unit, state: &State) -> String {
    let what = format!("{} {}", manager.word(), unit.name);
    match (state.installed, state.running) {
        (_, Some(port)) => match &state.lets_in {
            LetsIn::Members => format!("listener: running on UDP port {port} ({what}); remove it with: {REMOVE_WORD}"),
            LetsIn::Nobody(why) => format!("listener: running on UDP port {port} ({what}) and letting nobody in: {why}. `azci join NAME` starts it again; remove it with: {REMOVE_WORD}"),
        },
        (true, None) if state.waiting => format!("listener: installed ({what}), waiting for a network: azci network create, or azci join; it then serves on UDP port {}", state.port),
        (true, None) => format!("listener: installed ({what}) but not running; `azci join NAME` starts it again, UDP port {}; remove it with: {REMOVE_WORD}", state.port),
        (false, None) => "listener: not installed; `azci network create NAME` or `azci join NAME` makes this machine take the jobs of its network".to_string(),
    }
}

// ---------------------------------------------------------------------------------------------------------------
// this machine, for real

fn user_home() -> Result<PathBuf, String> {
    crate::nodehome::home_folder().ok_or_else(|| "no home folder".to_string())
}

fn user_name() -> Option<String> {
    std::env::var("USER").or_else(|_| std::env::var("LOGNAME")).ok().filter(|u| !u.is_empty())
}

/// The service manager of this machine; `None` on a system without one, and when `AZCI_SERVICE=off` says the person wants no service
/// made (a test bed, a machine where units are written by hand).
pub(crate) fn manager_here() -> Option<Manager> {
    if std::env::var("AZCI_SERVICE").is_ok_and(|v| v == "off") {
        return None;
    }
    service::manager_here()
}

/// The program a unit runs: the file the caller names, else the file that runs now. `update` names the file it replaced,
/// because the process that replaced it reaches that file as `azci.prev` from then on.
fn program_of(named: Option<&Path>, running: std::io::Result<PathBuf>) -> Result<PathBuf, String> {
    match named {
        Some(path) => Ok(path.to_path_buf()),
        None => running.map_err(|e| e.to_string()),
    }
}

/// The listener of this machine: what it is made of, and then what the caller does with it.
fn with_here<T>(store: &Store, what: impl FnOnce(&Env, &Unit) -> Result<T, String>) -> Result<T, String> {
    with_program(store, None, what)
}

/// The listener of this machine as the program `named` runs it, or as the file that runs now when `named` is `None`.
fn with_program<T>(store: &Store, named: Option<&Path>, what: impl FnOnce(&Env, &Unit) -> Result<T, String>) -> Result<T, String> {
    let manager = manager_here().ok_or("no service manager here, or AZCI_SERVICE=off")?;
    let home = Home::open()?;
    let user_home = user_home()?;
    let user = user_name();
    let exe = program_of(named, std::env::current_exe())?;
    let node_dir = crate::nodehome::node_dir()?;
    let unit = unit_of(&exe, store, &node_dir);
    let env = Env { manager, user_home: &user_home, store, home: &home, user: user.as_deref() };
    what(&env, &unit)
}

/// Opens the port in the firewall of this machine and adds what the firewall says to the lines of the install.
fn with_firewall(env: &Env, unit: &Unit, done: &mut Installed, mode: Mode) {
    let sys = firewall::Sys::here(env.home, &unit.program);
    let report = firewall::open(&sys, done.port, mode, &mut firewall::confirm_on_terminal);
    done.next.extend(report.lines.iter().map(|line| format!("Next: {line}")));
    done.firewall = Some(report);
}

/// Installs and starts the listener of this machine, and opens its port in the firewall as `mode` says.
pub fn install_here(store: &Store, mode: Mode) -> Result<(Installed, Manager, Unit), String> {
    with_here(store, |env, unit| {
        let mut done = install(env, unit, &mut service::run_for_real, &mut service::ask_for_real)?;
        with_firewall(env, unit, &mut done, mode);
        Ok((done, env.manager, unit.clone()))
    })
}

/// `azci __install-service [--print] [--json] [--firewall ask|yes|no]` on this machine: what a machine that was installed over ssh runs.
pub fn install_command(store: &Store, args: &[String]) -> Result<u8, String> {
    let mut args = args.to_vec();
    let mode = firewall::take_mode(&mut args)?;
    let (mut json_out, mut print) = (false, false);
    for arg in &args {
        match arg.as_str() {
            "--json" => json_out = true,
            "--print" => print = true,
            other => return Err(format!("usage: azci __install-service [--print] [--json] [--firewall ask|yes|no]; not {other:?}")),
        }
    }
    if print {
        return with_here(store, |env, unit| {
            crate::say(service::unit_text(env.manager, unit).trim_end());
            Ok(0)
        });
    }
    let (done, manager, unit) = install_here(store, mode).map_err(|why| format!("{why}\nNext: azci mesh serve runs the listener in this terminal"))?;
    if json_out {
        crate::say(&done.json(manager, &unit));
    } else {
        crate::say(&done.line);
        for line in &done.next {
            crate::say(line);
        }
    }
    Ok(0)
}

/// `azci uninstall [--json] [--firewall ask|yes|no]`: the service goes, and the rule of its port in the firewall.
pub fn remove_command(store: &Store, json_out: bool, args: &[String]) -> Result<u8, String> {
    let mut args = args.to_vec();
    let mode = firewall::take_mode(&mut args)?;
    if let Some(extra) = args.first() {
        return Err(format!("`azci uninstall` takes --json, --watcher and --firewall ask|yes|no, not {extra:?}"));
    }
    let (line, closed) = with_here(store, |env, unit| {
        let line = remove(env, unit, &mut service::run_for_real, &mut service::ask_for_real)?;
        let sys = firewall::Sys::here(env.home, &unit.program);
        Ok((line, firewall::close(&sys, mode, &mut firewall::confirm_on_terminal)))
    })?;
    if json_out {
        crate::say_json(&json!({"v": 1, "ok": true, "kind": "listener", "removed": line.starts_with("removed").then_some(UNIT_NAME), "firewall": closed.json()}));
    } else {
        crate::say(&line);
        for line in &closed.lines {
            crate::say(&if closed.level == firewall::Level::Blocked { format!("Next: {line}") } else { line.clone() });
        }
    }
    Ok(0)
}

/// What the file `listening` says when no service manager is there to ask (or `AZCI_SERVICE=off`): a listener that a person started
/// by hand with `__serve`.
fn by_hand(store: &Store) -> Option<State> {
    let home = Home::open().ok()?;
    let beat = beat_of(&home, now_s())?;
    Some(State { installed: false, running: Some(beat.port), lets_in: beat.lets_in, waiting: false, port: settings::load(store).listener_port() })
}

/// The line of `azci status` for the listener; `None` on a system without a service manager, and, with `quiet_if_absent`, when
/// no listener is installed.
pub fn status_text(store: &Store, quiet_if_absent: bool) -> Option<String> {
    let line = with_here(store, |env, unit| {
        let st = state(env, unit, &mut service::ask_for_real, now_s());
        if quiet_if_absent && !st.installed && st.running.is_none() {
            return Ok(None);
        }
        let mut text = status_line(env.manager, unit, &st);
        if st.installed || st.running.is_some() {
            let sys = firewall::Sys::here(env.home, &unit.program);
            text.push('\n');
            text.push_str(&firewall::check(&sys, st.port).lines.join("\n"));
        }
        Ok(Some(text))
    });
    match line {
        Ok(line) => line,
        Err(_) => by_hand(store).and_then(|st| Some((st.running?, st.lets_in))).map(|(port, lets_in)| {
            let closed = lets_in.trouble().map_or(String::new(), |why| format!(", letting nobody in: {why}"));
            format!("listener: running on UDP port {port}, started by hand (no service installed){closed}")
        }),
    }
}

/// Whether the listener of this machine is installed, and its port when it runs: what `azci list` shows beside this machine.
pub fn listed(store: &Store) -> Option<State> {
    with_here(store, |env, unit| Ok(state(env, unit, &mut service::ask_for_real, now_s()))).ok().or_else(|| by_hand(store))
}

/// What the firewall does with the port of the listener, for `azci status --json`; `None` when no listener is installed.
pub fn firewall_json(store: &Store) -> Option<serde_json::Value> {
    with_here(store, |env, unit| {
        let st = state(env, unit, &mut service::ask_for_real, now_s());
        if !st.installed && st.running.is_none() {
            return Ok(None);
        }
        let sys = firewall::Sys::here(env.home, &unit.program);
        Ok(Some(firewall::check(&sys, st.port).json()))
    })
    .ok()
    .flatten()
}

/// Starts the listener again when it is installed, so that it reads the port of `ci.toml` or runs the program that was just
/// replaced; the line to print, or `None` when no listener is installed. With a `firewall` mode the rule of the port is
/// brought to the port the listener has now (`set port`); without one the firewall is left as it is (`update`).
pub fn restart_if_installed(store: &Store, firewall: Option<Mode>) -> Option<String> {
    manager_here()?;
    with_here(store, |env, unit| restart_unit(env, unit, firewall, &mut service::run_for_real, &mut service::ask_for_real))
        .unwrap_or_else(|why| Some(format!("the listener could not be started again: {why}")))
}

/// Starts the listener again when one is installed; the unit then runs the file `program` by this name.
///
/// # Errors
///
/// It was not started.
pub fn restart_with(store: &Store, program: &Path) -> Result<(), String> {
    if manager_here().is_none() {
        return Ok(());
    }
    with_program(store, Some(program), |env, unit| restart_unit(env, unit, None, &mut service::run_for_real, &mut service::ask_for_real)).map(drop)
}

/// Whether this machine has the service of the listener.
pub fn is_installed_here(store: &Store) -> bool {
    with_here(store, |env, unit| Ok(service::is_installed(env.manager, env.user_home, unit, &mut service::ask_for_real))).unwrap_or(false)
}

/// Whether the machine still has to join a network; until then the listener waits.
pub fn waits_for_a_network(store: &Store) -> bool {
    with_here(store, |env, unit| Ok(state(env, unit, &mut service::ask_for_real, now_s()).waiting)).unwrap_or(false)
}

/// What the listener that serves now said last, when its process is there.
pub fn serving(home: &Home) -> Option<Beat> {
    beat_of(home, now_s()).filter(|beat| crate::ci_watch::process_is_alive(beat.pid))
}

/// Writes the unit again and starts it when the machine has one; the line to print, or `None` when no listener is installed.
fn restart_unit(env: &Env, unit: &Unit, firewall: Option<Mode>, run: Run, ask: Ask) -> Result<Option<String>, String> {
    if !service::is_installed(env.manager, env.user_home, unit, ask) {
        return Ok(None);
    }
    let mut done = install(env, unit, run, ask)?;
    let mut text = format!("the listener was started again on UDP port {}", done.port);
    if let Some(mode) = firewall {
        with_firewall(env, unit, &mut done, mode);
        for line in done.firewall.iter().flat_map(|r| &r.lines) {
            text.push_str(&format!("\nNext: {line}"));
        }
    }
    Ok(Some(text))
}

#[cfg(test)]
#[path = "listener_test.rs"]
mod tests;
