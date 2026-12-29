//! The machines of the local network that can be reached over ssh ([`azlin_lan`]): the service of this machine answers "who is there?"
//! with its name, the port of its ssh and the version of azci, `azci node announce` does the same until it is stopped, and `azci node
//! discover`, `azci install --lan` and AzWorkspace ask. A machine is never added by itself: `azci install` stays an act of the owner.
//!
//! What is heard is not trusted: a machine that is added by the name it announced must show the key of its sshd (`--host-key`) before
//! ssh connects to it. A machine without an sshd here does not answer, because nobody could add it.

use std::{
    io,
    net::{Ipv4Addr, SocketAddr, TcpStream, UdpSocket},
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::Duration,
};

use azlin_lan::{AnnounceSettings, Announcement, DiscoverSettings, Found, LanError, ANNOUNCE_SECONDS_MAX, DISCOVER_SECONDS, DISCOVER_SECONDS_MAX};
use serde_json::{json, Value};

use crate::{
    host_key,
    job::Store,
    node::{self, Node},
};

/// The port of ssh when nothing else is said.
const SSH_PORT: u16 = 22;
/// How long the service answers before it looks again whether an sshd is there, and how long it waits when the port is taken.
const ROUND_S: u64 = 600;
const AGAIN_S: u64 = 60;

/// Is the LAN on? `AZCI_LAN=off` (or `0`, `false`) says no, `on` says yes; else `[lan] off = true` in `ci.toml` of the AzCI folder.
/// A file that cannot be read may say so, and then it is off.
pub fn enabled(store: &Store, variable: Option<&str>) -> bool {
    match variable {
        Some("off" | "0" | "false") => return false,
        Some("on" | "1" | "true") => return true,
        _ => {}
    }
    let table = match crate::mesh::settings::text_in(&store.root).map(|text| text.map(|text| text.parse::<toml::Table>())) {
        Ok(None) => return true,
        Ok(Some(Ok(table))) => table,
        Ok(Some(Err(why))) => {
            eprintln!("AzCI: ci.toml: {why}: the LAN stays off until this file can be read");
            return false;
        }
        Err(why) => {
            eprintln!("AzCI: {why}: the LAN stays off until this file can be read");
            return false;
        }
    };
    let off = table.get("lan").and_then(toml::Value::as_table).and_then(|t| t.get("off")).and_then(toml::Value::as_bool);
    off != Some(true)
}

/// The port of the sshd of this machine: `[lan] ssh_port` in `ci.toml`, else 22.
fn ssh_port(store: &Store) -> u16 {
    let told = || {
        let table = crate::mesh::settings::text_in(&store.root).ok()??.parse::<toml::Table>().ok()?;
        let port = table.get("lan")?.as_table()?.get("ssh_port")?.as_integer()?;
        u16::try_from(port).ok().filter(|port| *port != 0)
    };
    told().unwrap_or(SSH_PORT)
}

fn on_here(store: &Store) -> Result<(), String> {
    if enabled(store, std::env::var("AZCI_LAN").ok().as_deref()) {
        Ok(())
    } else {
        Err("the LAN is off here (AZCI_LAN=off, or [lan] off = true in ci.toml): nothing is asked or answered".to_string())
    }
}

/// Whether an sshd answers on this machine.
fn sshd_answers(port: u16) -> bool {
    TcpStream::connect_timeout(&SocketAddr::from((Ipv4Addr::LOCALHOST, port)), Duration::from_millis(500)).is_ok()
}

/// This machine as it is announced.
fn me(name: &str, ssh_port: u16) -> Announcement {
    Announcement { program: "azci".to_string(), name: name.to_string(), ssh_port, port: 0, version: crate::update::build() }
}

