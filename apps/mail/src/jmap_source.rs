//! A JMAP account's mail as the sync sees a server of IMAP folders.
//!
//! The sync (`sync.rs`) wants folders whose messages have UIDs that never change. JMAP has mailboxes and emails
//! with ids, and an email may be in several mailboxes. This module is the translation:
//!
//! - A mailbox is a folder, named by its path of names (`Projects/2026`); the Inbox is `INBOX`; the roles
//!   (sent, drafts, trash, junk, archive, all, flagged) are the special-use attributes.
//! - An email in a mailbox is a message with a UID: the pair (email id, mailbox id) gets its UID the first time it
//!   is seen, in the order the mail arrived, and keeps it. The pairs, their UIDs and the keywords are the
//!   mirror, kept in `jmap.json` next to the mail, with the state strings of the server.
//! - A session reads what changed since the state of the mirror (`Email/changes`) and updates the mirror from it;
//!   a server that no longer knows that state (`cannotCalculateChanges`) is read whole, and nothing is renumbered
//!   by that: a pair that is still there keeps its UID.
//! - Keywords are flags (`$seen` is `\Seen`); setting a flag, moving, copying and deleting are `Email/set`.
//! - A message body is downloaded as a blob: the stored file is the message as the server has it.
//!
//! Push is not here: the window listens to the server's event stream on a connection of its own
//! ([`crate::event_stream`]), so that this file's mirror has one writer.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    sync::Arc,
};

use azmail_core::jmap::{
    self, flag_of_keyword, keyword_of_flag, mailbox_path, Credentials, EmailInfo, Jmap, JmapError, Mailbox,
    MAX_BLOB,
};
use azul_storage::Transport;
use serde::{Deserialize, Serialize};

use crate::{
    account::{Account, AuthKind, Protocol, Secret, Security},
    folders::ServerMailbox,
    mutf7,
    store::MailStore,
    sync::{MailSource, MessageMeta, Selected, SyncError, UidFlags},
};

/// The file of the mirror, in the account's mail folder.
pub const MIRROR_FILE: &str = "jmap.json";
const MIRROR_FORMAT: &str = "azmail.jmap";

/// An email as the mirror has it: its keywords, and its UID in each mailbox it is in.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
struct Rec {
    /// The keywords, sorted.
    #[serde(default)]
    k: Vec<String>,
    /// Mailbox id to UID.
    #[serde(default)]
    m: BTreeMap<String, u32>,
}

/// What a sync keeps of the server between two runs.
#[derive(Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
struct Mirror {
    #[serde(default)]
    format: String,
    #[serde(default)]
    version: u32,
    /// The UIDVALIDITY of every folder of the account: new when the mirror is, so that a lost mirror renumbers
    /// the folders as a server that renumbered does.
    #[serde(default)]
    uidvalidity: u32,
    #[serde(default)]
    next_uid: u32,
    /// The state of the emails the mirror is up to date with; empty: read everything.
    #[serde(default)]
    email_state: String,
    #[serde(default)]
    emails: BTreeMap<String, Rec>,
}

impl Mirror {
    fn take_uid(&mut self) -> Result<u32, SyncError> {
        if self.next_uid == 0 {
            self.next_uid = 1;
        }
        // The UIDs from this floor up are the ones of mail written here.
        if self.next_uid >= crate::send::LOCAL_UID_FLOOR - 1 {
            return Err(SyncError::Protocol(String::from(
                "this JMAP account has had more messages than AzMail numbers",
            )));
        }
        let uid = self.next_uid;
        self.next_uid += 1;
        Ok(uid)
    }
}

