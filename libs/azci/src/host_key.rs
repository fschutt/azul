//! `--host-key SHA256:...`: the ssh host key that a person read on the other machine. Without it the first contact shows the fingerprint and
//! asks ([`first_contact`]). The key with that fingerprint goes into the
//! `known_hosts` of the store before ssh connects, and from then on ssh takes that key for the machine and no other. AzWorkspace keeps the
//! keys that a person confirmed in the same file, so a machine that was confirmed in one of the two is confirmed in both.

use std::{
    fs,
    path::Path,
    time::Duration,
};

use azlin_run_program::{Cap, Env, Output, Program, Run, Time, SYSTEM};

use crate::{fsio, node, private, question};

/// `SHA256:` and the 43 characters of an unpadded base64, as `ssh-keygen -l` prints a key.
pub fn valid_fingerprint(text: &str) -> bool {
    text.strip_prefix("SHA256:")
        .is_some_and(|rest| rest.len() == 43 && rest.chars().all(|c| c.is_ascii_alphanumeric() || c == '+' || c == '/'))
}

/// The fingerprint in the answer of `ssh-keygen -lf -`: `256 SHA256:... host (ED25519)`.
fn fingerprint_in(answer: &str) -> Option<&str> {
    answer.split_whitespace().find(|w| valid_fingerprint(w))
}

/// How the keys of a machine are read: `ssh-keyscan` and `ssh-keygen`, or a made-up machine in a test.
pub(crate) struct Tools<'a> {
    /// The lines of `known_hosts` for the keys that the machine shows.
    pub scan: &'a dyn Fn() -> Result<String, String>,
    /// The fingerprint of such a line.
    pub fingerprint_of: &'a dyn Fn(&str) -> Option<String>,
    /// The lines that the `known_hosts` of the person has for the machine.
    pub known: &'a dyn Fn() -> String,
}

/// The type and the key of a line of `known_hosts`, without its hosts.
fn key_of(line: &str) -> Option<(&str, &str)> {
    let mut words = line.split_whitespace().skip(1);
    Some((words.next()?, words.next()?))
}

/// Whether a person said that a key is the one of the machine; `None`: nobody is there to ask.
pub(crate) type Ask<'a> = &'a mut dyn FnMut(&str) -> Option<bool>;

/// The first contact with a machine whose key nobody named beforehand: shows the fingerprint and asks. It returns at once for a
/// machine that is pinned already, or that the person's own ssh knows by the same key.
pub(crate) fn first_contact_with(root: &Path, login: &str, port: u16, tools: &Tools, ask: Ask) -> Result<(), String> {
    if node::pins_for(root, login, port).is_some() {
        return Ok(());
    }
    let answer = (tools.scan)()?;
    let shown: Vec<(&str, String)> = answer.lines().filter(|line| !line.trim().is_empty() && !line.starts_with('#')).filter_map(|line| Some((line, (tools.fingerprint_of)(line)?))).collect();
    let known = (tools.known)();
    let is_known = |line: &str| known.lines().filter(|line| !line.starts_with(['#', '@'])).filter_map(key_of).any(|own| key_of(line) == Some(own));
    let wanted = match shown.iter().find(|(line, _)| is_known(line)) {
        Some((_, fingerprint)) => fingerprint,
        None => {
            // a machine that the person's ssh knows by another key of the same kind is another machine now
            let same_kind = |line: &str| known.lines().filter_map(key_of).any(|(kind, _)| key_of(line).is_some_and(|(of, _)| of == kind));
            let warning = if shown.iter().any(|(line, _)| same_kind(line)) { "\nssh knows this machine by ANOTHER key" } else { "" };
            let first = ["ssh-ed25519", "ecdsa-", "ssh-rsa"].iter().find_map(|kind| shown.iter().find(|(line, _)| key_of(line).is_some_and(|(of, _)| of.starts_with(kind))));
            let (line, fingerprint) = first.ok_or_else(|| format!("{login} shows no key that ssh knows"))?;
            let kind = key_of(line).map_or("", |(kind, _)| kind);
            let text = format!("first contact with {login}, port {port}\n{kind} {fingerprint}{warning}");
            match ask(&format!("{text}\nIs this the key of that machine? (there: ssh-keygen -lf /etc/ssh/ssh_host_ed25519_key.pub) Type yes:")) {
                Some(true) => fingerprint,
                Some(false) => return Err("the key was not confirmed. Nothing was sent".to_string()),
                None => return Err(format!("{text}\nNobody is there to confirm the key, and nothing was sent. Read it on that machine and name it: --host-key SHA256:...")),
            }
        }
    };
    confirm_with(root, login, port, wanted, &Tools { scan: &|| Ok(answer.clone()), ..*tools })
}

/// [`first_contact_with`] the programs of ssh and the terminal of the person.
pub fn first_contact(root: &Path, login: &str, port: u16) -> Result<(), String> {
    with_ssh(login, port, |tools| first_contact_with(root, login, port, tools, &mut crate::secrets::ask_on_the_terminal))
}