/// Answers the questions of the local network under `name` until `stop` is set, while an sshd runs here. Another program of this computer
/// that answers already (`azproxy announce`) is left to do it. Blocking: a thread of the service calls it.
///
/// `bind` opens the socket. After each round (`settings.seconds`) the service looks again whether an sshd runs, and goes on with the same socket:
/// with a new one for each round, another program could take the port in between, and the machine would not be found any more.
#[cfg_attr(not(feature = "mesh"), allow(dead_code))]
pub fn answer(name: &str, port: u16, settings: &AnnounceSettings, bind: &dyn Fn() -> io::Result<UdpSocket>, sshd: &dyn Fn(u16) -> bool, stop: &AtomicBool) {
    let mut held: Option<UdpSocket> = None;
    while !stop.load(Ordering::Relaxed) {
        if sshd(port) {
            // the group is joined once: the socket stays in it
            let join_group = settings.join_group && held.is_none();
            let ours = held.take().map_or_else(bind, Ok).and_then(|socket| Ok((socket.try_clone()?, socket)));
            // drop: the port belongs to another program that answers, or the network is gone; both are looked at again below
            if let Ok((kept, socket)) = ours {
                match azlin_lan::announce_on(socket, join_group, settings.seconds, &me(name, port), stop, &mut |_| {}) {
                    Ok(_) => {
                        held = Some(kept);
                        continue;
                    }
                    Err(LanError::NotPlain(_)) => return,
                    Err(LanError::InUse(_) | LanError::NotSent(_) | LanError::Io(_)) => {}
                }
            }
        }
        // no sshd here: nobody could reach this machine, so the port is free for others
        held = None;
        for _ in 0..AGAIN_S * 5 {
            if stop.load(Ordering::Relaxed) {
                return;
            }
            thread::sleep(Duration::from_millis(200));
        }
    }
}

/// [`answer`] on a thread of its own, when the LAN is on. The thread ends within a second after `stop` is set.
#[cfg(feature = "mesh")]
pub fn answer_in_the_background(store: &Store, name: &str, stop: std::sync::Arc<AtomicBool>) {
    if on_here(store).is_ok() {
        let (name, port) = (name.to_string(), ssh_port(store));
        thread::spawn(move || {
            let settings = AnnounceSettings::lan(ROUND_S);
            answer(&name, port, &settings, &|| UdpSocket::bind(settings.bind), &sshd_answers, &stop);
        });
    }
}

fn nodes_of(store: &Store) -> Vec<Node> {
    node::names(store).iter().filter_map(|name| Node::load(store, name).ok()).collect()
}

/// The node that is this machine already, by its address or by its name as the host of its login.
fn added<'a>(found: &Found, nodes: &'a [Node]) -> Option<&'a str> {
    let address = found.address.to_string();
    let host = |n: &Node| n.login.rsplit_once('@').map_or(String::new(), |(_, host)| host.to_string());
    nodes.iter().find(|n| n.port == found.announcement.ssh_port && (host(n) == address || host(n) == found.announcement.name)).map(|n| n.name.as_str())
}

/// The table, or the JSON, of `node discover`.
pub fn discover_text(found: &[Found], nodes: &[Node], json: bool, waited_s: u64) -> String {
    if json {
        let list: Vec<Value> = found
            .iter()
            .map(|f| {
                let a = &f.announcement;
                json!({"name": a.name, "address": f.address.to_string(), "ssh": a.ssh_port, "program": a.program, "version": a.version, "node": added(f, nodes)})
            })
            .collect();
        return format!("{:#}", Value::Array(list));
    }
    if found.is_empty() {
        let mac = if cfg!(target_os = "macos") { ". A Mac asks once for the permission Local Network for the terminal (System Settings, Privacy & Security)" } else { "" };
        return format!("no machine answered in {waited_s} s. On each one: azci node announce. A guest Wi-Fi or a VPN may let no question through{mac}");
    }
    let mut text = String::from("name             address          ssh    program            node");
    for f in found {
        let a = &f.announcement;
        text.push_str(&format!("\n{:<16} {:<15}  {:<5}  {:<17}  {}", a.name, f.address, a.ssh_port, format!("{} {}", a.program, a.version), added(f, nodes).unwrap_or("-")));
    }
    text
}

fn seconds(value: Option<&String>, most: u64, what: &str) -> Result<u64, String> {
    value.and_then(|v| v.parse::<u64>().ok()).filter(|n| (1..=most).contains(n)).ok_or_else(|| format!("{what} takes a number of seconds from 1 to {most}"))
}

