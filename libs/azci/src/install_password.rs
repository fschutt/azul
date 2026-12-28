//! `azci install --ssh USER@HOST --password`: a machine that has only a password, as a company mails it. The person sees the fingerprint of the machine and
//! says yes, types the password at the terminal, and the key goes in; the work is the shared one of AzWorkspace (`ssh_password`). After the key was seen to
//! work, and after a yes, password sign-in goes off. Then the machine is installed over the key like every other one.
//!
//! The password is never an argument, a variable or a line of a log. A machine that wants a new one gets one that azci makes, and keeps it in the
//! keyring; without a keyring it stays as it is.

use std::{
    io::{BufRead, IsTerminal, Read},
    path::{Path, PathBuf},
};

use azlin_secrets::Keyring;
use azworkspace_core::{
    key_store::KeyStore,
    limits::Limits,
    ssh::{check_host_key, pin, HostTrust, OpenSsh, PolicySsh, SshTransport, Target},
    ssh_keys,
    ssh_password::{first_login, turn_off_password, FirstIn, PasswordWay},
    ssh_russh::RusshSsh,
    stalwart_plan::Secret,
    words::{Outcome, Words},
};

use crate::{job::Store, keychain, node};

/// The questions to the person, for the tests a part of its own.
pub(crate) trait Person {
    /// A yes to the question; everything else is a no.
    fn says_yes(&mut self, question: &str) -> bool;
    /// # Errors
    ///
    /// No terminal, or the person gave up.
    fn password(&mut self, question: &str) -> Result<Secret, String>;
    fn tell(&mut self, line: &str);
}

struct AtTerminal;

impl Person for AtTerminal {
    fn says_yes(&mut self, question: &str) -> bool {
        eprintln!("{question} y or n");
        let mut line = String::new();
        std::io::stdin().is_terminal() && std::io::stdin().lock().take(16).read_line(&mut line).is_ok() && matches!(line.trim(), "y" | "Y" | "yes" | "Yes")
    }

    fn password(&mut self, question: &str) -> Result<Secret, String> {
        crate::hidden_input::ask(question).map(|text| Secret::new(&text))
    }

    fn tell(&mut self, line: &str) {
        eprintln!("AzCI: {line}");
    }
}

/// The keyring of the person as the key store of the shared code.
struct Ring(Box<dyn Keyring>);

impl KeyStore for Ring {
    fn put(&self, name: &str, key: &Secret) -> Outcome<()> {
        self.0.put(name, key.expose().as_bytes()).map_err(|_| Words::new("azworkspace-key-store-failed").arg("name", name))
    }

    fn get(&self, name: &str) -> Outcome<Option<Secret>> {
        let found = self.0.get(name).map_err(|_| Words::new("azworkspace-key-store-failed").arg("name", name))?;
        found.map(|bytes| std::str::from_utf8(&bytes).map(Secret::new).map_err(|_| Words::new("azworkspace-key-store-failed").arg("name", name))).transpose()
    }

    fn remove(&self, name: &str) -> Outcome<()> {
        self.0.remove(name).map_err(|_| Words::new("azworkspace-key-store-failed").arg("name", name))
    }
}

fn sentence(words: &Words) -> String {
    let host = words.get("host").unwrap_or("the machine");
    match words.key.as_str() {
        "azworkspace-ssh-password-refused" => format!("{host} did not take the password for {}. Nothing was changed", words.get("user").unwrap_or("this user")),
        "azworkspace-ssh-keys-only" => format!("{host} takes no password, only a key: add your public key in the console of its company, and leave --password out"),
        "azworkspace-ssh-password-expired" => format!("{host} wants a new password and did not take the one of azci: change it in the console of its company, and then this line again"),
        "azworkspace-key-store-failed" => format!("{host} wants a new password, and azci has no keyring here to keep one: change it in the console of its company, and then this line again"),
        "azworkspace-ssh-key-add-failed" => format!("the key could not be written on {host}. Password sign-in is as it was"),
        "azworkspace-ssh-key-test-failed" => format!("the key is on {host}, and the sign-in with it did not work. Password sign-in is as it was"),
        "azworkspace-password-off-not-root" => "this user may not change the settings of ssh there".to_string(),
        "azworkspace-password-off-no-dropin" => "its ssh reads no folder of settings (sshd_config.d)".to_string(),
        "azworkspace-password-off-still-on" => "an earlier line of its settings wins".to_string(),
        "azworkspace-password-off-still-offered" => "asked from here, it still takes a password".to_string(),
        "azworkspace-password-off-invalid" | "azworkspace-password-off-reload-failed" | "azworkspace-password-off-failed" => "its ssh did not take the setting, which was taken back".to_string(),
        _ => crate::install::describe_ssh(words),
    }
}