fn read_mirror(store: &MailStore, now: i64) -> Result<Mirror, SyncError> {
    match store.get(MIRROR_FILE) {
        Ok(bytes) => {
            let mirror: Mirror = serde_json::from_slice(&bytes).map_err(|e| {
                SyncError::Storage(format!(
                    "{MIRROR_FILE} cannot be read ({e}); it is left as it is, so that no message is numbered twice"
                ))
            })?;
            if !mirror.format.is_empty() && mirror.format != MIRROR_FORMAT {
                return Err(SyncError::Storage(format!("{MIRROR_FILE} is not an AzMail file")));
            }
            Ok(mirror)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Mirror {
            // Never 0 or 1: a state file of another numbering would otherwise be taken for this one.
            uidvalidity: u32::try_from(now & 0x7fff_ffff).unwrap_or(2).max(2),
            ..Mirror::default()
        }),
        Err(e) => Err(SyncError::Storage(e.to_string())),
    }
}

/// How a JMAP failure reads in the sync's words.
fn failed(e: JmapError) -> SyncError {
    match e {
        JmapError::Http(_) => SyncError::Connect(e.to_string()),
        JmapError::Auth(why) => SyncError::Auth(why),
        other => SyncError::Protocol(other.to_string()),
    }
}

/// The special-use attribute of a JMAP mailbox role.
fn attribute_of_role(role: &str) -> Option<&'static str> {
    Some(match role {
        "sent" => "\\Sent",
        "drafts" => "\\Drafts",
        "trash" => "\\Trash",
        "junk" => "\\Junk",
        "archive" => "\\Archive",
        "all" => "\\All",
        "flagged" => "\\Flagged",
        _ => return None,
    })
}

/// `5-Dec-2025` (IMAP's date) as the start of that day, UTC, for a JMAP filter.
fn day_start(imap_date: &str) -> Option<String> {
    let date = chrono::NaiveDate::parse_from_str(imap_date.trim(), "%d-%b-%Y").ok()?;
    Some(format!("{}T00:00:00Z", date.format("%Y-%m-%d")))
}

/// A signed-in JMAP session and the mirror of the account.
pub struct JmapSource {
    jmap: Jmap,
    store: MailStore,
    mirror: Mirror,
    /// The mailboxes of this session, and the server names of them.
    boxes: Vec<Mailbox>,
    names: HashMap<String, String>,
    boxes_loaded: bool,
    /// The emails read in this session (the blob and the size are not kept in the mirror).
    info: HashMap<String, EmailInfo>,
    /// The mirror is up to date with the server as of this session's first look.
    refreshed: bool,
    /// The mailbox the last `select` opened.
    selected: Option<String>,
}

impl JmapSource {
    /// Signs in at the account's server. `transport` is the HTTP client (`AzulTransport::foreign` in the app).
    ///
    /// # Errors
    ///
    /// The connection or the sign-in failed, the server has no mail, or the mirror cannot be read.
    pub fn connect(
        account: &Account,
        secret: &Secret,
        transport: Arc<dyn Transport>,
        store: MailStore,
        now: i64,
    ) -> Result<JmapSource, SyncError> {
        JmapSource::from_session(JmapSource::connect_client(account, secret, transport)?, store, now)
    }

    /// Signs in at the account's server and reads the session, without the mirror of its mail: what a command that
    /// is no part of Send / Receive (the rules' Sieve script) needs.
    ///
    /// # Errors
    ///
    /// The connection or the sign-in failed, or the server has no mail.
    pub fn connect_client(account: &Account, secret: &Secret, transport: Arc<dyn Transport>) -> Result<Jmap, SyncError> {
        let Protocol::Jmap { session_url } = &account.protocol else {
            return Err(SyncError::Protocol(String::from("this is not a JMAP account")));
        };
        let url = match session_url.trim() {
            "" => jmap::well_known_url(account.imap.host.trim(), account.imap.port, account.security != Security::Plain),
            typed => typed.to_string(),
        };
        let credentials = match account.auth {
            AuthKind::Xoauth2 => Credentials::bearer(Secret::new(crate::oauth::access_token(secret.expose()))),
            AuthKind::Password => Credentials::basic(&account.username, secret.clone()),
        };
        Jmap::connect(transport, &url, &credentials).map_err(failed)
    }

