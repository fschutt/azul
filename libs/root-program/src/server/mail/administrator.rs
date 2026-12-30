//! A new password for the administrator of the mail server, and with it an end for every sign-in from before.
//!
//! The password alone is not enough: a token that an administrator took before it stays good for an hour, whatever the password is, and the mail server
//! cannot take back a single one. So it gets a new key for its tokens as well. The key comes second, when the new password was taken: a try that goes back
//! to the old password signs nobody out. With another key and the start that follows no token of before is good any more, and every app that signed in
//! with one signs in again.
//!
//! The order does not need the old password. When the server loses its power in the middle, the order can be sent again and sets both files anew.

use std::{collections::BTreeMap, path::Path, time::Duration};

use azlin_known::Read;
use azlin_orders::{
    server::{Carried, Content, Place},
    Digest, Left, Rng, SecretText, Shown,
};
use azul_crypto::compat::sha256;
use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde::Serialize;
use serde_json::json;
use zeroize::Zeroizing;

use super::{made, random, Administered, Changed, Domain, MailServer, ADMINISTRATOR, ADMINISTRATOR_MOST};
use crate::{
    mail::{Done, No},
    server::system::{Answered, System},
};

/// What the mail server gets as its environment. Its line for the administrator has the hash of the password and never the password.
pub(super) const ENVIRONMENT: &str = "/etc/stalwart/stalwart.env";
pub(super) const SERVICE: &str = "stalwart.service";
/// The line with the hash.
const RECOVERY: &str = "STALWART_RECOVERY_ADMIN";
/// How long the mail server may take to stop and start. It ends its connections first.
pub(super) const TO_START: Duration = Duration::from_secs(120);
/// How often it is asked whether it answers, once a second.
const TRIES: u32 = 60;

/// How the mail server is told the password: `admin:{SHA256}...`. 192 random bits need no slow hash.
pub(super) fn hash_of(password: &str) -> String {
    format!("admin:{{SHA256}}{}", STANDARD.encode(sha256(password.as_bytes())))
}

/// Both files that hold the password: the one for the mail server, and the one from which this program reads it.
struct Files {
    environment: Content,
    administrator: Content,
}

/// Which password the administrator has, for [`WholeServer::administrator`](crate::mail::ways::WholeServer::administrator). It is read from the file of the
/// mail server, and so it is another one also when somebody brought an old copy of the server back.
pub(super) fn current(place: &Place) -> Result<Shown, No> {
    let Read::Known(content) = place.read(Path::new(ENVIRONMENT), ADMINISTRATOR_MOST) else { return Err(No::Administrator) };
    let text = std::str::from_utf8(&content.bytes).map_err(|_| No::Administrator)?;
    let mut values = text.lines().filter_map(|line| line.strip_prefix(RECOVERY)?.strip_prefix('='));
    match (values.next(), values.next()) {
        (Some(value), None) => Ok(Digest::of(format!("azlin administrator {value}").as_bytes()).to_string()[..16].into()),
        (Some(_), Some(_)) | (None, _) => Err(No::Administrator),
    }
}

/// The text with another value in the line `name=...`. The line has to be there once.
fn with_value(text: &[u8], name: &str, value: &str) -> Result<Zeroizing<Vec<u8>>, No> {
    let text = std::str::from_utf8(text).map_err(|_| No::Administrator)?;
    let mut new = Zeroizing::new(Vec::with_capacity(text.len() + name.len() + value.len() + 2));
    let mut found = 0;
    for line in text.lines() {
        match line.strip_prefix(name).and_then(|rest| rest.strip_prefix('=')) {
            Some(_) => {
                found += 1;
                for part in [name, "=", value] {
                    new.extend_from_slice(part.as_bytes());
                }
            }
            None => new.extend_from_slice(line.as_bytes()),
        }
        new.push(b'\n');
    }
    if found == 1 { Ok(new) } else { Err(No::Administrator) }
}

impl Files {
    fn read(place: &Place) -> Result<Files, No> {
        let read = |path: &str| match place.read(Path::new(path), ADMINISTRATOR_MOST) {
            Read::Known(content) => Ok(content),
            Read::NotThere => Err(No::NotThere),
            Read::NotKnown(_) => Err(No::Administrator),
        };
        Ok(Files { environment: read(ENVIRONMENT)?, administrator: read(ADMINISTRATOR)? })
    }

