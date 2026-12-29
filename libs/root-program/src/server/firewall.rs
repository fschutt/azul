//! The firewall: one table of rules in the kernel, written by this program alone.
//!
//! The table stands beside the ones of other programs (ufw, firewalld, Docker) and leaves them as they are. The kernel asks all of them, and a packet
//! that one refuses is out. So the table can close a port that others leave open, and a port that is open here can still be closed there.
//!
//! The file of the rules is read by `nft` at each start of the server. Its first line says what it is made from:
//!
//! ```text
//! # azlin-root {"ssh":[22],"open":[{"protocol":"tcp","number":443}]}
//! ```
//!
//! The program makes the whole file from that line. A file that is not exactly that was changed by hand, and is not written over.
//!
//! One rule carries a comment with a digest of that line. The kernel keeps it, so it can say which file its rules came from.

use std::{collections::BTreeSet, fmt::Write as _, path::Path};

use azlin_known::Read;
use azlin_orders::{
    server::{Content, Place},
    Digest,
};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use super::{
    packages,
    system::{Answered, System},
};
use crate::{Firewall, FirewallNo, OtherFirewall, Port, Protocol};

pub const RULES: &str = "/var/lib/azlin-root/firewall.nft";
const UNIT: &str = "azlin-root-firewall.service";
const FILE_MOST: u64 = 1 << 20;
/// A server that needs more open ports than this has no use for a firewall.
const PORTS_MOST: usize = 256;

/// What the firewall lets in.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rules {
    /// Where sshd listens. These never close.
    pub ssh: BTreeSet<u16>,
    pub open: BTreeSet<Port>,
}

fn list(ports: &BTreeSet<Port>, protocol: Protocol) -> Option<String> {
    let numbers: Vec<String> = ports.iter().filter(|port| port.protocol == protocol).map(|port| port.number.to_string()).collect();
    if numbers.is_empty() { None } else { Some(numbers.join(", ")) }
}

/// The rules of the chain that let something in, as `nft` writes them: one in each line.
fn accepting(chain: &str) -> usize {
    chain.lines().filter(|line| line.split_whitespace().any(|word| word == "accept")).count()
}

impl Rules {
    /// The comment by which the kernel names the file: `azlin-root 0123456789abcdef0123456789abcdef`. `nft` takes at most 128 bytes.
    fn mark(line: &str) -> String {
        let digest = Digest::of(line.as_bytes()).to_string();
        format!("azlin-root {}", &digest[..32])
    }

    /// Whether the kernel has these rules, by its own words about the chain `input`.
    fn are_in(&self, chain: &str) -> bool {
        let Some(text) = self.text() else { return false };
        let Some((_, ours)) = text.split_once("\tchain input {\n") else { return false };
        let Some((ours, _)) = ours.split_once("\t}\n") else { return false };
        serde_json::to_string(self).is_ok_and(|line| chain.contains(&format!("\"{}\"", Rules::mark(&line)))) && accepting(chain) == accepting(ours)
    }

    /// Everything that comes in, with the ports of SSH.
    pub fn all(&self) -> BTreeSet<Port> {
        self.ssh.iter().map(|&number| Port { protocol: Protocol::Tcp, number }).chain(self.open.iter().copied()).collect()
    }