/// `azci node discover [--wait SECONDS] [--json]`
pub fn discover(store: &Store, args: &[String]) -> Result<(), String> {
    let (mut json, mut wait) = (false, DISCOVER_SECONDS);
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--json" => json = true,
            "--wait" => wait = seconds(args.next(), DISCOVER_SECONDS_MAX, "--wait")?,
            _ => return Err("usage: azci node discover [--wait SECONDS] [--json]".to_string()),
        }
    }
    on_here(store)?;
    let found = azlin_lan::discover(&DiscoverSettings::lan(Duration::from_secs(wait))).map_err(|e| e.to_string())?;
    crate::say(&discover_text(&found, &nodes_of(store), json, wait));
    Ok(())
}

/// `azci node announce [--name NAME] [--ssh-port PORT]`
pub fn announce(store: &Store, args: &[String]) -> Result<(), String> {
    const USAGE: &str = "usage: azci node announce [--name NAME] [--ssh-port PORT]";
    let (mut name, mut ssh_port) = (None::<String>, ssh_port(store));
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--name" => name = Some(args.next().ok_or(USAGE)?.clone()),
            "--ssh-port" => ssh_port = args.next().and_then(|p| p.parse().ok()).filter(|p| *p != 0).ok_or(USAGE)?,
            _ => return Err(USAGE.to_string()),
        }
    }
    on_here(store)?;
    if !sshd_answers(ssh_port) {
        return Err(format!("no sshd answers on port {ssh_port} of this machine, so no other machine could reach it (--ssh-port names another port)"));
    }
    let name = azlin_mesh_requests::clean_name(&name.or_else(crate::system::host_name).unwrap_or_default());
    let me = me(&name, ssh_port);
    azlin_lan::check_announcement(&me).map_err(|e| e.to_string())?;
    crate::say(&format!("answering as {name} on this network (ssh port {ssh_port}), until stopped"));
    loop {
        azlin_lan::announce(&AnnounceSettings::lan(ANNOUNCE_SECONDS_MAX), &me, &AtomicBool::new(false), &mut |line| crate::say(line)).map_err(|e| e.to_string())?;
    }
}

/// The machine that announced `name`. Two machines of one name are an error: the person names the address.
fn named(found: Vec<Found>, name: &str) -> Result<Found, String> {
    let mut of_name: Vec<Found> = found.into_iter().filter(|f| f.announcement.name.eq_ignore_ascii_case(name)).collect();
    match of_name.len() {
        0 => Err(format!("no machine called {name:?} answered on this network (azci node discover lists the ones that do)")),
        1 => Ok(of_name.remove(0)),
        _ => {
            let at: Vec<String> = of_name.iter().map(|f| f.address.to_string()).collect();
            Err(format!("{} machines answered as {name:?} ({}): name the address with --ssh", at.len(), at.join(", ")))
        }
    }
}

/// The target of `node add` with `--lan` and `--host-key`: the login with the address of the machine that announced that name, its port,
/// and the name the node gets by default. The caller pins the key ([`host_key::confirm`]).
pub fn target(login: &str, port: u16, by_name: bool, host_key: Option<&str>, store: &Store) -> Result<(String, u16, Option<String>), String> {
    if !by_name {
        return Ok((login.to_string(), port, None));
    }
    let fingerprint = host_key.ok_or("--lan needs --host-key SHA256:...: what a machine announces is not trusted, its key is (on that machine: ssh-keygen -lf /etc/ssh/ssh_host_ed25519_key.pub)")?;
    if !host_key::valid_fingerprint(fingerprint) {
        return Err(format!("--host-key {fingerprint:?} is not SHA256: and 43 characters, as ssh-keygen -lf prints it"));
    }
    on_here(store)?;
    let (user, name) = login.split_once('@').ok_or("user@name")?;
    let found = named(azlin_lan::discover(&DiscoverSettings::lan(Duration::from_secs(DISCOVER_SECONDS))).map_err(|e| e.to_string())?, name)?;
    // a port in the target wins; else the one the machine announced
    let port = if port == SSH_PORT { found.announcement.ssh_port } else { port };
    Ok((format!("{user}@{}", found.address), port, Some(found.announcement.name)))
}

#[cfg(test)]
#[path = "lan_test.rs"]
mod tests;
