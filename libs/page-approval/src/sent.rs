//! The sender's side: sending a page, taking it back, and what became of it. The list lies in one small file of the person's AzDrive.

use std::{collections::BTreeSet, path::Path};

use azlin_sdt::{
    asks::Group,
    text::{hex, unhex},
    tomlite::{self, Value},
    OwnerKeys,
};
use azul_crypto::{hash::sha256_parts, Rng};
use azul_storage::{ctl::Ctl, Drive};
use serde::{Deserialize, Serialize};

use crate::{
    admin::{Card, Decision, Verdict},
    place::{self, Part},
    request::{self, Id, Request, MAX_NAME, MAX_NOTE, MAX_STATEMENTS_BYTES},
    review, Refused,
};

/// The most bytes of the file.
const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024;
/// The most requests that are kept, the newest ones.
pub const MAX_SENT: usize = 200;

/// What became of a request.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum State {
    Waiting,
    Approved { by: String, at: u64, later: bool },
    Refused { by: String, at: u64, reason: String },
    Withdrawn,
    Expired,
}

/// One request that was sent.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sent {
    pub id: String,
    /// The drive it lies on, as AzDrive names its drives.
    pub drive: String,
    /// The fingerprint of the admin: only this key's decision counts.
    pub admin: String,
    pub admin_name: String,
    pub host: String,
    pub version: u64,
    pub build: String,
    pub note: String,
    pub issued: u64,
    pub until: u64,
    pub state: State,
}

/// What the person filled in.
pub struct Ask<'a> {
    /// The signed page.
    pub page: &'a Path,
    /// Where the texts of its statements may lie. They go along only when the page lists statements.
    pub statements: Option<&'a Path>,
    pub admin: &'a Card,
    pub name: &'a str,
    pub note: &'a str,
    /// How many days it waits, one of [`request::DAYS`].
    pub days: u64,
    pub now: u64,
}

/// Whether `texts` has the text of every statement that the page lists. The admin's side checks the texts themselves.
fn belongs(list: &str, texts: &str) -> Result<(), String> {
    let listed = azlin_sdt::asks::statements(list).map_err(|error| error.detail)?;
    let table = tomlite::parse(texts).map_err(|error| format!("line {}: {}", error.line, error.what))?;
    let Some(Value::Arr(rows)) = table.get("stmt") else { return Err("it holds no statement".to_string()) };
    let there: BTreeSet<&str> = rows
        .iter()
        .filter_map(|row| match row {
            Value::Table(row) => match row.get("handle") {
                Some(Value::Str(handle)) => Some(handle.as_str()),
                _ => None,
            },
            _ => None,
        })
        .collect();
    match listed.iter().filter(|ask| ask.group == Group::Statement).find(|ask| !there.contains(ask.word(4))) {
        Some(ask) => Err(format!("it has no text for the statement {}: package the page again", if ask.word(2).is_empty() { ask.word(4) } else { ask.word(2) })),
        None => Ok(()),
    }
}

/// Sends a page: checks the file as a proxy does, signs the request, and puts both on the drive.
///
/// # Errors
///
/// `package` for a file that a proxy would refuse, `other-key` for one that another key signed, `name` without a name, `statements` for
/// a text of statements that is too large or of another page, and the refusals of the drive and the disk.
pub fn send(drive: &dyn Drive, drive_id: &str, owner: &OwnerKeys, ask: &Ask<'_>, program_version: &str, rng: &mut dyn Rng, ctl: &dyn Ctl) -> Result<Sent, Refused> {
    let name = crate::plain(ask.name, MAX_NAME);
    if name.is_empty() {
        return Err(Refused::new("name", "a request has the name of its sender"));
    }
    if !request::DAYS.contains(&ask.days) {
        return Err(Refused::new("malformed", "a request waits 1, 7, 14 or 30 days"));
    }
    let package = review::open_file(ask.page, None, program_version)?;
    if package.file.sig.publisher != owner.publisher() {
        return Err(Refused::new("other-key", "another key signed this page: package it on this computer"));
    }
    let statements = match (ask.statements, &package.statements) {
        (Some(path), Some(list)) => {
            let text = place::read_private(path, MAX_STATEMENTS_BYTES).map_err(|refused| Refused::new("statements", refused.detail))?.filter(|text| !text.is_empty()).ok_or_else(|| Refused::new("statements", format!("{} is not there", path.display())))?;
            belongs(list, &text).map_err(|why| Refused::new("statements", format!("{}: {why}", path.display())))?;
            Some(text)
        }
        // a file of texts that lies there for another page stays on this computer
        _ => None,
    };
    let (file, size) = place::digest_of(ask.page)?;
    let request = Request {
        id: Request::new_id(rng)?,
        to: ask.admin.id.clone(),
        host: package.file.meta.site.hosts.first().cloned().unwrap_or_default(),
        version: package.file.meta.generated.as_ref().map_or(0, |generated| generated.version),
        build: package.file.build_id,
        file,
        size,
        statements: statements.as_ref().map(|text| (sha256_parts(&[text.as_bytes()]), text.len() as u64)),
        name,
        note: crate::plain(ask.note, MAX_NOTE),
        issued: ask.now,
        until: ask.now + ask.days * 86_400,
    };
    let text = request.sign(owner, rng)?;
    place::put_request(drive, &request.id, &text, ask.page, statements.as_deref().map(str::as_bytes), ctl)?;
    Ok(Sent {
        id: hex(&request.id),
        drive: drive_id.to_string(),
        admin: ask.admin.id.clone(),
        admin_name: ask.admin.name.clone(),
        host: request.host,
        version: request.version,
        build: hex(&request.build),
        note: request.note,
        issued: request.issued,
        until: request.until,
        state: State::Waiting,
    })
}