    /// A source over a session that is signed in: [`JmapSource::connect`]'s end, and where a test starts.
    ///
    /// # Errors
    ///
    /// The mirror cannot be read.
    pub fn from_session(client: Jmap, store: MailStore, now: i64) -> Result<JmapSource, SyncError> {
        let mirror = read_mirror(&store, now)?;
        Ok(JmapSource {
            jmap: client,
            store,
            mirror,
            boxes: Vec::new(),
            names: HashMap::new(),
            boxes_loaded: false,
            info: HashMap::new(),
            refreshed: false,
            selected: None,
        })
    }

    /// The client, for what the source does not do itself (sending).
    pub fn client(&self) -> &Jmap {
        &self.jmap
    }

    fn save_mirror(&mut self) -> Result<(), SyncError> {
        self.mirror.format = MIRROR_FORMAT.to_string();
        self.mirror.version = 1;
        let bytes = serde_json::to_vec(&self.mirror)
            .map_err(|e| SyncError::Storage(format!("{MIRROR_FILE}: {e}")))?;
        self.store
            .put(MIRROR_FILE, &bytes)
            .map_err(|e| SyncError::Storage(e.to_string()))
    }

    /// Reads the mailboxes (once a session, and again after a change of them).
    fn load_boxes(&mut self) -> Result<(), SyncError> {
        if self.boxes_loaded {
            return Ok(());
        }
        let (boxes, _state) = self.jmap.mailboxes().map_err(failed)?;
        self.names.clear();
        for mailbox in &boxes {
            if let Some(name) = server_name(&boxes, mailbox) {
                self.names.insert(name, mailbox.id.clone());
            }
        }
        self.boxes = boxes;
        self.boxes_loaded = true;
        Ok(())
    }

    fn mailbox_id(&self, server_name: &str) -> Result<String, SyncError> {
        self.names
            .get(server_name)
            .cloned()
            .ok_or_else(|| SyncError::Protocol(format!("the server has no mailbox {}", mutf7::decode(server_name))))
    }

    /// The selected mailbox's id.
    fn open_mailbox(&self) -> Result<String, SyncError> {
        self.selected
            .clone()
            .ok_or_else(|| SyncError::Protocol(String::from("no mailbox is open")))
    }

    /// Brings the mirror up to date: what changed since its state, or everything.
    fn refresh(&mut self) -> Result<(), SyncError> {
        if self.refreshed {
            return Ok(());
        }
        if self.mirror.email_state.is_empty() {
            self.read_everything()?;
        } else {
            match self.jmap.email_changes(&self.mirror.email_state) {
                Ok(changes) => self.apply(changes)?,
                Err(e) if e.is_method("cannotCalculateChanges") => self.read_everything()?,
                Err(e) => return Err(failed(e)),
            }
        }
        self.save_mirror()?;
        self.refreshed = true;
        Ok(())
    }

    fn read_everything(&mut self) -> Result<(), SyncError> {
        let ids = self.jmap.all_email_ids().map_err(failed)?;
        let (emails, _missing, mut state) = self.jmap.emails(&ids).map_err(failed)?;
        if state.is_empty() {
            state = self.jmap.email_state().map_err(failed)?;
        }
        let present: HashSet<String> = emails.iter().map(|e| e.id.clone()).collect();
        self.install(emails)?;
        // What the server no longer has leaves the mirror: the sync takes the message out of the folder.
        self.mirror.emails.retain(|id, _| present.contains(id));
        self.mirror.email_state = state;
        Ok(())
    }

    fn apply(&mut self, changes: jmap::Changes) -> Result<(), SyncError> {
        for id in &changes.destroyed {
            self.mirror.emails.remove(id);
        }
        let wanted: Vec<String> = changes
            .created
            .iter()
            .chain(&changes.updated)
            .filter(|id| !changes.destroyed.contains(id))
            .cloned()
            .collect();
        let (emails, missing, _) = self.jmap.emails(&wanted).map_err(failed)?;
        for id in missing {
            self.mirror.emails.remove(&id);
        }
        self.install(emails)?;
        self.mirror.email_state = changes.new_state;
        Ok(())
    }