    /// The file. The first two lines about the table take an older one away, also when there is none, and `nft` does all of it in one step or not at
    /// all: there is no moment without a firewall.
    fn text(&self) -> Option<String> {
        let line = serde_json::to_string(self).ok()?;
        let mut text = format!(
            "# azlin-root {line}\n# azlin-root writes this file anew at each change. It does not change a file that was changed by hand.\n\
            table inet azlin_root\ndelete table inet azlin_root\ntable inet azlin_root {{\n\
            \tchain input {{\n\t\ttype filter hook input priority -5; policy drop;\n\
            \t\tct state established,related accept comment \"{}\"\n\t\tiif \"lo\" accept\n\t\tmeta l4proto {{ icmp, ipv6-icmp }} accept\n\
            \t\t# the address of the server, when its network gives it out\n\
            \t\tudp sport 67 udp dport 68 accept\n\t\tip6 saddr fe80::/10 udp dport 546 accept\n",
            Rules::mark(&line)
        );
        let all = self.all();
        let (tcp, udp) = (list(&all, Protocol::Tcp), list(&all, Protocol::Udp));
        for (word, ports) in [("tcp", &tcp), ("udp", &udp)] {
            if let Some(ports) = ports {
                writeln!(text, "\t\t{word} dport {{ {ports} }} accept").ok()?;
            }
        }
        text.push_str("\t}\n\tchain forward {\n\t\ttype filter hook forward priority -5; policy accept;\n");
        text.push_str("\t\t# a port of the server that Docker leads into a container does not pass the chain above\n");
        for (word, ports) in [("tcp", &tcp), ("udp", &udp)] {
            let except = ports.as_ref().map_or(String::new(), |ports| format!(" ct original proto-dst != {{ {ports} }}"));
            writeln!(text, "\t\tct state new ct status dnat meta l4proto {word}{except} drop").ok()?;
        }
        text.push_str("\t}\n}\n");
        Some(text)
    }

    fn of(text: &str) -> Option<Rules> {
        let rules: Rules = serde_json::from_str(text.lines().next()?.strip_prefix("# azlin-root ")?).ok()?;
        if rules.text()? == text { Some(rules) } else { None }
    }

    /// The file for the disk.
    pub fn file(&self) -> Result<Content, FirewallNo> {
        if self.all().len() > PORTS_MOST {
            return Err(FirewallNo::TooManyPorts);
        }
        let text = self.text().ok_or(FirewallNo::NotWritten)?;
        Ok(Content { bytes: Zeroizing::new(text.into_bytes()), mode: 0o600 })
    }
}

/// The rules on the disk.
pub fn rules(place: &Place) -> Read<Result<Rules, FirewallNo>> {
    place.read(Path::new(RULES), FILE_MOST).map(|content| std::str::from_utf8(&content.bytes).ok().and_then(Rules::of).ok_or(FirewallNo::ChangedByHand))
}

/// How the firewall stands: what the disk says and what the kernel has.
pub fn stands(system: &dyn System, place: &Place) -> Firewall {
    let rules = match rules(place) {
        Read::NotThere => return Firewall::None,
        Read::Known(Ok(rules)) => rules,
        Read::Known(Err(_)) | Read::NotKnown(_) => return Firewall::NotKnown,
    };
    let open = rules.all();
    match system.ask("nft", &["list", "chain", "inet", "azlin_root", "input"]) {
        Answered::Well(chain) if chain.contains("policy drop") => {
            if rules.are_in(&chain) { Firewall::On { open } } else { Firewall::Differs { open } }
        }
        Answered::Well(_) | Answered::Badly => Firewall::Off { open },
        Answered::NotThere | Answered::NoAnswer => Firewall::NotKnown,
    }
}

/// Gives the rules on the disk to the kernel, after a try that changes nothing, and looks whether they are there.
pub fn load(system: &dyn System, place: &Place) -> Result<(), FirewallNo> {
    let file = place.at(Path::new(RULES));
    let file = file.to_str().ok_or(FirewallNo::NotWritten)?;
    for words in [&["-c", "-f", file][..], &["-f", file]] {
        match system.ask("nft", words) {
            Answered::Well(_) => {}
            Answered::NotThere => return Err(FirewallNo::NoNft),
            Answered::Badly | Answered::NoAnswer => return Err(FirewallNo::Refused),
        }
    }
    match stands(system, place) {
        Firewall::On { .. } => Ok(()),
        Firewall::None | Firewall::Off { .. } | Firewall::Differs { .. } | Firewall::NotKnown => Err(FirewallNo::Refused),
    }
}

