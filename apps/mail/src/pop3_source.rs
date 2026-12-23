//! A POP3 account's maildrop as the sync sees a mailbox.
//!
//! POP3 has one mailbox, no flags, and message numbers that change from one session to the next. The sync
//! (`sync.rs`) wants a folder with UIDs that never change, so this module is the translation:
//!
//! - The one mailbox is `INBOX`; every other folder of a POP3 account is on this computer
//!   (`local_actions.rs`).
//! - A message's unique id (`UIDL`) gets a UID the first time it is listed, in the order the server lists it, and
//!   keeps it. The ids and their UIDs are in `pop3.json` next to the mail. A message is downloaded once: a UID
//!   at or below the folder's last UID is never asked for again, and a message that is deleted here comes
//!   back never, on a server that keeps it too.
//! - Taking a message off the server ("delete after download") happens after the sync has written the message
//!   and recorded it ([`MailSource::stored`]), never before, and the server carries the deletion out when the
//!   session ends ([`MailSource::close`]). A crash in between leaves the message on the server, and the next
//!   session deletes it, having found it stored.
//! - What this computer knows of a message that the server does not (read, starred) is in the folder's own
//!   files: the sync asks the server for no flags (`all_flags`: `None`) and changes none.
//!
//! The connection is TLS from the first byte (port 995), or encrypted with `STLS` (port 110) before anything is
//! signed in; unencrypted only to a test server on this computer.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    io::{Read, Write},
    path::Path,
};

use azmail_core::pop3::{Capabilities, Pop3, Pop3Error, MAX_MESSAGE};
use azmail_core::tls::TlsMemory;
use serde::{Deserialize, Serialize};

use crate::{
    account::{Account, AuthKind, Protocol, Secret, Security},
    folders::ServerMailbox,
    imap_client::{connect_tcp, tls_stream_remembering, Transport},
    store::MailStore,
    sync::{LeftThere, MailSource, MessageMeta, Selected, SyncError},
};

/// The file of the ids and their UIDs, in the account's mail folder.
pub const MAP_FILE: &str = "pop3.json";
const MAP_FORMAT: &str = "azmail.pop3";
/// The one mailbox of a POP3 account.
pub const INBOX: &str = "INBOX";
/// A POP3 account's UIDVALIDITY: the ids keep their UIDs for as long as `pop3.json` is there.
const UIDVALIDITY: u32 = 1;

/// One message the server listed: the UID it got, and whether its copy on the server is to go.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
struct Entry {
    uid: u32,
    /// The message is in the store and in the index, and the account deletes after the download: the server's
    /// copy goes, now or at the next session if this one cannot do it. Written BEFORE the deletion is asked for.
    #[serde(default)]
    pending_delete: bool,
}

/// The ids the server ever listed.
#[derive(Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
struct Pop3Map {
    #[serde(default)]
    format: String,
    #[serde(default)]
    version: u32,
    /// The UID the next new message gets (from 1).
    #[serde(default)]
    next_uid: u32,
    #[serde(default)]
    ids: BTreeMap<String, Entry>,
}

impl Pop3Map {
    /// The UID of a new message.
    fn take_uid(&mut self) -> Result<u32, SyncError> {
        if self.next_uid == 0 {
            self.next_uid = 1;
        }
        // The UIDs from this floor up are the ones of mail written here.
        if self.next_uid >= crate::send::LOCAL_UID_FLOOR - 1 {
            return Err(SyncError::Protocol(String::from(
                "this POP3 account has had more messages than AzMail numbers",
            )));
        }
        let uid = self.next_uid;
        self.next_uid += 1;
        Ok(uid)
    }
}

/// The ids and UIDs of the account's mail folder. A file that is not there is a new account; one that
/// cannot be read is an error and is left as it is: taken for new, every message on the server would be
/// downloaded again.
fn read_map(store: &MailStore) -> Result<Pop3Map, SyncError> {
    match store.get(MAP_FILE) {
        Ok(bytes) => {
            let map: Pop3Map = serde_json::from_slice(&bytes).map_err(|e| {
                SyncError::Storage(format!(
                    "{MAP_FILE} cannot be read ({e}); it is left as it is, so that no message is downloaded twice"
                ))
            })?;
            if !map.format.is_empty() && map.format != MAP_FORMAT {
                return Err(SyncError::Storage(format!("{MAP_FILE} is not an AzMail file")));
            }
            Ok(map)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Pop3Map::default()),
        Err(e) => Err(SyncError::Storage(e.to_string())),
    }
}