    /// Enters the emails into the mirror: a pair that is known keeps its UID, a new one gets the next, in the order
    /// the mail arrived. A mailbox the email left is forgotten.
    fn install(&mut self, mut emails: Vec<EmailInfo>) -> Result<(), SyncError> {
        emails.sort_by(|a, b| (a.received, &a.id).cmp(&(b.received, &b.id)));
        for email in emails {
            let mut rec = self.mirror.emails.remove(&email.id).unwrap_or_default();
            rec.m.retain(|mailbox, _| email.mailboxes.contains(mailbox));
            for mailbox in &email.mailboxes {
                if !rec.m.contains_key(mailbox) {
                    rec.m.insert(mailbox.clone(), self.mirror.take_uid()?);
                }
            }
            rec.k = email.keywords.iter().cloned().collect();
            self.mirror.emails.insert(email.id.clone(), rec);
            self.info.insert(email.id.clone(), email);
        }
        Ok(())
    }

    /// (UID, email id) of the messages of a mailbox, by UID.
    fn members(&self, mailbox: &str) -> Vec<(u32, String)> {
        let mut out: Vec<(u32, String)> = self
            .mirror
            .emails
            .iter()
            .filter_map(|(id, rec)| rec.m.get(mailbox).map(|uid| (*uid, id.clone())))
            .collect();
        out.sort_unstable();
        out
    }

    /// The email ids of `uids` in the open mailbox.
    fn emails_of(&self, uids: &[u32]) -> Result<Vec<String>, SyncError> {
        let mailbox = self.open_mailbox()?;
        let wanted: HashSet<u32> = uids.iter().copied().collect();
        Ok(self
            .members(&mailbox)
            .into_iter()
            .filter(|(uid, _)| wanted.contains(uid))
            .map(|(_, id)| id)
            .collect())
    }

    /// The server's word on emails the mirror knows but this session has not read (their blob, size, date).
    fn read_info(&mut self, ids: &[String]) -> Result<(), SyncError> {
        let missing: Vec<String> = ids.iter().filter(|id| !self.info.contains_key(*id)).cloned().collect();
        if missing.is_empty() {
            return Ok(());
        }
        let (emails, _, _) = self.jmap.emails(&missing).map_err(failed)?;
        for email in emails {
            self.info.insert(email.id.clone(), email);
        }
        Ok(())
    }

    fn flags_of(&self, id: &str) -> Vec<String> {
        self.mirror
            .emails
            .get(id)
            .map(|rec| rec.k.iter().map(|k| flag_of_keyword(k)).collect())
            .unwrap_or_default()
    }

    /// Makes the mailboxes of `path` (`A/B/C`) that are not there; returns the id of the last.
    fn ensure_path(&mut self, path: &str) -> Result<String, SyncError> {
        let mut parent: Option<String> = None;
        let mut walked = Vec::new();
        for part in path.split('/').filter(|p| !p.is_empty()) {
            walked.push(part.replace('/', "\u{2215}"));
            let here = walked.join("/");
            let found = self
                .boxes
                .iter()
                .find(|m| mailbox_path(&self.boxes, &m.id).as_deref() == Some(here.as_str()))
                .map(|m| m.id.clone());
            let id = match found {
                Some(id) => id,
                None => {
                    let real = part.replace('\u{2215}', "/");
                    let id = self.jmap.create_mailbox(&real, parent.as_deref()).map_err(failed)?;
                    self.boxes.push(Mailbox {
                        id: id.clone(),
                        name: real,
                        parent_id: parent.clone(),
                        role: None,
                        total: 0,
                        unread: 0,
                    });
                    id
                }
            };
            parent = Some(id);
        }
        parent.ok_or_else(|| SyncError::Protocol(String::from("the folder needs a name")))
    }