/// Brings the kernel to what the disk says after an undo: the old rules, or none.
pub fn follow(system: &dyn System, place: &Place) -> Result<(), FirewallNo> {
    match rules(place) {
        Read::Known(Ok(_)) => load(system, place),
        Read::NotThere => {
            let words = "table inet azlin_root\ndelete table inet azlin_root\n";
            match system.run("nft", &["-f", "-"], words, std::time::Duration::from_secs(60)) {
                Answered::Well(_) => Ok(()),
                Answered::Badly | Answered::NotThere | Answered::NoAnswer => Err(FirewallNo::Refused),
            }
        }
        Read::Known(Err(no)) => Err(no),
        Read::NotKnown(_) => Err(FirewallNo::NotWritten),
    }
}

/// Sees to it that the server can have a firewall at all. Many do not have the program for it, for example the images of Debian 13 for rented servers:
/// then its package is installed. No rule and no setting changes here.
pub fn ready(system: &dyn System) -> Result<(), FirewallNo> {
    let mut answer = system.ask("nft", &["--version"]);
    if answer == Answered::NotThere {
        packages::install(system, "nftables").map_err(|_: packages::NoPackage| FirewallNo::NoNft)?;
        answer = system.ask("nft", &["--version"]);
    }
    match answer {
        Answered::Well(_) => Ok(()),
        Answered::NotThere => Err(FirewallNo::NoNft),
        Answered::Badly | Answered::NoAnswer => Err(FirewallNo::Refused),
    }
}

/// Lets systemd load the rules at each start of the server, before the network is up. Without a file of rules it does nothing, so it can stay when the
/// firewall goes.
pub fn at_start(system: &dyn System, place: &Place) -> Result<(), FirewallNo> {
    let nft = match system.path("nft") {
        Read::Known(path) => path,
        Read::NotThere => return Err(FirewallNo::NoNft),
        Read::NotKnown(_) => return Err(FirewallNo::NotAtStart),
    };
    // after nftables.service, because the file that Debian brings for that one clears all rules of all programs
    let text = format!(
        "[Unit]\nDescription=Firewall of azlin-root\nDefaultDependencies=no\nRequiresMountsFor=/var/lib/azlin-root\nConditionPathExists={RULES}\n\
        Wants=network-pre.target\nBefore=network-pre.target shutdown.target\nAfter=nftables.service\nConflicts=shutdown.target\n\n\
        [Service]\nType=oneshot\nRemainAfterExit=yes\nExecStart={} -f {RULES}\n\n[Install]\nWantedBy=sysinit.target\n",
        nft.display()
    );
    let file = Content { bytes: Zeroizing::new(text.into_bytes()), mode: 0o644 };
    place.put(&Path::new("/etc/systemd/system").join(UNIT), &file).map_err(|_| FirewallNo::NotAtStart)?;
    for words in [&["daemon-reload"][..], &["enable", "--quiet", UNIT], &["is-enabled", "--quiet", UNIT]] {
        match system.ask("systemctl", words) {
            Answered::Well(_) => {}
            Answered::Badly | Answered::NotThere | Answered::NoAnswer => return Err(FirewallNo::NotAtStart),
        }
    }
    Ok(())
}

/// The firewalls of other programs that are on.
pub fn others(system: &dyn System, place: &Place) -> Option<BTreeSet<OtherFirewall>> {
    let mut on = BTreeSet::new();
    match place.read(Path::new("/etc/ufw/ufw.conf"), FILE_MOST) {
        Read::Known(content) => {
            let text = String::from_utf8_lossy(&content.bytes);
            if text.lines().any(|line| line.split_once('=').is_some_and(|(name, value)| name.trim() == "ENABLED" && value.trim().eq_ignore_ascii_case("yes"))) {
                on.insert(OtherFirewall::Ufw);
            }
        }
        Read::NotThere => {}
        Read::NotKnown(_) => return None,
    }
    match system.ask("systemctl", &["is-active", "--quiet", "firewalld.service"]) {
        Answered::Well(_) => {
            on.insert(OtherFirewall::Firewalld);
        }
        Answered::Badly => {}
        Answered::NotThere | Answered::NoAnswer => return None,
    }
    Some(on)
}

#[cfg(test)]
#[path = "firewall_test.rs"]
mod firewall_test;
