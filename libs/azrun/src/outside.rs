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
}

impl Outside {
    /// A short name for these ways: an app that was started with others has to start again. It tells nothing of the passwords.
    #[must_use]
    pub fn id(&self) -> String {
        azlin_sdt::text::hex(&azlin_sdt::suite::Suite::V3.digest(&[self.to_json().to_string().as_bytes()])[..8])
    }

    pub(crate) fn from_json(value: &Value) -> Result<Outside, String> {
        Ok(Outside { mail: DoorLink::from_json("mail", value.get("mail").ok_or("\"outside\" needs \"mail\"")?)? })
    }

    pub(crate) fn to_json(&self) -> Value {
        json!({ "mail": self.mail.to_json() })
    }

    /// The doors, for the runner to open a port for each.
    pub(crate) fn doors(&mut self) -> Vec<&mut DoorLink> {
        vec![&mut self.mail]
    }

    /// The ports that are open.
    pub(crate) fn ports(&self) -> Vec<u16> {
        self.mail.port.into_iter().collect()
    }

    /// The passwords, for the lines of a log to be cleaned of them.
    pub(crate) fn passwords(&self) -> Vec<String> {
        vec![self.mail.password.clone()]
    }

    /// The files beside the secrets of the version.
    pub(crate) fn files(&self) -> Vec<(&'static str, String)> {
        vec![(SMTP_PASSWORD_ENV, self.mail.password.clone())]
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
    // Laravel, Symfony and what is made like them. A name that the version does not have is not added: it may mean something else there.
    let is_there = |name: &str, plain: &[(String, String)], hidden: &[(String, String)]| plain.iter().chain(hidden).any(|(have, _)| have == name);
    let usual = [("MAIL_MAILER", "smtp".to_string()), ("MAIL_HOST", "127.0.0.1".to_string()), ("MAIL_PORT", port.to_string()), ("MAIL_USERNAME", mail.user.clone()), ("MAIL_ENCRYPTION", String::new())];
    let secret = [("MAIL_PASSWORD", mail.password.clone()), ("MAILER_DSN", format!("smtp://{}:{}@127.0.0.1:{port}", mail.user, mail.password))];
    let (usual, secret): (Vec<_>, Vec<_>) = (usual.into_iter().filter(|(name, _)| is_there(name, plain, hidden)).collect(), secret.into_iter().filter(|(name, _)| is_there(name, plain, hidden)).collect());
    let replaced = |name: &str| usual.iter().chain(&secret).any(|(new, _)| *new == name);
    plain.retain(|(name, _)| !replaced(name));
    hidden.retain(|(name, _)| !replaced(name));
    plain.extend(own.iter().cloned().chain(usual.iter().cloned()).map(|(name, value)| (name.to_string(), value)));
    hidden.extend(secret.iter().cloned().map(|(name, value)| (name.to_string(), value)));
    hidden.push((SMTP_PASSWORD_ENV.to_string(), mail.password.clone()));
    Ok(())
}

#[cfg(test)]
#[path = "outside_test.rs"]
mod tests;
