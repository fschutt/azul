//! `azdrive deliver restore`: puts messages of the storage back into a mailbox.
//!
//! A device that holds the drive's key opens the copies and sends them to the server, over the SSH
//! connection the server is set up with. This side reads them from its standard input and imports them
//! over the loopback address, with the password of the mailbox that the copy uses anyway. The storage
//! credential and the drive's key are never on the server.
//!
//! The input is a row of frames ([`azlin_drop::frame`]), up to the end of the input.
//!
//! A message that is there already (the same bytes with the same time) is left alone, so a run that
//! stopped is run again. Each message that is put back gets a `kept` line in the journal: the copy
//! program neither copies it a second time nor deletes it after the delay of the rule.

use std::{collections::HashMap, io::Read};

use azlin_drop::{
    frame::{Frame, MAX_LINE_BYTES},
    handover::sha256_hex,
    DropMeta, Folder,
};

use crate::{
    engine::{lock_state, read_password, Engine, Paths},
    jmap::{Folders, Jmap, JmapConnect, JmapError, NewEmail, When, PAGE, QUERY_PAGE},
    journal::{Event, Journal, Step},
    rules::{mailbox_id, MAX_MESSAGE_BYTES},
    time::Clock,
};

/// The most pages of messages of one second that are compared with the one to import.
const MAX_SAME_SECOND_PAGES: usize = 200;

/// What a run did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Restored {
    pub restored: u64,
    /// There already.
    pub present: u64,
    pub failed: u64,
    /// The codes of what went wrong, in order, each once.
    pub errors: Vec<String>,
}

impl Restored {
    fn fail(&mut self, code: String) {
        self.failed += 1;
        if !self.errors.contains(&code) {
            self.errors.push(code);
        }
    }
}

/// The next frame, `None` at the end of the input.
fn next(input: &mut dyn Read) -> Result<Option<(DropMeta, Vec<u8>)>, String> {
    let mut line = Vec::new();
    let mut byte = [0u8; 1];
    loop {
        let n = input.read(&mut byte).map_err(|_| "input-read".to_string())?;
        if n == 0 {
            return if line.is_empty() {
                Ok(None)
            } else {
                Err("frame-bad".to_string())
            };
        }
        if byte[0] == b'\n' {
            break;
        }
        line.push(byte[0]);
        if line.len() > MAX_LINE_BYTES {
            return Err("frame-bad".to_string());
        }
    }
    let head: Frame = serde_json::from_slice(&line).map_err(|_| "frame-bad".to_string())?;
    if head.meta.v != 1 || head.len > MAX_MESSAGE_BYTES {
        return Err("frame-bad".to_string());
    }
    let mut message = Vec::new();
    input
        .take(head.len)
        .read_to_end(&mut message)
        .map_err(|_| "input-read".to_string())?;
    if message.len() as u64 != head.len {
        return Err("frame-cut".to_string());
    }
    Ok(Some((head.meta, message)))
}

/// The id of the message with these bytes and this time, when the account has it already.
fn there(
    jmap: &mut dyn Jmap,
    folders: &Folders,
    received: u64,
    message: &[u8],
) -> Result<Option<String>, JmapError> {
    let second = When {
        after: Some(received),
        before: Some(received.saturating_add(1)),
    };
    let hash = sha256_hex(message);
    for folder in folders.ids() {
        for page in 0..MAX_SAME_SECOND_PAGES {
            let ids = jmap.query(folder, second, page * QUERY_PAGE, QUERY_PAGE)?.ids;
            for chunk in ids.chunks(PAGE) {
                for info in jmap.get(chunk)? {
                    if info.size != message.len() as u64 {
                        continue;
                    }
                    if sha256_hex(&jmap.download(&info.blob_id, message.len().max(1))?) == hash {
                        return Ok(Some(info.id));
                    }
                }
            }
            if ids.len() < QUERY_PAGE {
                break;
            }
        }
    }
    Ok(None)
}