/// How a POP3 failure reads in the sync's words.
fn failed(what: &'static str) -> impl Fn(Pop3Error) -> SyncError {
    move |e| match e {
        Pop3Error::Io(_) | Pop3Error::Closed => SyncError::Connect(format!("{what}: {e}")),
        Pop3Error::Negative(_) | Pop3Error::Protocol(_) => {
            SyncError::Protocol(format!("{what}: {e}"))
        }
    }
}

/// A signed-in POP3 session and the ids of the account.
pub struct Pop3Source<S: Read + Write = Transport> {
    pop: Pop3<S>,
    caps: Capabilities,
    store: MailStore,
    map: Pop3Map,
    delete_after: bool,
    now: i64,
    /// This session's message numbers by UID, and the sizes the server said.
    numbers: HashMap<u32, u32>,
    sizes: HashMap<u32, u64>,
    /// The most a message may weigh.
    max_message: u64,
    left_there: LeftThere,
}

impl Pop3Source<Transport> {
    /// Connects to the account's POP3 server and signs in. `roots` and `extra_ca` are as for IMAP
    /// (`ImapSource::connect`); `store` is the account's mail folder, where `pop3.json` is kept.
    ///
    /// # Errors
    ///
    /// The connection, the encryption or the sign-in failed, or the account is no POP3 account.
    pub fn connect(
        account: &Account,
        secret: &Secret,
        roots: Option<&[String]>,
        extra_ca: Option<&Path>,
        store: MailStore,
        now: i64,
    ) -> Result<Pop3Source<Transport>, SyncError> {
        Pop3Source::connect_remembering(account, secret, roots, extra_ca, store, now, &TlsMemory::new())
    }

    /// [`Pop3Source::connect`] whose TLS starts with the key exchange group `memory` holds for the
    /// server (one [`TlsMemory`] for the life of the app).
    ///
    /// # Errors
    ///
    /// As [`Pop3Source::connect`].
    pub fn connect_remembering(
        account: &Account,
        secret: &Secret,
        roots: Option<&[String]>,
        extra_ca: Option<&Path>,
        store: MailStore,
        now: i64,
        memory: &TlsMemory,
    ) -> Result<Pop3Source<Transport>, SyncError> {
        let Protocol::Pop3 { delete_after_download } = account.protocol else {
            return Err(SyncError::Protocol(String::from("this is not a POP3 account")));
        };
        let host = account
            .imap
            .host
            .trim()
            .trim_start_matches('[')
            .trim_end_matches(']');
        let tcp = connect_tcp(host, account.imap.port)?;
        let at = || format!("{host}:{}", account.imap.port);
        let mut pop = match account.security {
            Security::Tls => {
                Pop3::new(Transport::Tls(Box::new(tls_stream_remembering(
                    host, tcp, roots, extra_ca, memory,
                )?)))
            }
            Security::Plain => Pop3::new(Transport::Plain(tcp)),
            Security::StartTls => Pop3::new(Transport::Plain(tcp)),
        };
        // With TLS the handshake happens on this first read.
        pop.greeting().map_err(|e| match e {
            Pop3Error::Negative(why) => SyncError::Connect(format!("{}: {why}", at())),
            other => failed("greeting")(other),
        })?;
        let mut caps = pop.capabilities().map_err(failed("CAPA"))?;
        if account.security == Security::StartTls {
            if !caps.stls {
                return Err(SyncError::Connect(format!(
                    "{host} does not offer STLS: AzMail signs in only over an encrypted connection"
                )));
            }
            pop.stls().map_err(failed("STLS"))?;
            let Transport::Plain(tcp) = pop.into_inner().map_err(failed("STLS"))? else {
                return Err(SyncError::Protocol(String::from("STLS on an encrypted connection")));
            };
            pop = Pop3::new(Transport::Tls(Box::new(tls_stream_remembering(
                host, tcp, roots, extra_ca, memory,
            )?)));
            // The server's offers may differ over the encrypted connection (RFC 2595): asked again. The
            // handshake happens now.
            caps = pop
                .capabilities()
                .map_err(|e| SyncError::Connect(format!("TLS to {host}: {e}")))?;
        }
        let user = account.username.as_str();
        let signed_in = match account.auth {
            AuthKind::Xoauth2 => {
                pop.auth_xoauth2(user, &crate::oauth::access_token(secret.expose()))
            }
            AuthKind::Password if caps.has_sasl("PLAIN") => pop.auth_plain(user, secret.expose()),
            AuthKind::Password if caps.user => pop.login(user, secret.expose()),
            AuthKind::Password => {
                return Err(SyncError::Auth(String::from(
                    "the server offers neither USER nor AUTH PLAIN: it may only take OAuth",
                )))
            }
        };
        signed_in.map_err(|e| match e {
            Pop3Error::Negative(why) => SyncError::Auth(why),
            other => failed("sign-in")(other),
        })?;
        Pop3Source::from_session(pop, caps, store, delete_after_download, now)
    }
}