    /// The mailboxes are read again at the next look.
    fn boxes_changed(&mut self) {
        self.boxes_loaded = false;
    }
}

/// The name the sync knows a mailbox by: `INBOX`, or the path of names in modified UTF-7.
fn server_name(boxes: &[Mailbox], mailbox: &Mailbox) -> Option<String> {
    if mailbox.role.as_deref() == Some("inbox") && mailbox.parent_id.is_none() {
        return Some(String::from("INBOX"));
    }
    Some(mutf7::encode(&mailbox_path(boxes, &mailbox.id)?))
}

impl MailSource for JmapSource {
    fn list(&mut self) -> Result<Vec<ServerMailbox>, SyncError> {
        self.load_boxes()?;
        Ok(self
            .boxes
            .iter()
            .filter_map(|mailbox| {
                Some(ServerMailbox {
                    name: server_name(&self.boxes, mailbox)?,
                    delimiter: Some(String::from("/")),
                    attributes: mailbox
                        .role
                        .as_deref()
                        .and_then(attribute_of_role)
                        .map(|attribute| vec![attribute.to_string()])
                        .unwrap_or_default(),
                })
            })
            .collect())
    }

    fn select(&mut self, server_name: &str) -> Result<Selected, SyncError> {
        self.load_boxes()?;
        let id = self.mailbox_id(server_name)?;
        self.refresh()?;
        let exists = self.members(&id).len();
        self.selected = Some(id);
        Ok(Selected {
            uidvalidity: self.mirror.uidvalidity,
            uid_next: Some(self.mirror.next_uid.max(1)),
            exists: u32::try_from(exists).unwrap_or(u32::MAX),
        })
    }

    fn search_from(&mut self, first: u32) -> Result<Vec<u32>, SyncError> {
        let mailbox = self.open_mailbox()?;
        Ok(self
            .members(&mailbox)
            .into_iter()
            .map(|(uid, _)| uid)
            .filter(|uid| *uid >= first)
            .collect())
    }

    fn fetch_meta(&mut self, uids: &[u32]) -> Result<Vec<MessageMeta>, SyncError> {
        let mailbox = self.open_mailbox()?;
        let wanted: HashSet<u32> = uids.iter().copied().collect();
        let members: Vec<(u32, String)> = self
            .members(&mailbox)
            .into_iter()
            .filter(|(uid, _)| wanted.contains(uid))
            .collect();
        let ids: Vec<String> = members.iter().map(|(_, id)| id.clone()).collect();
        self.read_info(&ids)?;
        Ok(members
            .into_iter()
            .filter_map(|(uid, id)| {
                let info = self.info.get(&id)?;
                Some(MessageMeta {
                    uid,
                    size: Some(info.size).filter(|size| *size > 0),
                    flags: self.flags_of(&id),
                    internal_date: Some(info.received).filter(|at| *at > 0),
                })
            })
            .collect())
    }

    fn fetch_bodies(&mut self, uids: &[u32]) -> Result<Vec<(u32, Vec<u8>)>, SyncError> {
        let mailbox = self.open_mailbox()?;
        let wanted: HashSet<u32> = uids.iter().copied().collect();
        let members: Vec<(u32, String)> = self
            .members(&mailbox)
            .into_iter()
            .filter(|(uid, _)| wanted.contains(uid))
            .collect();
        let ids: Vec<String> = members.iter().map(|(_, id)| id.clone()).collect();
        self.read_info(&ids)?;
        let mut out = Vec::with_capacity(members.len());
        for (uid, id) in members {
            let Some(blob) = self.info.get(&id).map(|info| info.blob_id.clone()).filter(|b| !b.is_empty()) else {
                continue;
            };
            match self.jmap.download(&blob, MAX_BLOB) {
                Ok(bytes) => out.push((uid, bytes)),
                // The message went since the list was read: the next sync takes it out.
                Err(JmapError::Status(404, _)) => {}
                Err(e) => return Err(failed(e)),
            }
        }
        Ok(out)
    }