fn with_ssh<T>(login: &str, port: u16, then: impl FnOnce(&Tools) -> T) -> T {
    let host = login.rsplit_once('@').map_or(login, |(_, host)| host);
    then(&Tools { scan: &|| keyscan(host, port), fingerprint_of: &keygen_fingerprint, known: &|| known_to_the_person(host, port) })
}

/// What the `known_hosts` of the person has for the machine; empty without such a file.
fn known_to_the_person(host: &str, port: u16) -> String {
    let name = if port == 22 { host.to_string() } else { format!("[{host}]:{port}") };
    // (it ends with 1 when there is none)
    question::answer(Program::on_path("ssh-keygen"), &["-F", &name]).unwrap_or_default()
}

/// Pins the key with the fingerprint `wanted` for the host of `login` at `port` in the `known_hosts` of the store at `root`.
pub(crate) fn confirm_with(root: &Path, login: &str, port: u16, wanted: &str, tools: &Tools) -> Result<(), String> {
    if !valid_fingerprint(wanted) {
        return Err(format!("--host-key {wanted:?} is not SHA256: and 43 characters, as ssh-keygen -lf prints it"));
    }
    let answer = (tools.scan)()?;
    let shown: Vec<(&str, String)> = answer
        .lines()
        .filter(|line| !line.trim().is_empty() && !line.starts_with('#'))
        .filter_map(|line| Some((line, (tools.fingerprint_of)(line)?)))
        .collect();
    let Some((line, _)) = shown.iter().find(|(_, fingerprint)| fingerprint == wanted) else {
        let seen: Vec<&str> = shown.iter().map(|(_, fingerprint)| fingerprint.as_str()).collect();
        return Err(format!(
            "the machine shows no key with that fingerprint (it shows {}): it is not the machine you meant, or the fingerprint is of another key. Nothing was sent",
            if seen.is_empty() { "none".to_string() } else { seen.join(", ") }
        ));
    };
    let (kind, key) = key_of(line).ok_or("ssh-keyscan answered a line that is no key")?;
    let name = node::pinned_name(login, port);
    let file = root.join("known_hosts");
    private::make_folder(root).map_err(|e| fsio::io_error(root, &e))?;
    fsio::locked(&file, || {
        let before = match fs::read_to_string(&file) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(e) => return Err(fsio::io_error(&file, &e)),
        };
        let pinned: Vec<(&str, &str)> = before.lines().filter(|l| node::names_host(l, &name)).filter_map(key_of).collect();
        if pinned.contains(&(kind, key)) {
            return Ok(());
        }
        if !pinned.is_empty() {
            return Err(format!(
                "another key was confirmed for this machine before. Nothing was sent. When the machine was set up again, take the old one out: ssh-keygen -f '{}' -R '{name}'",
                file.display()
            ));
        }
        let newline = if before.is_empty() || before.ends_with('\n') { "" } else { "\n" };
        fsio::write_whole(&file, format!("{before}{newline}{name} {kind} {key}\n"))
    })
}

/// [`confirm_with`] the programs of ssh on this computer.
pub fn confirm(root: &Path, login: &str, port: u16, wanted: &str) -> Result<(), String> {
    with_ssh(login, port, |tools| confirm_with(root, login, port, wanted, tools))
}

/// How long a machine has to show its keys.
const SCAN_WITHIN: Duration = Duration::from_secs(40);
/// The most that is read of what a machine shows. A key takes less than 1 KB.
const MOST_SHOWN: usize = 64 * 1024;

fn keyscan(host: &str, port: u16) -> Result<String, String> {
    // a host that starts with `-` would be an option of ssh-keyscan (-f reads a file)
    if host.is_empty() || host.starts_with('-') || host.contains(char::is_whitespace) {
        return Err(format!("{host:?} is empty, starts with a dash or holds a space"));
    }
    let port = port.to_string();
    let words = ["-T", "8", "-p", &port, "-t", "ed25519,ecdsa,rsa", "--", host];
    // `-T` counts for each step of it, and a machine can let each one wait. A machine that shows some of its keys is not refused for the others.
    let run = Run::new(Program::on_path("ssh-keyscan"), words, Env::ours(&[SYSTEM]), Time::AtMost(SCAN_WITHIN)).err(Output::Dropped);
    let ran = run.out(Output::Kept(Cap::first(MOST_SHOWN))).run().map_err(|e| e.to_string())?;
    if ran.out.bytes.is_empty() {
        return Err(format!("ssh-keyscan got no key from {host}:{port}"));
    }
    Ok(ran.out.text().into_owned())
}

fn keygen_fingerprint(line: &str) -> Option<String> {
    let said = question::answer_to_text(Program::on_path("ssh-keygen"), &["-lf", "-"], &format!("{line}\n"))?;
    fingerprint_in(&said).map(str::to_string)
}

#[cfg(test)]
#[path = "host_key_test.rs"]
mod tests;