    /// The same files with another password.
    fn with(&self, password: &SecretText) -> Result<Files, No> {
        let named = with_value(&self.administrator.bytes, "STALWART_USER", "admin")?;
        Ok(Files {
            environment: Content { bytes: with_value(&self.environment.bytes, RECOVERY, &hash_of(password.expose()))?, mode: 0o600 },
            administrator: Content { bytes: with_value(&named, "STALWART_PASSWORD", password.expose())?, mode: 0o600 },
        })
    }

    /// Writes both, starts the mail server anew and waits until it answers to the password in them.
    fn take_up(&self, server: &dyn MailServer, system: &dyn System, place: &Place) -> Result<(), No> {
        // systemd reads the first one as root, and gives the mail server what is in it
        place
            .put(Path::new(ENVIRONMENT), &self.environment)
            .and_then(|()| place.put(Path::new(ADMINISTRATOR), &self.administrator))
            .map_err(|_| No::NotWritten)?;
        restart(server, system, place)
    }
}

/// Starts the mail server anew, and waits until it answers to the password in the file.
pub(super) fn restart(server: &dyn MailServer, system: &dyn System, place: &Place) -> Result<(), No> {
    match system.run("systemctl", &["restart", SERVICE], "", TO_START) {
        Answered::Well(_) => {}
        Answered::Badly | Answered::NotThere | Answered::NoAnswer => return Err(No::NotStarted),
    }
    until_it_answers(server, place)
}

pub(super) fn until_it_answers(server: &dyn MailServer, place: &Place) -> Result<(), No> {
    let mut last = No::NotUp;
    for _ in 0..TRIES {
        let asked = Administered::new(server, place).and_then(|mail| mail.ask(&json!([["x:Domain/get", { "ids": null, "properties": ["name"] }, "d"]])));
        match asked.and_then(|mut answers| answers.list::<Domain>("x:Domain/get", "d")) {
            Ok(_) => return Ok(()),
            // it is still starting: until it listens itself, another account can listen in its place and gets nothing
            Err(no) => last = no,
        }
        server.wait();
    }
    Err(last)
}

/// `{"@type": "Value", "secret": "..."}`
#[derive(Serialize)]
#[serde(tag = "@type")]
enum Key<'a> {
    Value { secret: &'a str },
}

pub(super) fn renew(server: &dyn MailServer, system: &dyn System, place: &Place, rng: &mut dyn Rng) -> Carried<Done, No> {
    let ready = |rng: &mut dyn Rng| -> Result<_, No> {
        let old = Files::read(place)?;
        let new = old.with(&made(rng)?)?;
        let key = Zeroizing::new(STANDARD.encode(*random::<32>(rng)?));
        Ok((old, new, key))
    };
    let (old, new, key) = match ready(rng) {
        Ok(ready) => ready,
        Err(no) => return Carried::No(no),
    };
    if let Err(why) = new.take_up(server, system, place) {
        let left = match old.take_up(server, system, place) {
            Ok(()) => Left::AsBefore,
            Err(_) => Left::NotKnown,
        };
        return Carried::Stopped { why, left };
    }
    // the new password is in force
    let stopped = |why| Carried::Stopped { why, left: Left::Changed };
    let mail = match Administered::new(server, place) {
        Ok(mail) => mail,
        Err(why) => return stopped(why),
    };
    let one = |name, what| BTreeMap::from([(name, what)]);
    match mail.set("x:OidcProvider/set", "singleton", BTreeMap::from([("update", BTreeMap::from([("singleton", one("encryptionKey", Key::Value { secret: &key }))]))])) {
        Changed::Made => {}
        Changed::No(_) | Changed::NotKnown => return stopped(No::OldTokens),
    }
    match restart(server, system, place) {
        Ok(()) => Carried::Done(Done::NewAdministrator),
        Err(why) => stopped(why),
    }
}

#[cfg(test)]
#[path = "administrator_test.rs"]
mod administrator_test;