    fn all_flags(&mut self, exists: u32) -> Result<Option<UidFlags>, SyncError> {
        if exists == 0 {
            return Ok(Some(Vec::new()));
        }
        let mailbox = self.open_mailbox()?;
        Ok(Some(
            self.members(&mailbox)
                .into_iter()
                .map(|(uid, id)| (uid, self.flags_of(&id)))
                .collect(),
        ))
    }

    fn store_flags(&mut self, uids: &[u32], flag: &str, on: bool) -> Result<(), SyncError> {
        let Some(keyword) = keyword_of_flag(flag) else {
            return Ok(());
        };
        let ids = self.emails_of(uids)?;
        if ids.is_empty() {
            return Ok(());
        }
        self.jmap.set_keyword(&ids, &keyword, on).map_err(failed)?;
        for id in &ids {
            if let Some(rec) = self.mirror.emails.get_mut(id) {
                rec.k.retain(|k| *k != keyword);
                if on {
                    rec.k.push(keyword.clone());
                    rec.k.sort();
                }
            }
        }
        self.save_mirror()
    }

    fn move_messages(&mut self, uids: &[u32], to_server_name: &str) -> Result<(), SyncError> {
        let from = self.open_mailbox()?;
        let to = self.mailbox_id(to_server_name)?;
        let ids = self.emails_of(uids)?;
        if ids.is_empty() || from == to {
            return Ok(());
        }
        self.jmap.move_emails(&ids, &from, &to).map_err(failed)?;
        for id in &ids {
            let uid = self.uid_in(id, &to)?;
            if let Some(rec) = self.mirror.emails.get_mut(id) {
                rec.m.remove(&from);
                if let Some(uid) = uid {
                    rec.m.insert(to.clone(), uid);
                }
            }
        }
        self.save_mirror()
    }

    fn copy_messages(&mut self, uids: &[u32], to_server_name: &str) -> Result<(), SyncError> {
        let to = self.mailbox_id(to_server_name)?;
        let ids = self.emails_of(uids)?;
        if ids.is_empty() {
            return Ok(());
        }
        self.jmap.add_to_mailbox(&ids, &to).map_err(failed)?;
        for id in &ids {
            let uid = self.uid_in(id, &to)?;
            if let (Some(rec), Some(uid)) = (self.mirror.emails.get_mut(id), uid) {
                rec.m.insert(to.clone(), uid);
            }
        }
        self.save_mirror()
    }

    fn delete_messages(&mut self, uids: &[u32]) -> Result<(), SyncError> {
        let from = self.open_mailbox()?;
        let ids = self.emails_of(uids)?;
        if ids.is_empty() {
            return Ok(());
        }
        // An email that is in another mailbox as well stays there; the others are deleted.
        let (also_elsewhere, only_here): (Vec<String>, Vec<String>) = ids.into_iter().partition(|id| {
            self.mirror.emails.get(id).is_some_and(|rec| rec.m.len() > 1)
        });
        if !also_elsewhere.is_empty() {
            self.jmap.remove_from_mailbox(&also_elsewhere, &from).map_err(failed)?;
            for id in &also_elsewhere {
                if let Some(rec) = self.mirror.emails.get_mut(id) {
                    rec.m.remove(&from);
                }
            }
        }
        if !only_here.is_empty() {
            self.jmap.destroy_emails(&only_here).map_err(failed)?;
            for id in &only_here {
                self.mirror.emails.remove(id);
            }
        }
        self.save_mirror()
    }

    fn search_since(&mut self, since: &str) -> Result<Option<Vec<u32>>, SyncError> {
        let Some(after) = day_start(since) else {
            return Ok(None);
        };
        let mailbox = self.open_mailbox()?;
        let ids = self
            .jmap
            .query_all(&serde_json::json!({ "inMailbox": mailbox, "after": after }))
            .map_err(failed)?;
        Ok(Some(self.uids_of(&mailbox, &ids)))
    }

