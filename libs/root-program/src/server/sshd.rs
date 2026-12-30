//! How one signs in: the settings of the OpenSSH server.
//!
//! sshd takes the first value that it finds for a setting, and a block `Match` counts more than everything outside of such blocks. So the addition of
//! this program has a name that sorts first, and it says the same twice: once for all, and once in a `Match all` that stands before every other block.
//! What holds in the end is not worked out here. sshd itself is asked (`sshd -T`), for root and for each account that has a password.

use std::{
    collections::BTreeSet,
    fs, io,
    path::{Path, PathBuf},
};

use azlin_known::{Read, Why};
use azlin_orders::server::{Content, Place};
use zeroize::Zeroizing;

use super::system::{Answered, System};
use crate::{SignIn, SshdNo};

/// The addition. AzWorkspace wrote a file of this name before, with the first half of the text.
pub const ADDITION: &str = "/etc/ssh/sshd_config.d/00-azlin-no-password.conf";
const SETTINGS: &str = "/etc/ssh/sshd_config";
const TEXT: &str = "\
# Written by azlin-root: sign-in with a key only.
PasswordAuthentication no
KbdInteractiveAuthentication no
Match all
    PasswordAuthentication no
    KbdInteractiveAuthentication no
";
const FILE_MOST: u64 = 1 << 20;
/// More files with settings than any system has.
const FILES_MOST: usize = 200;
/// More accounts with a password than a server of a team has. Each is one question to sshd.
const ACCOUNTS_MOST: usize = 200;
/// Stands for every account that is not in `/etc/shadow`, for example one of a directory (LDAP). No account has this name, and sshd answers for it as for
/// any other.
const OF_A_DIRECTORY: &str = "azlin-somebody";

/// What `sshd -T` says about one account.
fn judged(text: &str) -> Result<SignIn, SshdNo> {
    let value = |name: &str| text.lines().find_map(|line| line.strip_prefix(name)?.strip_prefix(' ')).map(str::trim);
    let (Some(password), Some(asks), Some(keys)) = (value("passwordauthentication"), value("kbdinteractiveauthentication"), value("pubkeyauthentication")) else {
        return Err(SshdNo::Broken);
    };
    // `any`, or lists of what is needed together, for example `publickey publickey,password`
    let key_is_enough = value("authenticationmethods").is_none_or(|lists| lists.split_whitespace().any(|list| matches!(list, "any" | "publickey")));
    if keys != "yes" || !key_is_enough {
        return Err(SshdNo::NoKeys);
    }
    let by_host = value("hostbasedauthentication").unwrap_or("no");
    Ok(if (password, asks, by_host) == ("no", "no", "no") { SignIn::KeyOnly } else { SignIn::Password })
}

/// The accounts that have a password, out of `/etc/shadow`. An account without one has `*` or `!` there, or nothing.
fn with_password(shadow: &str) -> Result<Vec<&str>, SshdNo> {
    let mut found = Vec::new();
    for line in shadow.lines().filter(|line| !line.is_empty()) {
        let mut parts = line.split(':');
        let (Some(name), Some(password)) = (parts.next(), parts.next()) else { return Err(SshdNo::Accounts) };
        if password.is_empty() || password.starts_with(['*', '!']) {
            continue;
        }
        // the name becomes a part of `user=NAME,host=...`, so a comma in it would begin another part
        let fits = |letter: char| letter.is_ascii_alphanumeric() || "_.-$".contains(letter);
        if name.is_empty() || !name.chars().all(fits) || found.len() == ACCOUNTS_MOST {
            return Err(SshdNo::Accounts);
        }
        found.push(name);
    }
    Ok(found)
}

/// Whether sshd takes its settings as they are on the disk.
fn check(system: &dyn System, otherwise: SshdNo) -> Result<(), SshdNo> {
    match system.ask("sshd", &["-t"]) {
        Answered::Well(_) => Ok(()),
        Answered::Badly | Answered::NoAnswer => Err(otherwise),
        Answered::NotThere => Err(SshdNo::NotThere),
    }
}