impl<S: Read + Write> Pop3Source<S> {
    /// A source over a session that is signed in: [`Pop3Source::connect`]'s end, and where a test starts.
    ///
    /// # Errors
    ///
    /// The ids file cannot be read.
    pub fn from_session(
        pop: Pop3<S>,
        caps: Capabilities,
        store: MailStore,
        delete_after: bool,
        now: i64,
    ) -> Result<Pop3Source<S>, SyncError> {
        let map = read_map(&store)?;
        Ok(Pop3Source {
            pop,
            caps,
            store,
            map,
            delete_after,
            now,
            numbers: HashMap::new(),
            sizes: HashMap::new(),
            max_message: MAX_MESSAGE,
            left_there: LeftThere::default(),
        })
    }

    /// The most a message may weigh (a bigger one stays on the server and is not downloaded).
    pub fn limit_message_size(&mut self, bytes: u64) {
        self.max_message = bytes;
    }

    /// What `CAPA` said.
    pub fn capabilities(&self) -> &Capabilities {
        &self.caps
    }

    /// The first `lines` lines of the text and the whole header of the message with this UID (`TOP`); `None`
    /// when the server has no `TOP`, or no message of this UID now.
    ///
    /// # Errors
    ///
    /// The connection failed.
    pub fn preview(&mut self, uid: u32, lines: u32) -> Result<Option<Vec<u8>>, SyncError> {
        let Some(&number) = self.numbers.get(&uid) else {
            return Ok(None);
        };
        if !self.caps.top {
            return Ok(None);
        }
        match self.pop.top(number, lines) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(Pop3Error::Negative(_)) => Ok(None),
            Err(e) => Err(failed("TOP")(e)),
        }
    }

    fn save_map(&mut self) -> Result<(), SyncError> {
        self.map.format = MAP_FORMAT.to_string();
        self.map.version = 1;
        let bytes = serde_json::to_vec(&self.map)
            .map_err(|e| SyncError::Storage(format!("{MAP_FILE}: {e}")))?;
        self.store
            .put(MAP_FILE, &bytes)
            .map_err(|e| SyncError::Storage(e.to_string()))
    }

    /// Lists the maildrop: every message gets its UID, and the numbers of this session are known.
    fn refresh(&mut self) -> Result<(), SyncError> {
        if !self.caps.uidl {
            return Err(SyncError::Protocol(String::from(
                "this POP3 server has no UIDL, so AzMail cannot tell which messages it has downloaded already",
            )));
        }
        let ids = self.pop.uidl().map_err(failed("UIDL"))?;
        let sizes: HashMap<u32, u64> = self.pop.list().map_err(failed("LIST"))?.into_iter().collect();
        self.numbers.clear();
        self.sizes.clear();
        let mut changed = false;
        for (number, id) in ids {
            let uid = match self.map.ids.get(&id) {
                Some(entry) => entry.uid,
                None => {
                    let uid = self.map.take_uid()?;
                    self.map.ids.insert(id, Entry { uid, pending_delete: false });
                    changed = true;
                    uid
                }
            };
            self.numbers.insert(uid, number);
            self.sizes.insert(uid, sizes.get(&number).copied().unwrap_or(0));
        }
        if changed {
            self.save_map()?;
        }
        // What an earlier session stored and could not delete (the connection broke, the server said no).
        let due: Vec<u32> = self
            .map
            .ids
            .values()
            .filter(|entry| entry.pending_delete)
            .map(|entry| entry.uid)
            .collect();
        self.delete_on_server(&due)?;
        Ok(())
    }

    /// Marks the messages with these UIDs for deletion; the server deletes them when the session ends.
    fn delete_on_server(&mut self, uids: &[u32]) -> Result<(), SyncError> {
        for uid in uids {
            let Some(number) = self.numbers.get(uid).copied() else {
                continue;
            };
            match self.pop.dele(number) {
                Ok(()) => {
                    self.numbers.remove(uid);
                }
                // A server that refuses one deletion keeps the message; the next session tries again.
                Err(Pop3Error::Negative(why)) => {
                    eprintln!("[azmail] the POP3 server did not delete message {number}: {why}");
                }
                Err(e) => return Err(failed("DELE")(e)),
            }
        }
        Ok(())
    }
}