    fn search_text(&mut self, words: &[&str]) -> Result<Option<Vec<u32>>, SyncError> {
        if words.is_empty() {
            return Ok(Some(Vec::new()));
        }
        let mailbox = self.open_mailbox()?;
        let conditions: Vec<serde_json::Value> =
            words.iter().map(|word| serde_json::json!({ "text": word })).collect();
        let filter = serde_json::json!({
            "operator": "AND",
            "conditions": [{ "inMailbox": mailbox }, { "operator": "AND", "conditions": conditions }]
        });
        let ids = self.jmap.query_all(&filter).map_err(failed)?;
        Ok(Some(self.uids_of(&mailbox, &ids)))
    }

    fn create_folder(&mut self, server_name: &str) -> Result<(), SyncError> {
        self.load_boxes()?;
        self.ensure_path(&mutf7::decode(server_name))?;
        self.boxes_changed();
        Ok(())
    }

    fn rename_folder(&mut self, from: &str, to: &str) -> Result<(), SyncError> {
        self.load_boxes()?;
        let id = self.mailbox_id(from)?;
        let path = mutf7::decode(to);
        let mut parts: Vec<&str> = path.split('/').filter(|p| !p.is_empty()).collect();
        let Some(name) = parts.pop() else {
            return Err(SyncError::Protocol(String::from("the folder needs a name")));
        };
        let parent = if parts.is_empty() { None } else { Some(self.ensure_path(&parts.join("/"))?) };
        self.jmap
            .update_mailbox(&id, Some(&name.replace('\u{2215}', "/")), Some(parent.as_deref()))
            .map_err(failed)?;
        self.boxes_changed();
        Ok(())
    }

    fn delete_folder(&mut self, server_name: &str) -> Result<(), SyncError> {
        self.load_boxes()?;
        let id = self.mailbox_id(server_name)?;
        self.jmap.destroy_mailbox(&id, true).map_err(failed)?;
        // The emails that were only in it are gone: the mirror forgets the pairs, the next look the emails.
        for rec in self.mirror.emails.values_mut() {
            rec.m.remove(&id);
        }
        self.mirror.emails.retain(|_, rec| !rec.m.is_empty());
        self.save_mirror()?;
        self.boxes_changed();
        Ok(())
    }

    fn append(
        &mut self,
        server_name: &str,
        bytes: &[u8],
        flags: &[&str],
        internal_date: Option<i64>,
    ) -> Result<(), SyncError> {
        self.load_boxes()?;
        let mailbox = self.mailbox_id(server_name)?;
        let keywords: Vec<String> = flags.iter().filter_map(|flag| keyword_of_flag(flag)).collect();
        let blob = self.jmap.upload(bytes, "message/rfc822").map_err(failed)?;
        self.jmap
            .import(&blob, &[mailbox.as_str()], &keywords, internal_date)
            .map_err(failed)?;
        // The new email is found by the next look at the server.
        self.refreshed = false;
        Ok(())
    }

}

impl JmapSource {
    /// The UID the email gets in `mailbox` when it is put there: `None` when it has one there already or the mirror
    /// does not know the email.
    fn uid_in(&mut self, id: &str, mailbox: &str) -> Result<Option<u32>, SyncError> {
        let needs = self.mirror.emails.get(id).is_some_and(|rec| !rec.m.contains_key(mailbox));
        if needs {
            Ok(Some(self.mirror.take_uid()?))
        } else {
            Ok(None)
        }
    }

    fn uids_of(&self, mailbox: &str, ids: &[String]) -> Vec<u32> {
        let wanted: HashSet<&str> = ids.iter().map(String::as_str).collect();
        let mut uids: Vec<u32> = self
            .members(mailbox)
            .into_iter()
            .filter(|(_, id)| wanted.contains(id.as_str()))
            .map(|(uid, _)| uid)
            .collect();
        uids.sort_unstable();
        uids
    }
}

#[cfg(test)]
#[path = "jmap_source_test.rs"]
mod jmap_source_test;
