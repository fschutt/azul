//! The ways of an app out of its sandbox beside its database: a socket of the proxy for each, and the sign-in that is for this version alone.
//! As with the database, the runner opens a port on the loopback of its own network for each of them and passes it on ([`crate::dbdoor`]),
//! and the app finds it under the names that software for the web knows.

use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use crate::plan::plain_absolute;

/// The names under which an app finds its mail. The password is also the file `/run/secrets/SMTP_PASSWORD`.
pub static SMTP_HOST_ENV: &str = "SMTP_HOST";
pub static SMTP_PORT_ENV: &str = "SMTP_PORT";
pub static SMTP_USER_ENV: &str = "SMTP_USER";
pub static SMTP_PASSWORD_ENV: &str = "SMTP_PASSWORD";

/// The names under which an app finds the way to its hosts, as the programs for the web know them, and the list itself, with commas.
static PROXY_ENVS: [&str; 4] = ["HTTPS_PROXY", "HTTP_PROXY", "https_proxy", "http_proxy"];
static NO_PROXY_ENVS: [&str; 2] = ["NO_PROXY", "no_proxy"];
pub static HOSTS_ENV: &str = "AZL_HOSTS";
/// The certificate authorities, in the folder of the secrets: a package of PHP brings none.
pub static AUTHORITIES_FILE: &str = "azl-authorities.pem";
static AUTHORITIES: &str = include_str!("../../azci-tools/ca-bundle/ca-bundle.pem");
/// The most hosts of a version.
const MOST_HOSTS: usize = 64;

/// One door of the proxy.
#[derive(Clone, PartialEq, Eq)]
pub struct DoorLink {
    pub socket: PathBuf,
    pub user: String,
    pub password: String,
    /// The port on the loopback, once the runner has opened it.
    pub port: Option<u16>,
}

impl std::fmt::Debug for DoorLink {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("DoorLink").field("socket", &self.socket).field("user", &self.user).field("port", &self.port).finish_non_exhaustive()
    }
}

impl DoorLink {
    fn from_json(what: &str, value: &Value) -> Result<DoorLink, String> {
        let text = |name: &str, most: usize| -> Result<String, String> {
            let text = value.get(name).and_then(Value::as_str).ok_or_else(|| format!("\"{what}\" needs \"{name}\""))?;
            if text.is_empty() || text.len() > most || !text.bytes().all(|byte| byte.is_ascii_graphic()) {
                return Err(format!("\"{name}\" of \"{what}\" is empty, over {most} bytes, or has another character than a plain one"));
            }
            Ok(text.to_string())
        };
        let socket = PathBuf::from(text("socket", 107)?);
        if !plain_absolute(&socket) {
            return Err(format!("the socket {} is an absolute path without . and .. parts", Path::new(&socket).display()));
        }
        Ok(DoorLink { socket, user: text("user", 64)?, password: text("password", 256)?, port: None })
    }

    fn to_json(&self) -> Value {
        json!({ "socket": self.socket.display().to_string(), "user": self.user, "password": self.password })
    }
}

/// The ways out of one version.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Outside {
    /// Plain SMTP: the proxy hands the mails to the mail server that the owner of the site set.
    pub mail: DoorLink,
    /// The way to the hosts of the version, for one that names some.
    pub hosts: Option<Hosts>,
}

/// The way to the hosts that the version names in `reach`: a proxy for HTTPS that connects to them and to no other.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hosts {
    pub door: DoorLink,
    pub names: Vec<String>,
}

impl Hosts {
    fn from_json(value: &Value) -> Result<Hosts, String> {
        let wrong = || format!("\"names\" of \"hosts\" is a list of 1 to {MOST_HOSTS} names of hosts");
        let list = value.get("names").and_then(Value::as_array).filter(|list| (1..=MOST_HOSTS).contains(&list.len())).ok_or_else(wrong)?;
        let names = list.iter().map(|name| name.as_str().filter(|name| azlin_sdt::proxy::valid_host(name)).map(str::to_string)).collect::<Option<Vec<_>>>().ok_or_else(wrong)?;
        Ok(Hosts { door: DoorLink::from_json("hosts", value)?, names })
    }

    fn to_json(&self) -> Value {
        let mut value = self.door.to_json();
        value["names"] = json!(self.names);
        value
    }

    /// The address of the proxy as programs take it from their environment.
    fn address(&self, port: u16) -> String {
        format!("http://{}:{}@127.0.0.1:{port}", self.door.user, self.door.password)
    }
}

impl Outside {
    /// A short name for these ways: an app that was started with others has to start again. It tells nothing of the passwords.
    #[must_use]
    pub fn id(&self) -> String {
        azlin_sdt::text::hex(&azlin_sdt::suite::Suite::V3.digest(&[self.to_json().to_string().as_bytes()])[..8])
    }

    pub(crate) fn from_json(value: &Value) -> Result<Outside, String> {
        let hosts = match value.get("hosts") {
            None | Some(Value::Null) => None,
            Some(hosts) => Some(Hosts::from_json(hosts)?),
        };
        Ok(Outside { mail: DoorLink::from_json("mail", value.get("mail").ok_or("\"outside\" needs \"mail\"")?)?, hosts })
    }

    pub(crate) fn to_json(&self) -> Value {
        json!({ "mail": self.mail.to_json(), "hosts": self.hosts.as_ref().map(Hosts::to_json) })
    }

