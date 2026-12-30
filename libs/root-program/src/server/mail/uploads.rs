//! The limit for mail that is put into a mailbox.
//!
//! The mail server takes 1000 uploads and 50 MB for one mailbox in an hour, and each message that comes back out of the drive is an upload. So the limit is
//! raised while a large mailbox comes back:
//!
//! ```text
//! SetUploads many
//!   -> x:Jmap/get                      the limits of today, into /etc/azlin/jmap-limits.json
//!   -> x:Jmap/set { update: ... }      a million messages, a million megabytes
//!   -> systemctl restart stalwart.service
//! SetUploads usual                     the same with the limits from the file, which then goes
//! ```

use std::path::Path;

use azlin_known::Read;
use azlin_orders::{
    server::{Carried, Content, Place},
    Left,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use zeroize::Zeroizing;

use super::{administrator::restart, Administered, Changed, MailServer};
use crate::{
    mail::{Done, No, Uploads},
    server::system::System,
};

/// The limits from before, while they are raised. An app that broke off in between leaves it there, and the next one puts them back.
const BEFORE: &str = "/etc/azlin/jmap-limits.json";
const FILE_MOST: u64 = 4096;

/// Without a number there is no limit.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Limits {
    #[serde(rename = "maxUploadCount", default)]
    messages: Option<u64>,
    #[serde(rename = "uploadQuota", default)]
    bytes: Option<u64>,
}

static MANY: Limits = Limits { messages: Some(1_000_000), bytes: Some(1_000_000_000_000) };

impl Limits {
    /// Whether nothing would come of raising them.
    fn is_many(self) -> bool {
        let as_much = |limit: Option<u64>, many: Option<u64>| limit.is_none() || limit >= many;
        as_much(self.messages, MANY.messages) && as_much(self.bytes, MANY.bytes)
    }
}

/// The ones that the mail server has now.
fn today(mail: &Administered<'_>) -> Result<Limits, No> {
    let mut answers = mail.ask(&json!([["x:Jmap/get", { "ids": ["singleton"], "properties": ["maxUploadCount", "uploadQuota"] }, "l"]]))?;
    let all: Vec<Limits> = answers.list("x:Jmap/get", "l")?;
    match all[..] {
        [one] => Ok(one),
        _ => Err(No::Answer),
    }
}

/// The ones from before they were raised. `None` when they are the usual ones already.
fn before(place: &Place) -> Result<Option<Limits>, No> {
    match place.read(Path::new(BEFORE), FILE_MOST) {
        Read::Known(file) => serde_json::from_slice(&file.bytes).map(Some).map_err(|_| No::NotWritten),
        Read::NotThere => Ok(None),
        Read::NotKnown(_) => Err(No::NotWritten),
    }
}

/// Gives the mail server these limits, and starts it anew.
fn give(mail: &Administered<'_>, limits: Limits, server: &dyn MailServer, system: &dyn System, place: &Place) -> Result<(), Carried<Done, No>> {
    match mail.set("x:Jmap/set", "singleton", json!({ "update": { "singleton": limits } })) {
        Changed::Made => {}
        Changed::No(no) => return Err(Carried::No(no)),
        Changed::NotKnown => return Err(Carried::NotSeen),
    }
    restart(server, system, place).map_err(|why| Carried::Stopped { why, left: Left::Changed })
}

fn many(mail: &Administered<'_>, server: &dyn MailServer, system: &dyn System, place: &Place) -> Result<(), Carried<Done, No>> {
    let today = today(mail).map_err(Carried::No)?;
    if today.is_many() {
        return Ok(());
    }
    // a file that is there has the usual ones: only a part of the last raise is in the mail server then
    let is_first = before(place).map_err(Carried::No)?.is_none();
    if is_first {
        let bytes = serde_json::to_vec(&today).map_err(|_| Carried::No(No::NotWritten))?;
        let content = Content { bytes: Zeroizing::new(bytes), mode: 0o600 };
        let written = place.make_folder(Path::new("/etc/azlin"), 0o755).and_then(|()| place.put(Path::new(BEFORE), &content));
        written.map_err(|_| Carried::No(No::NotWritten))?;
    }
    let given = give(mail, MANY, server, system, place);
    if is_first && matches!(given, Err(Carried::No(_))) {
        // drop: the limits did not change. A file that stays has the ones of today, and is only wrong when somebody changes them by hand later
        let _ = place.remove(Path::new(BEFORE));
    }
    given
}

fn usual(mail: &Administered<'_>, server: &dyn MailServer, system: &dyn System, place: &Place) -> Result<(), Carried<Done, No>> {
    let Some(before) = before(place).map_err(Carried::No)? else { return Ok(()) };
    give(mail, before, server, system, place)?;
    // while the file is there, the next order for the usual limits sets them once more. That changes nothing
    place.remove(Path::new(BEFORE)).map_err(|_| Carried::Stopped { why: No::NotWritten, left: Left::Changed })
}

pub(super) fn set(server: &dyn MailServer, system: &dyn System, place: &Place, uploads: Uploads) -> Carried<Done, No> {
    let mail = match Administered::new(server, place) {
        Ok(mail) => mail,
        Err(no) => return Carried::No(no),
    };
    let set = match uploads {
        Uploads::Many => many(&mail, server, system, place),
        Uploads::Usual => usual(&mail, server, system, place),
    };
    match set {
        Ok(()) => Carried::Done(Done::Uploads(uploads)),
        Err(carried) => carried,
    }
}

#[cfg(test)]
#[path = "uploads_test.rs"]
mod uploads_test;