impl<S: Read + Write> MailSource for Pop3Source<S> {
    fn list(&mut self) -> Result<Vec<ServerMailbox>, SyncError> {
        Ok(vec![ServerMailbox {
            name: INBOX.to_string(),
            delimiter: None,
            attributes: Vec::new(),
        }])
    }

    fn select(&mut self, server_name: &str) -> Result<Selected, SyncError> {
        if !server_name.eq_ignore_ascii_case(INBOX) {
            return Err(SyncError::Protocol(format!(
                "a POP3 account has the folder {INBOX} only, not {server_name}"
            )));
        }
        self.refresh()?;
        Ok(Selected {
            uidvalidity: UIDVALIDITY,
            uid_next: Some(self.map.next_uid.max(1)),
            exists: u32::try_from(self.numbers.len()).unwrap_or(u32::MAX),
        })
    }

    fn search_from(&mut self, first: u32) -> Result<Vec<u32>, SyncError> {
        let mut uids: Vec<u32> = self.numbers.keys().copied().filter(|uid| *uid >= first).collect();
        uids.sort_unstable();
        Ok(uids)
    }

    fn fetch_meta(&mut self, uids: &[u32]) -> Result<Vec<MessageMeta>, SyncError> {
        Ok(uids
            .iter()
            .filter(|uid| self.numbers.contains_key(*uid))
            .map(|uid| MessageMeta {
                uid: *uid,
                size: self.sizes.get(uid).copied().filter(|size| *size > 0),
                // A POP3 server has no flags and no date of arrival: the message arrives now.
                flags: Vec::new(),
                internal_date: Some(self.now),
            })
            .collect())
    }

    fn fetch_bodies(&mut self, uids: &[u32]) -> Result<Vec<(u32, Vec<u8>)>, SyncError> {
        let mut out = Vec::with_capacity(uids.len());
        let mut left = Vec::new();
        for uid in uids {
            let Some(number) = self.numbers.get(uid).copied() else {
                continue;
            };
            if self.sizes.get(uid).is_some_and(|size| *size > self.max_message) {
                self.left_there.too_large += 1;
                left.push(*uid);
                continue;
            }
            match self.pop.retr(number, self.max_message) {
                Ok(bytes) => out.push((*uid, bytes)),
                Err(Pop3Error::Negative(why)) => {
                    eprintln!("[azmail] the POP3 server did not give out message {number}: {why}");
                    self.left_there.refused += 1;
                    left.push(*uid);
                }
                // The size of the list was wrong.
                Err(Pop3Error::Protocol(why)) if why.contains("larger") => {
                    eprintln!("[azmail] message {number} of the POP3 server stays there: {why}");
                    self.left_there.too_large += 1;
                    left.push(*uid);
                }
                Err(e) => return Err(failed("RETR")(e)),
            }
        }
        if !left.is_empty() {
            // The sync does not look again at a UID it is past. Without its entry the message gets a new one in the next session.
            self.map.ids.retain(|_, entry| !left.contains(&entry.uid));
            self.save_map()?;
        }
        Ok(out)
    }

    fn left_there(&self) -> LeftThere {
        self.left_there
    }

    fn stored(&mut self, server_name: &str, uids: &[u32]) -> Result<(), SyncError> {
        if !server_name.eq_ignore_ascii_case(INBOX) || uids.is_empty() {
            return Ok(());
        }
        if !self.delete_after {
            return Ok(());
        }
        let stored: HashSet<u32> = uids.iter().copied().collect();
        for entry in self.map.ids.values_mut().filter(|e| stored.contains(&e.uid)) {
            entry.pending_delete = true;
        }
        // Written BEFORE the server is asked to delete, so that a session that breaks in between is finished by
        // the next one.
        self.save_map()?;
        self.delete_on_server(uids)
    }

    fn close(&mut self) {
        if let Err(e) = self.pop.quit() {
            eprintln!("[azmail] the POP3 session did not end cleanly: {e}");
        }
    }
}

#[cfg(test)]
#[path = "pop3_source_test.rs"]
mod pop3_source_test;