/// What `sshd -T` says for an account that comes in at `port`, with the settings on the disk.
pub(super) fn settings_for(system: &dyn System, name: &str, port: u16) -> Result<String, SshdNo> {
    // an address that belongs to nobody (RFC 5737) stands for "somewhere on the internet"
    let who = format!("user={name},host=somewhere.invalid,addr=203.0.113.1,laddr=203.0.113.2,lport={port}");
    match system.ask("sshd", &["-T", "-C", &who]) {
        Answered::Well(text) => Ok(text),
        Answered::Badly | Answered::NoAnswer => Err(SshdNo::Broken),
        Answered::NotThere => Err(SshdNo::NotThere),
    }
}

/// The ports in the lines `listenaddress 0.0.0.0:22` and `listenaddress [::]:22`. The lines `port 22` do not count for an address with its own port.
fn listens_at(text: &str) -> Result<BTreeSet<u16>, SshdNo> {
    let port = |rest: &str| rest.split_whitespace().next()?.rsplit_once(':')?.1.parse::<u16>().ok();
    match text.lines().filter_map(|line| line.strip_prefix("listenaddress ")).map(port).collect::<Option<BTreeSet<u16>>>() {
        Some(ports) if !ports.is_empty() => Ok(ports),
        Some(_) | None => Err(SshdNo::Broken),
    }
}

/// Where sshd listens once it has read the settings on the disk. No other program is believed: each one can call itself `sshd`.
pub(super) fn ports(system: &dyn System) -> Result<BTreeSet<u16>, SshdNo> {
    // a setting for one account or one address cannot change the ports
    settings_for(system, "root", 22).and_then(|text| listens_at(&text))
}

/// How one can sign in with the settings on the disk.
pub fn sign_in(system: &dyn System, place: &Place) -> Result<SignIn, SshdNo> {
    let shadow = match place.read(Path::new("/etc/shadow"), FILE_MOST) {
        Read::Known(content) => content,
        Read::NotThere | Read::NotKnown(_) => return Err(SshdNo::Accounts),
    };
    let shadow = std::str::from_utf8(&shadow.bytes).map_err(|_| SshdNo::Accounts)?;
    let names = [&["root", OF_A_DIRECTORY][..], &with_password(shadow)?[..]].concat();
    let mut all = SignIn::KeyOnly;
    // the settings can say something else for each port
    for port in ports(system)? {
        for name in &names {
            match judged(&settings_for(system, name, port)?)? {
                SignIn::KeyOnly => {}
                SignIn::Password => all = SignIn::Password,
            }
        }
    }
    Ok(all)
}

/// The lines `Match` that count for some connections only, for example `Match address 10.0.0.0/8`. What such a block says holds when that connection
/// comes, and [`settings_for`] cannot ask about each address there is. A block for a user or a group is not among them: there it can.
///
/// A file that such a line names with `Include` is read too. Fedora has one in its folder for additions. Not known when the line names files by a pattern.
pub(super) fn matches(place: &Place) -> Read<Vec<String>> {
    let mut paths = vec![PathBuf::from(SETTINGS)];
    let folder = Path::new(ADDITION).parent().unwrap_or(Path::new("/"));
    match place.folder(folder) {
        Read::Known(()) => match fs::read_dir(place.at(folder)).and_then(Iterator::collect::<io::Result<Vec<_>>>) {
            Ok(entries) => paths.extend(entries.iter().map(|entry| folder.join(entry.file_name())).filter(|path| path.extension().is_some_and(|end| end == "conf"))),
            Err(error) => return Read::NotKnown(Why::Failed(error.kind())),
        },
        Read::NotThere => {}
        Read::NotKnown(why) => return Read::NotKnown(why),
    }
    let mut found = Vec::new();
    let mut next = 0;
    while let Some(path) = paths.get(next).cloned() {
        next += 1;
        let content = match place.read(&end_of_link(place, &path), FILE_MOST) {
            Read::Known(content) => content,
            Read::NotThere => continue,
            Read::NotKnown(why) => return Read::NotKnown(why),
        };
        for line in String::from_utf8_lossy(&content.bytes).lines() {
            let written: Vec<&str> = line.split_whitespace().map(|word| word.trim_matches('"')).collect();
            let words: Vec<String> = written.iter().map(|word| word.to_ascii_lowercase()).collect();
            match words.split_first() {
                Some((first, _)) if first == "include" => {
                    for name in &written[1..] {
                        let more = Path::new("/etc/ssh").join(name);
                        if more == folder.join("*.conf") || paths.contains(&more) {
                            continue;
                        }
                        if name.contains(['*', '?', '[', '\\']) || paths.len() == FILES_MOST {
                            return Read::NotKnown(Why::Refused);
                        }
                        paths.push(more);
                    }
                }
                // `Match user anna address 10.0.0.0/8`: a word for what is compared, and the value for it
                Some((first, pairs)) if first == "match" && !pairs.iter().step_by(2).all(|what| matches!(what.as_str(), "user" | "group" | "all")) => {
                    found.push(line.trim().to_string());
                }
                Some(_) | None => {}
            }
        }
    }
    Read::Known(found)
}