fn place_of(meta: &DropMeta) -> &str {
    match (&meta.place, meta.folder) {
        (Some(place), _) => place,
        (None, Folder::Inbox) => "Inbox",
        (None, Folder::Spam) => "Spam",
    }
}

/// Puts the messages of `input` back into the mailbox `address` of the rule file.
///
/// # Errors
///
/// A code when nothing can be put back: `busy` (the copy program runs: it is stopped first), the codes of
/// the rule file, `mailbox-unknown`, the codes of the password file, or that Stalwart did not answer.
pub fn run(
    paths: &Paths,
    address: &str,
    clock: &dyn Clock,
    connect: &dyn JmapConnect,
    input: &mut dyn Read,
) -> Result<Restored, String> {
    let _lock = lock_state(&paths.state)?;
    let rules = Engine::rules_at(paths)?;
    let rule = rules
        .mailboxes
        .iter()
        .find(|rule| rule.address == address)
        .ok_or_else(|| "mailbox-unknown".to_string())?;
    let id = mailbox_id(&rule.address);
    let password = read_password(&rule.password_file).map_err(|code| format!("{code}:{id}"))?;
    let code = |e: &JmapError| format!("{}:{id}", e.code());
    let mut jmap = connect
        .connect(&rules.jmap, &rule.login, &password)
        .map_err(|e| code(&e))?;
    let mut journal = Journal::open(&paths.state).map_err(|_| "state-unusable".to_string())?;
    let account = jmap.account();
    if journal.mailbox(&id).account.as_deref() != Some(account.as_str()) {
        journal
            .append(&Event::new(clock.now(), &id, Step::Account).value(&account))
            .map_err(|_| "journal-write".to_string())?;
    }
    let mut places: HashMap<String, String> = HashMap::new();
    let mut folders = jmap.folders().map_err(|e| code(&e))?;
    let mut out = Restored::default();
    while let Some((meta, message)) = next(input)? {
        match there(jmap.as_mut(), &folders, meta.received, &message) {
            Ok(Some(email)) => {
                // The storage has it: it is not copied again and not deleted. When the answer of an earlier run was
                // lost, the copy program may have taken it for new mail since.
                if !journal.item(&id, &email).is_some_and(|item| item.step.is_end()) {
                    journal
                        .append(&Event::new(clock.now(), &id, Step::Kept).email(&email))
                        .map_err(|_| "journal-write".to_string())?;
                }
                out.present += 1;
                continue;
            }
            Ok(None) => {}
            Err(e @ (JmapError::Down(_) | JmapError::Denied | JmapError::Quota)) => return Err(code(&e)),
            Err(e) => {
                out.fail(code(&e));
                continue;
            }
        }
        let place = place_of(&meta).to_string();
        let folder = match places.get(&place) {
            Some(folder) => folder.clone(),
            None => match jmap.folder_for(&place) {
                Ok(folder) => {
                    places.insert(place, folder.clone());
                    // a folder that was just made is looked at from now on
                    folders = jmap.folders().map_err(|e| code(&e))?;
                    folder
                }
                Err(e) => {
                    out.fail(code(&e));
                    continue;
                }
            },
        };
        let email = NewEmail {
            bytes: &message,
            folder: &folder,
            received_at: meta.received,
            keywords: &meta.keywords,
        };
        match jmap.import(&email) {
            Ok(email) => {
                journal
                    .append(&Event::new(clock.now(), &id, Step::Kept).email(&email))
                    .map_err(|_| "journal-write".to_string())?;
                out.restored += 1;
            }
            Err(e @ (JmapError::Down(_) | JmapError::Denied | JmapError::Quota)) => return Err(code(&e)),
            Err(e) => out.fail(code(&e)),
        }
    }
    Ok(out)
}

#[cfg(test)]
#[path = "restore_test.rs"]
mod restore_test;