/// Puts the key on `target`, whose password the person types.
///
/// # Errors
///
/// A sentence for the person. Password sign-in is as it was then.
pub(crate) fn bring_key(person: &mut dyn Person, scan: &dyn SshTransport, with: &dyn Fn(Secret) -> Outcome<Box<dyn PasswordWay>>, key_ssh: &dyn SshTransport, store: &dyn KeyStore, target: &Target, public_line: &str) -> Result<(), String> {
    let limits = Limits::default();
    let host = &target.host;
    match check_host_key(scan, &target.known_hosts, host, target.port).map_err(|words| sentence(&words))? {
        HostTrust::Pinned { .. } => {}
        HostTrust::New(key) => {
            person.tell(&format!("{host} shows the fingerprint {} ({})", key.fingerprint, key.algorithm));
            person.tell("compare it with the one in the console of its company, when that shows one");
            if !person.says_yes(&format!("Send the password to {host}?")) {
                return Err("no password was sent, and nothing was changed".to_string());
            }
            pin(&target.known_hosts, &key).map_err(|words| sentence(&words))?;
        }
        HostTrust::Changed { seen, .. } => return Err(format!("{host} shows another fingerprint than before ({}): no password was sent. Somebody may be in between, or the machine was set up anew", seen.fingerprint)),
    }
    let password = person.password(&format!("Password of {}@{host}: ", target.user))?;
    let way = with(password).map_err(|words| sentence(&words))?;
    match first_login(way.as_ref(), key_ssh, store, target, public_line, &limits).map_err(|words| sentence(&words))? {
        FirstIn::KeyAdded => person.tell(&format!("the key is on {host}, and it works")),
        FirstIn::KeyWasThere => person.tell(&format!("the key was on {host} already, and it works")),
        FirstIn::Renewed => person.tell(&format!("the key is on {host}, and it works. {host} wanted a new password: azci made one, and it is in your keyring")),
    }
    if person.says_yes(&format!("Turn password sign-in off on {host}? The key stays")) {
        match turn_off_password(key_ssh, target, &limits) {
            Ok(()) => person.tell(&format!("{host} takes keys only now")),
            // the key is in: the machine is installed all the same
            Err(words) => person.tell(&format!("password sign-in stays on: {}", sentence(&words))),
        }
    }
    Ok(())
}

/// The public line beside the key file.
fn public_line(key: &Path) -> Result<String, String> {
    let mut name = key.as_os_str().to_os_string();
    name.push(".pub");
    let file = PathBuf::from(name);
    let text = std::fs::read_to_string(&file).map_err(|e| format!("{}: {e}. ssh-keygen -y -f {} > {} makes it", file.display(), key.display(), file.display()))?;
    text.lines().map(str::trim).find(|line| !line.is_empty()).map(str::to_string).ok_or_else(|| format!("{} is empty", file.display()))
}

/// The part of `install --ssh` that comes first for a machine with a password. `args`: the words of the install, without `--password`.
///
/// # Errors
///
/// A sentence for the person.
pub fn first(store: &Store, args: &[String]) -> Result<(), String> {
    let told = node::AddArgs::parse(args)?;
    if told.by_name {
        return Err("--password goes with --ssh USER@HOST".to_string());
    }
    if told.allow_classical {
        return Err("azci sends a password over a post-quantum connection only: leave --allow-classical-kex out, or put the key there in the console of the company".to_string());
    }
    let (login, port) = node::parse_target(&told.target)?;
    let (user, host) = login.split_once('@').ok_or("name the user too: --ssh USER@HOST")?;
    let key = match told.key {
        Some(key) => std::path::absolute(&key).map_err(|e| crate::fsio::io_error(Path::new(&key), &e))?,
        None => node::usual_key(&crate::nodehome::home_folder().ok_or("the folder of the person is unknown; name the key with --key FILE")?)?,
    };
    let line = public_line(&key)?;
    if let Some(fingerprint) = &told.host_key {
        crate::host_key::confirm(&store.root, &login, port, fingerprint)?;
    }
    let target = Target { host: host.to_string(), port, user: user.to_string(), key_path: key, known_hosts: store.root.join("known_hosts") };
    let now = crate::clock::now_s();
    let key_ssh = PolicySsh::new(OpenSsh::default(), None, now).map_err(|words| sentence(&words))?;
    // the connection with the password shows no key: it only needs one to be made
    let spare = ssh_keys::generate("azci").map_err(|words| sentence(&words))?;
    let with = |password: Secret| -> Outcome<Box<dyn PasswordWay>> { Ok(Box::new(RusshSsh::new(&Secret::from_string(spare.private_pem.clone()), None, now)?.with_password(password))) };
    bring_key(&mut AtTerminal, &key_ssh, &with, &key_ssh, &Ring(keychain::keyring(keychain::Dialogs::Allowed)), &target, &line)
}

#[cfg(test)]
#[path = "install_password_test.rs"]
mod tests;
