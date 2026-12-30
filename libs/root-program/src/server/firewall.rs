//! The firewall: one table of rules in the kernel, written by this program alone.
//!
//! The table stands beside the ones of other programs (ufw, firewalld, Docker) and leaves them as they are. The kernel asks all of them, and a packet
//! that one refuses is out. So the table can close a port that others leave open, and a port that is open here can still be closed there.
//!
//! The file of the rules is read by `nft` at each start of the server. Its first line says what it is made from:
//!
//! ```text
//! # azlin-root 0123456789abcdef0123456789abcdef {"ssh":[22],"open":[{"protocol":"tcp","number":443}]}
//! ```
//!
//! The digits are a digest of the whole file. A file that does not fit them was changed by hand, and is not written over. One that fits may be from an older
//! version of this program with other words in it: the next change writes it anew.
//!
//! One rule carries the same digits as its comment. The kernel keeps that, so it can say which file its rules came from.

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
/// Stands in the file for its digest while that is counted.
const BLANK: &str = "00000000000000000000000000000000";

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

fn content(text: String) -> Content {
    Content { bytes: Zeroizing::new(text.into_bytes()), mode: 0o600 }
}

/// The digest of a file that has [`BLANK`] in all places of it. `nft` takes a comment of at most 128 bytes, so it is not longer than it has to be.
fn digest(blank: &str) -> String {
    let digest = Digest::of(blank.as_bytes()).to_string();
    digest[..BLANK.len()].to_string()
}

/// A file of rules that this program wrote, in this version or in another one.
#[derive(Debug, PartialEq, Eq)]
pub struct Written {
    pub rules: Rules,
    digest: String,
    text: String,
}

impl Written {
    fn read(text: &str) -> Option<Written> {
        let (digest, rules) = text.lines().next()?.strip_prefix("# azlin-root ")?.split_once(' ')?;
        let fits = digest.len() == BLANK.len() && digest.bytes().all(|byte| byte.is_ascii_hexdigit()) && self::digest(&text.replace(digest, BLANK)) == digest;
        if !fits {
            return None;
        }
        Some(Written { rules: serde_json::from_str(rules).ok()?, digest: digest.to_string(), text: text.to_string() })
    }

    /// Whether the kernel has these rules, by its own words about the chain `input`.
    fn is_in(&self, chain: &str) -> bool {
        let ours = self.text.split_once("\tchain input {\n").and_then(|(_, rest)| rest.split_once("\t}\n"));
        ours.is_some_and(|(ours, _)| chain.contains(&format!("\"azlin-root {}\"", self.digest)) && accepting(chain) == accepting(ours))
    }

    /// The file as it was found, to put it back.
    pub fn file(&self) -> Content {
        content(self.text.clone())
    }

    /// Whether this version would write the same file.
    fn is_of_this_version(&self) -> bool {
        self.rules.text().is_some_and(|text| text == self.text)
    }
}

impl Rules {
    /// Everything that comes in, with the ports of SSH.
    pub fn all(&self) -> BTreeSet<Port> {
        self.ssh.iter().map(|&number| Port { protocol: Protocol::Tcp, number }).chain(self.open.iter().copied()).collect()
    }

    /// The file. The first two lines about the table take an older one away, also when there is none, and `nft` does all of it in one step or not at
    /// all: there is no moment without a firewall.
    fn text(&self) -> Option<String> {
        let line = serde_json::to_string(self).ok()?;
        let mut text = format!(
            "# azlin-root {BLANK} {line}\n# azlin-root writes this file anew at each change. It does not change a file that was changed by hand.\n\
            table inet azlin_root\ndelete table inet azlin_root\ntable inet azlin_root {{\n\
            \tchain input {{\n\t\ttype filter hook input priority -5; policy drop;\n\
            \t\tct state established,related accept comment \"azlin-root {BLANK}\"\n\t\tiif \"lo\" accept\n\t\tmeta l4proto {{ icmp, ipv6-icmp }} accept\n\
            \t\t# the address of the server, when its network gives it out\n\
            \t\tudp sport 67 udp dport 68 accept\n\t\tip6 saddr fe80::/10 udp dport 546 accept\n",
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
        let digest = digest(&text);
        Some(text.replace(BLANK, &digest))
    }

    /// The file for the disk.
    pub fn file(&self) -> Result<Content, FirewallNo> {
        if self.all().len() > PORTS_MOST {
            return Err(FirewallNo::TooManyPorts);
        }
        Ok(content(self.text().ok_or(FirewallNo::NotWritten)?))
    }
}

/// The rules on the disk.
pub fn rules(place: &Place) -> Read<Result<Written, FirewallNo>> {
    place.read(Path::new(RULES), FILE_MOST).map(|content| std::str::from_utf8(&content.bytes).ok().and_then(Written::read).ok_or(FirewallNo::ChangedByHand))
}

/// What the kernel has, compared with a file.
enum Kernel {
    ThisFile,
    /// Rules of this program from another file, or ones that somebody changed in the kernel.
    Others,
    Nothing,
    NotKnown,
}

fn kernel(system: &dyn System, written: &Written) -> Kernel {
    match system.ask("nft", &["list", "chain", "inet", "azlin_root", "input"]) {
        Answered::Well(chain) if !chain.contains("policy drop") => Kernel::Nothing,
        Answered::Well(chain) if written.is_in(&chain) => Kernel::ThisFile,
        Answered::Well(_) => Kernel::Others,
        Answered::Badly => Kernel::Nothing,
        Answered::NotThere | Answered::NoAnswer => Kernel::NotKnown,
    }
}

/// How the firewall stands: what the disk says and what the kernel has.
pub fn stands(system: &dyn System, place: &Place) -> Firewall {
    let written = match rules(place) {
        Read::NotThere => return Firewall::None,
        Read::Known(Ok(written)) => written,
        Read::Known(Err(_)) | Read::NotKnown(_) => return Firewall::NotKnown,
    };
    let open = written.rules.all();
    match kernel(system, &written) {
        Kernel::ThisFile if written.is_of_this_version() => Firewall::On { open },
        Kernel::ThisFile | Kernel::Others => Firewall::Differs { open },
        Kernel::Nothing => Firewall::Off { open },
        Kernel::NotKnown => Firewall::NotKnown,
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
    let Read::Known(Ok(written)) = rules(place) else { return Err(FirewallNo::NotWritten) };
    match kernel(system, &written) {
        Kernel::ThisFile => Ok(()),
        Kernel::Others | Kernel::Nothing | Kernel::NotKnown => Err(FirewallNo::Refused),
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

/// The file of another version of this program: other words, with the digest that fits them.
#[cfg(test)]
pub(super) fn of_another_version(rules: &Rules) -> String {
    let text = rules.text().unwrap();
    let digest_now = &Written::read(&text).unwrap().digest;
    let blank = text.replace(digest_now, BLANK).replace("\t\tiif \"lo\" accept\n", "\t\tiif \"lo\" accept\n\t\tiif \"wg0\" accept\n");
    blank.replace(BLANK, &digest(&blank))
}

#[cfg(test)]
#[path = "firewall_test.rs"]
mod firewall_test;