/// Where a link leads. `path` itself when it is none. A link that leads to another link is refused when it is read.
fn end_of_link(place: &Place, path: &Path) -> PathBuf {
    match fs::read_link(place.at(path)) {
        Ok(end) => path.parent().unwrap_or(Path::new("/")).join(end),
        Err(_) => path.to_path_buf(),
    }
}

/// Whether the settings read the folder of the addition, and for everybody: below a `Match` the line would count for some connections only, and that block
/// would come before the addition.
fn reads_additions(settings: &str) -> bool {
    let first = |line: &str| line.split_whitespace().next().map(str::to_ascii_lowercase);
    settings.lines().take_while(|line| first(line).as_deref() != Some("match")).any(|line| {
        first(line).as_deref() == Some("include") && line.split_whitespace().skip(1).any(|path| path.trim_matches('"').starts_with("/etc/ssh/sshd_config.d/*"))
    })
}

/// Looks whether the addition can be made, and says where sshd listens. Nothing is changed.
pub fn ready(system: &dyn System, place: &Place) -> Result<BTreeSet<u16>, SshdNo> {
    check(system, SshdNo::Broken)?;
    match place.read(Path::new(SETTINGS), FILE_MOST) {
        Read::Known(content) if std::str::from_utf8(&content.bytes).is_ok_and(reads_additions) => {}
        Read::Known(_) | Read::NotThere | Read::NotKnown(_) => return Err(SshdNo::NoAdditions),
    }
    // whether a key is enough, before anybody has to rely on it
    sign_in(system, place)?;
    ports(system)
}

/// The file of the addition.
pub fn addition() -> Content {
    Content { bytes: Zeroizing::new(TEXT.as_bytes().to_vec()), mode: 0o644 }
}

/// Looks whether the settings on the disk do what they are for, and lets sshd read them.
pub fn take_up(system: &dyn System, place: &Place) -> Result<(), SshdNo> {
    check(system, SshdNo::Refused)?;
    match sign_in(system, place)? {
        SignIn::KeyOnly => reload(system),
        SignIn::Password => Err(SshdNo::StillPassword),
    }
}

/// Lets sshd read its settings again. Connections that are open stay open.
pub fn reload(system: &dyn System) -> Result<(), SshdNo> {
    // Debian calls the service `ssh`, others `sshd`
    for unit in ["ssh.service", "sshd.service"] {
        match system.ask("systemctl", &["is-active", "--quiet", unit]) {
            Answered::Well(_) => {
                return match system.ask("systemctl", &["reload", unit]) {
                    Answered::Well(_) => Ok(()),
                    Answered::Badly | Answered::NotThere | Answered::NoAnswer => Err(SshdNo::NotReloaded),
                };
            }
            Answered::Badly => {}
            Answered::NotThere | Answered::NoAnswer => return Err(SshdNo::NotReloaded),
        }
    }
    // systemd listens in its place and starts it for each connection, so the next one reads the new settings
    let by_socket = |unit| matches!(system.ask("systemctl", &["is-active", "--quiet", unit]), Answered::Well(_));
    if by_socket("ssh.socket") || by_socket("sshd.socket") { Ok(()) } else { Err(SshdNo::NotReloaded) }
}

#[cfg(test)]
#[path = "sshd_test.rs"]
mod sshd_test;
