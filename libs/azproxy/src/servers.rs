//! The servers of the person, as AzWorkspace keeps them: a name, a login, an ssh port, the host key that was confirmed and a
//! reference to the key that signs in. AzWorkspace is the master of the list (a team shares it) and writes one file for each
//! server into `<home>/servers/NAME`; this program only reads them, so `azproxy install --server NAME` needs no login, no
//! port and no host key to be typed a second time.
//!
//! ```text
//! azproxy-server 1
//! written-by AzWorkspace 0.1.0      (optional)
//! login root@pages.example.org
//! ssh-port 22
//! host-key SHA256:nThbg6kXUpJWGl7E1IGOCspRomTxdCARLviKw6E5SY8      (optional)
//! key store azlin-workspace-ssh-main-3f9a                          (optional; or: key file /home/me/.ssh/id_ed25519)
//! ```
//!
//! A key is never in the file: `key store NAME` names an entry of the key store of the app, `key file PATH` a file on this
//! computer. The format is written here once, so the app writes it with [`ServerEntry::to_text`] and nobody keeps a second
//! description of it. The lines are in this order, and a line that is not one of these is refused (as for every file of
//! azproxy: a reader never skips what it does not know).

use std::path::PathBuf;

use azdrive_cli::tools::exit::Failure;

use crate::{
    home::{split_login, valid_name, NAME_MAX},
    sshkey,
    strict::Lines,
};

/// The first line of a server file.
pub const SERVER_HEADER: &str = "azproxy-server 1";
/// The longest `written-by` line.
const WRITTEN_BY_MAX: usize = 80;

/// Where the key that signs in is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KeyRef {
    /// An entry of the key store of the app (the name is the one of [`crate::sshkey`]).
    Store(String),
    /// A key file on this computer.
    File(PathBuf),
}

impl KeyRef {
    /// The reference as a path, the way a record of a proxy and an ssh target carry it: a file is its path, an entry of the key
    /// store is `store:NAME` ([`crate::sshkey::store_key`]).
    #[must_use]
    pub fn path(&self) -> PathBuf {
        match self {
            KeyRef::Store(name) => sshkey::store_key(name),
            KeyRef::File(path) => path.clone(),
        }
    }
}

/// One server of the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServerEntry {
    pub name: String,
    /// `user@host`.
    pub login: String,
    pub ssh_port: u16,
    /// The fingerprint of the host key the person confirmed, as `SHA256:...`.
    pub host_key: Option<String>,
    pub key: Option<KeyRef>,
    /// The program that wrote the file (`AzWorkspace 0.1.0`), so that a person who finds it knows not to edit it.
    pub written_by: Option<String>,
}

/// Whether `text` is a fingerprint as `ssh-keygen -l` writes it: `SHA256:` and the base64 of 32 bytes, without padding.
#[must_use]
pub fn valid_fingerprint(text: &str) -> bool {
    text.strip_prefix("SHA256:").is_some_and(|digits| digits.len() == 43 && digits.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'/')))
}

impl ServerEntry {
    /// The file, in the format above.
    #[must_use]
    pub fn to_text(&self) -> String {
        let mut text = format!("{SERVER_HEADER}\n");
        if let Some(by) = &self.written_by {
            text.push_str(&format!("written-by {}\n", by.chars().filter(|c| !c.is_control()).take(WRITTEN_BY_MAX).collect::<String>()));
        }
        text.push_str(&format!("login {}\nssh-port {}\n", self.login, self.ssh_port));
        if let Some(host_key) = &self.host_key {
            text.push_str(&format!("host-key {host_key}\n"));
        }
        match &self.key {
            Some(KeyRef::Store(name)) => text.push_str(&format!("key store {name}\n")),
            Some(KeyRef::File(path)) => text.push_str(&format!("key file {}\n", path.display())),
            None => {}
        }
        text
    }

    /// The entry `name` from the text of its file.
    ///
    /// # Errors
    ///
    /// A config failure (78) for a file that is not exactly this shape, a login that is none, a port outside 1 to 65535, a
    /// fingerprint that is none or a key reference that is neither `store NAME` nor `file PATH`.
    pub fn parse(name: &str, text: &str) -> Result<ServerEntry, Failure> {
        let mut lines = Lines::new("a server file", text, SERVER_HEADER)?;
        let bad = |what: &str| Failure::config("server-bad", format!("the file of server {name:?} has a bad {what}"));
        let written_by = lines.optional("written-by")?.map(str::to_string);
        let login = lines.line("login")?.to_string();
        split_login(&login).map_err(|_| bad("login"))?;
        let ssh_port: u16 = lines.line("ssh-port")?.parse().ok().filter(|port| *port != 0).ok_or_else(|| bad("ssh-port"))?;
        let host_key = lines.optional("host-key")?.map(|text| if valid_fingerprint(text) { Ok(text.to_string()) } else { Err(bad("host-key")) }).transpose()?;
        let key = lines
            .optional("key")?
            .map(|text| match text.split_once(' ') {
                Some(("store", store)) if sshkey::valid_store_name(store) => Ok(KeyRef::Store(store.to_string())),
                Some(("file", path)) if !path.is_empty() => Ok(KeyRef::File(PathBuf::from(path))),
                _ => Err(bad("key")),
            })
            .transpose()?;
        lines.end()?;
        Ok(ServerEntry { name: name.to_string(), login, ssh_port, host_key, key, written_by })
    }

    /// Whether the entry can be written: a name that can be a file name, a login, a port, a fingerprint and a key reference that
    /// the reader would read.
    ///
    /// # Errors
    ///
    /// A usage failure (64) that names what is wrong.
    pub fn check(&self) -> Result<(), Failure> {
        if !valid_name(&self.name) {
            return Err(Failure::usage(format!("{:?} cannot name a server: use letters, digits, . _ - (at most {NAME_MAX})", self.name)));
        }
        let parsed = ServerEntry::parse(&self.name, &self.to_text()).map_err(|failure| Failure::usage(failure.message))?;
        if parsed != *self {
            return Err(Failure::usage(format!("the entry of server {:?} does not read back as it is: a key file path with a line break, or a written-by line that is too long", self.name)));
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "servers_test.rs"]
mod tests;