impl Sent {
    fn numbers(&self) -> Option<(Id, [u8; 32])> {
        Some((unhex::<16>(&self.id)?, unhex::<32>(&self.build)?))
    }

    /// Looks for the decision. A text that is not this admin's answer to this request changes nothing.
    ///
    /// # Errors
    ///
    /// `drive` when the drive does not answer.
    pub fn refresh(&mut self, drive: &dyn Drive, now: u64) -> Result<bool, Refused> {
        if !matches!(self.state, State::Waiting | State::Expired) {
            return Ok(false);
        }
        let Some((id, build)) = self.numbers() else { return Ok(false) };
        let text = match place::read_text(drive, &place::key(&id, Part::Decision)) {
            Ok(text) => text,
            Err(refused) if refused.code == "drive" => return Err(refused),
            Err(_) => None,
        };
        let state = match text.and_then(|text| Decision::open(&text, &self.admin, &id, &build, now).ok()) {
            Some(Decision { verdict: Verdict::Approved { later }, by, at, .. }) => State::Approved { by, at, later },
            Some(Decision { verdict: Verdict::Refused { reason }, by, at, .. }) => State::Refused { by, at, reason },
            None if self.until < now => State::Expired,
            None => State::Waiting,
        };
        let changed = state != self.state;
        self.state = state;
        Ok(changed)
    }

    /// Takes the request back: a signed note goes on the drive and the page goes away.
    ///
    /// # Errors
    ///
    /// `answered` when it does not wait any more, `drive` when the drive does not take the note.
    pub fn withdraw(&mut self, drive: &dyn Drive, owner: &OwnerKeys, rng: &mut dyn Rng) -> Result<(), Refused> {
        let Some((id, _)) = self.numbers().filter(|_| matches!(self.state, State::Waiting | State::Expired)) else {
            return Err(Refused::new("answered", "the request is answered"));
        };
        place::put_text(drive, &id, Part::Withdrawn, &request::withdrawal(&id, owner, rng)?)?;
        place::remove_files(drive, &id, &[Part::Page, Part::Statements]);
        self.state = State::Withdrawn;
        Ok(())
    }
}

/// The list of the person.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SentList {
    v: u32,
    /// The name the person sends under.
    pub name: String,
    /// The code of the person's key, to compare with the admin ([`crate::code_of`]).
    pub code: String,
    /// Newest first.
    pub list: Vec<Sent>,
}

impl SentList {
    /// Reads the file at `path`; a missing one is empty.
    ///
    /// # Errors
    ///
    /// `ledger` for a file that is damaged, `disk` for one that cannot be read.
    pub fn load(path: &Path) -> Result<SentList, Refused> {
        let Some(text) = place::read_private(path, MAX_FILE_BYTES)? else { return Ok(SentList { v: 1, ..SentList::default() }) };
        serde_json::from_str::<SentList>(&text).ok().filter(|list| list.v == 1).ok_or_else(|| Refused::new("ledger", format!("{} is damaged", path.display())))
    }

    /// Writes the file.
    ///
    /// # Errors
    ///
    /// `disk` when it cannot be written.
    pub fn save(&self, path: &Path) -> Result<(), Refused> {
        let text = serde_json::to_string_pretty(self).map_err(|error| Refused::new("disk", error.to_string()))?;
        place::replace_private(path, &text)
    }

    /// Adds a request in front.
    pub fn add(&mut self, sent: Sent) {
        self.list.insert(0, sent);
        self.list.truncate(MAX_SENT);
    }

    /// The request with this number.
    pub fn get_mut(&mut self, id: &str) -> Option<&mut Sent> {
        self.list.iter_mut().find(|sent| sent.id == id)
    }
}