    /// The doors, for the runner to open a port for each.
    pub(crate) fn doors(&mut self) -> Vec<&mut DoorLink> {
        std::iter::once(&mut self.mail).chain(self.hosts.iter_mut().map(|hosts| &mut hosts.door)).collect()
    }

    /// The ports that are open.
    pub(crate) fn ports(&self) -> Vec<u16> {
        self.mail.port.into_iter().chain(self.hosts.iter().filter_map(|hosts| hosts.door.port)).collect()
    }

    /// The passwords, for the lines of a log to be cleaned of them, also as a program sends them (`Basic`, `AUTH PLAIN`).
    pub(crate) fn passwords(&self) -> Vec<String> {
        let plain = |door: &DoorLink, begin: &str, between: &str| azlin_sdt::text::base64_std(format!("{begin}{}{between}{}", door.user, door.password).as_bytes());
        let mail = [self.mail.password.clone(), azlin_sdt::text::base64_std(self.mail.password.as_bytes()), plain(&self.mail, "\0", "\0")];
        mail.into_iter().chain(self.hosts.iter().flat_map(|hosts| [hosts.door.password.clone(), plain(&hosts.door, "", ":")])).collect()
    }

    /// The files beside the secrets of the version.
    pub(crate) fn files(&self) -> Vec<(&'static str, String)> {
        std::iter::once((SMTP_PASSWORD_ENV, self.mail.password.clone())).chain(self.hosts.iter().map(|_| (AUTHORITIES_FILE, AUTHORITIES.to_string()))).collect()
    }
}

/// Adds the names of the ways out, and gives the usual ones that the version names itself the values of the door: what stands there leads to
/// a server that no app can reach. `plain` are the variables that everybody may read, `hidden` the ones with a secret.
///
/// # Errors
///
/// A sentence when a port is not open.
pub(crate) fn names(plain: &mut Vec<(String, String)>, hidden: &mut Vec<(String, String)>, outside: &Outside) -> Result<(), String> {
    let mail = &outside.mail;
    let port = mail.port.ok_or("the port to the mail is not open")?;
    let own = [(SMTP_HOST_ENV, "127.0.0.1".to_string()), (SMTP_PORT_ENV, port.to_string()), (SMTP_USER_ENV, mail.user.clone())];
    let is_own = |name: &str| name == SMTP_PASSWORD_ENV || own.iter().any(|(own, _)| *own == name);
    plain.retain(|(name, _)| !is_own(name));
    hidden.retain(|(name, _)| !is_own(name));
    // Laravel, Symfony and what is made like them. A name that the version does not have is not added: it may mean something else there. Which mailer
    // an app takes (MAIL_MAILER) stays its own word: one that writes its mails into the log goes on doing so.
    // The same goes for `null://null` of Symfony. The file of a version has no place for a password that is no secret of the site, so the user name
    // asks for it too.
    let asks = |name: &str, have: &str, value: &str| (have == name && !value.starts_with("null:")) || (name == "MAIL_PASSWORD" && have == "MAIL_USERNAME");
    let is_there = |name: &str, plain: &[(String, String)], hidden: &[(String, String)]| plain.iter().chain(hidden).any(|(have, value)| asks(name, have, value));
    let usual = [("MAIL_HOST", "127.0.0.1".to_string()), ("MAIL_PORT", port.to_string()), ("MAIL_USERNAME", mail.user.clone()), ("MAIL_ENCRYPTION", String::new())];
    let url = format!("smtp://{}:{}@127.0.0.1:{port}", mail.user, mail.password);
    let secret = [("MAIL_PASSWORD", mail.password.clone()), ("MAILER_DSN", url.clone()), ("MAILER_URL", url)];
    let (usual, secret): (Vec<_>, Vec<_>) = (usual.into_iter().filter(|(name, _)| is_there(name, plain, hidden)).collect(), secret.into_iter().filter(|(name, _)| is_there(name, plain, hidden)).collect());
    let replaced = |name: &str| usual.iter().chain(&secret).any(|(new, _)| *new == name);
    plain.retain(|(name, _)| !replaced(name));
    hidden.retain(|(name, _)| !replaced(name));
    plain.extend(own.iter().cloned().chain(usual.iter().cloned()).map(|(name, value)| (name.to_string(), value)));
    hidden.extend(secret.iter().cloned().map(|(name, value)| (name.to_string(), value)));
    hidden.push((SMTP_PASSWORD_ENV.to_string(), mail.password.clone()));
    let Some(hosts) = &outside.hosts else { return Ok(()) };
    let port = hosts.door.port.ok_or("the port to the hosts is not open")?;
    let is_new = |name: &str| name == HOSTS_ENV || PROXY_ENVS.iter().chain(&NO_PROXY_ENVS).any(|new| *new == name);
    plain.retain(|(name, _)| !is_new(name));
    hidden.retain(|(name, _)| !is_new(name));
    plain.extend(NO_PROXY_ENVS.map(|name| (name.to_string(), "127.0.0.1,localhost".to_string())));
    plain.push((HOSTS_ENV.to_string(), hosts.names.join(",")));
    // The login is in the address, so it stays out of the command line.
    hidden.extend(PROXY_ENVS.map(|name| (name.to_string(), hosts.address(port))));
    Ok(())
}

#[cfg(test)]
#[path = "outside_test.rs"]
mod tests;
