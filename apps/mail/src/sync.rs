//! Syncing an account's folders to files: which messages are new, fetching them in batches,
//! and writing them so that a second run fetches nothing twice and a crash loses nothing.
//!
//! For every selectable folder (see `folders::local_mailboxes`):
//!
//! 1. `SELECT` it. When its UIDVALIDITY is not the one in `state.json`, the server renumbered
//!    it: the folder's old files move to `stale/<folder>/<old uidvalidity>/` and it is synced
//!    from the start. When UIDNEXT says nothing arrived since the last UID, that is all.
//! 2. `UID SEARCH UID <last+1>:*` - and only UIDs above the last one count, because `n:*`
//!    always matches the newest message, even when `n` is above every UID.
//! 3. `UID FETCH <set> (UID FLAGS RFC822.SIZE INTERNALDATE)` for the new ones: the month a
//!    message arrived names its file, so the path is known before its body is fetched.
//! 4. In UID order, in batches (so many messages, so many bytes): a message whose file already
//!    has its size (written before a crash) is read back, not fetched; the rest come with one
//!    `UID FETCH <set> (UID BODY.PEEK[])` (PEEK: syncing marks nothing as read). Each body is
//!    written whole to `mail/<folder>/<yyyy>/<mm>/<uid>.eml`.
//! 5. Every so often, and at the end, `index.jsonl` and then `state.json` (with the last UID of
//!    the batches written) are written whole. The state never names a UID the index does not
//!    have, and the index keeps one line per UID, so a run that stops anywhere is picked up by
//!    the next one.

use std::collections::{BTreeMap, HashMap};

use azul_appkit::phrase::{Phrase, Text};

use crate::{
    folders::{self, LocalMailbox, ServerMailbox},
    message,
    store::{self, Clocks, FolderState, IndexEntry, MailStore},
};

/// What `SELECT` reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Selected {
    pub uidvalidity: u32,
    pub uid_next: Option<u32>,
    pub exists: u32,
}

/// The UID and the flags of each message of a folder.
pub type UidFlags = Vec<(u32, Vec<String>)>;

/// A message's metadata, before its body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageMeta {
    pub uid: u32,
    /// `RFC822.SIZE`
    pub size: Option<u64>,
    pub flags: Vec<String>,
    /// `INTERNALDATE`, seconds since 1970.
    pub internal_date: Option<i64>,
}

/// Why a sync ended early.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SyncError {
    /// No connection (DNS, TCP, TLS).
    Connect(String),
    /// The server refused the sign-in.
    Auth(String),
    /// The server answered something unexpected, or refused a command.
    Protocol(String),
    /// A file could not be written or read.
    Storage(String),
    /// The sync was asked to stop.
    Stopped,
    /// AzMail's own refusal, made before the server was asked. Its words are a message of the app's resources,
    /// said in the window's language by the window.
    Refused(Phrase),
    /// This device is not in its account on Azlin servers, or not any more. The person connects it on the page of the account.
    NotInAccount(Phrase),
}

impl std::fmt::Display for SyncError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SyncError::Connect(e) => write!(f, "could not connect: {e}"),
            SyncError::Auth(e) => write!(f, "the server refused the sign-in: {e}"),
            SyncError::Protocol(e) => write!(f, "the server answered unexpectedly: {e}"),
            SyncError::Storage(e) => write!(f, "could not write the mail folder: {e}"),
            SyncError::Stopped => write!(f, "stopped"),
            SyncError::Refused(phrase) | SyncError::NotInAccount(phrase) => write!(f, "{}", Text::from(phrase.clone())),
        }
    }
}

/// Messages that stayed on the server.
#[must_use]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LeftThere {
    /// The server did not give them out.
    pub refused: usize,
    /// They weigh more than AzMail takes.
    pub too_large: usize,
}

/// A mail server, as the sync sees it. `imap_client::ImapSource` is the real one.
pub trait MailSource {
    fn list(&mut self) -> Result<Vec<ServerMailbox>, SyncError>;
    fn select(&mut self, server_name: &str) -> Result<Selected, SyncError>;
    /// The UIDs `UID SEARCH UID <first>:*` answers (in any order).
    fn search_from(&mut self, first: u32) -> Result<Vec<u32>, SyncError>;
    fn fetch_meta(&mut self, uids: &[u32]) -> Result<Vec<MessageMeta>, SyncError>;
    /// The bodies of `uids` that still exist, with their UIDs.
    fn fetch_bodies(&mut self, uids: &[u32]) -> Result<Vec<(u32, Vec<u8>)>, SyncError>;

    /// The messages that [`MailSource::fetch_bodies`] left on the server although they are there. A source that has some brings them
    /// again in the next sync.
    fn left_there(&self) -> LeftThere {
        LeftThere::default()
    }

    /// The UIDs of the folder's messages that arrived on or after `since` (`UID SEARCH SINCE`, a date as
    /// `5-Dec-2025`). `None`: this source cannot say, and the sync leaves the date out of its choice.
    fn search_since(&mut self, _since: &str) -> Result<Option<Vec<u32>>, SyncError> {
        Ok(None)
    }

    /// Opens the folder for changes (`SELECT`). A source that cannot change the server opens it as
    /// [`MailSource::select`] does.
    fn select_rw(&mut self, server_name: &str) -> Result<Selected, SyncError> {
        self.select(server_name)
    }

    /// The UID and the flags of every message of the selected folder, which holds `exists`
    /// messages. `None`: this source cannot tell, and the sync does not look for changes of flags
    /// or for messages that are gone.
    fn all_flags(&mut self, _exists: u32) -> Result<Option<UidFlags>, SyncError> {
        Ok(None)
    }

    /// Sets (`on`) or clears the flag `flag` (`\Seen`, `\Flagged`, `\Deleted`) of `uids` in the
    /// folder opened with [`MailSource::select_rw`].
    fn store_flags(&mut self, _uids: &[u32], _flag: &str, _on: bool) -> Result<(), SyncError> {
        Err(read_only())
    }

    /// Moves `uids` of the folder opened with [`MailSource::select_rw`] into the folder
    /// `to_server_name`: one `UID MOVE` where the server has it, else a copy, `\Deleted` and an
    /// expunge of those UIDs.
    fn move_messages(&mut self, _uids: &[u32], _to_server_name: &str) -> Result<(), SyncError> {
        Err(read_only())
    }

    /// Removes `uids` of the folder opened with [`MailSource::select_rw`] for good: `\Deleted`,
    /// then an expunge of those UIDs.
    fn delete_messages(&mut self, _uids: &[u32]) -> Result<(), SyncError> {
        Err(read_only())
    }

    /// The UIDs of the selected folder's messages that have every one of `words` in their header or text
    /// (`UID SEARCH TEXT`, UTF-8). `None`: this source cannot search.
    fn search_text(&mut self, _words: &[&str]) -> Result<Option<Vec<u32>>, SyncError> {
        Ok(None)
    }

    /// Makes the folder `server_name` (modified UTF-7) on the server.
    fn create_folder(&mut self, _server_name: &str) -> Result<(), SyncError> {
        Err(read_only())
    }

    /// Renames the folder `from` to `to` on the server (both modified UTF-7).
    fn rename_folder(&mut self, _from: &str, _to: &str) -> Result<(), SyncError> {
        Err(read_only())
    }

    /// Deletes the folder `server_name` and its messages on the server.
    fn delete_folder(&mut self, _server_name: &str) -> Result<(), SyncError> {
        Err(read_only())
    }

    /// Copies `uids` of the folder opened with [`MailSource::select_rw`] into the folder
    /// `to_server_name`; the originals stay.
    fn copy_messages(&mut self, _uids: &[u32], _to_server_name: &str) -> Result<(), SyncError> {
        Err(read_only())
    }

    /// Waits at most `slice` for the server to say that the selected folder changed (a new message, an
    /// expunge, a flag): IDLE, RFC 2177. A source that cannot wait answers [`IdleEvent::Unsupported`].
    fn idle_wait(&mut self, _slice: std::time::Duration) -> Result<IdleEvent, SyncError> {
        Ok(IdleEvent::Unsupported)
    }

    /// Told after messages of the folder `server_name` are written to the store AND recorded in the folder's
    /// index and state: only then may a source take its copy off the server (a POP3 account that deletes after
    /// the download). A crash before this call loses nothing. The sync calls it after every checkpoint and at
    /// the end.
    fn stored(&mut self, _server_name: &str, _uids: &[u32]) -> Result<(), SyncError> {
        Ok(())
    }

    /// Ends the session as the protocol wants (`LOGOUT`, `QUIT`: a POP3 server carries out its deletions then).
    /// Errors do not matter any more.
    fn close(&mut self) {}

    /// Files `bytes` as a new message of the folder `server_name` with `flags` (`\Seen`) and the
    /// date `internal_date` (seconds since 1970).
    fn append(
        &mut self,
        _server_name: &str,
        _bytes: &[u8],
        _flags: &[&str],
        _internal_date: Option<i64>,
    ) -> Result<(), SyncError> {
        Err(read_only())
    }
}

/// What waiting for the server's word ([`MailSource::idle_wait`]) came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IdleEvent {
    /// The folder changed on the server.
    Changed,
    /// Nothing happened during the wait.
    Quiet,
    /// The server has no IDLE.
    Unsupported,
}

/// What a source that cannot change the server answers to a command that would.
fn read_only() -> SyncError {
    SyncError::Protocol(String::from("this connection cannot change the server's mail"))
}

/// What the sync reports while it runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Progress {
    /// Folder `index` (from 0) of `count` is being synced.
    Folder {
        index: usize,
        count: usize,
        display: String,
    },
    /// `done` of the folder's `total` new messages are written.
    Messages {
        display: String,
        done: u64,
        total: u64,
    },
}

/// One folder's outcome.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FolderReport {
    pub key: String,
    /// An IMAP or JMAP account's: the folder's name on the server, as a rule may name it.
    pub server_name: String,
    pub display: String,
    /// Bodies fetched from the server.
    pub fetched: u64,
    /// Messages whose file was already written (before a crash), read back instead.
    pub reused: u64,
    /// Messages in the index now.
    pub messages: u64,
    /// The old UIDVALIDITY when the server had renumbered the folder.
    pub renumbered: Option<u32>,
    /// An Azlin account's: mail filed here first that this sync put into the drive.
    pub pushed: u64,
    /// An Azlin account's: messages the drive no longer lists, taken out of the folder - their
    /// files held under `removed/` for 90 days, never deleted ([`crate::azlin_sync::HOLD_DAYS`]).
    pub removed: u64,
    /// An Azlin account's: messages a restored drive lacks, kept here (put into the drive again
    /// where this computer has the message; a message of which only the header block is here
    /// stays as it is). Never counted in `removed`.
    pub kept_after_restore: u64,
    /// An Azlin account's: messages a restored drive lacks of which only the header block is here
    /// (a big message Send/Receive did not fetch): nothing of them can go back into the drive. Not
    /// counted in `kept_after_restore`; the next ordinary pass holds their lines like any other
    /// message the drive does not list (X-DELTA-APPS3-12).
    pub header_only_after_restore: u64,
    /// An Azlin account's: messages the drive no longer lists, kept here because the token server
    /// could not be asked whether the drive was restored ([`SyncReport::restore_unknown`]). They
    /// are neither removed nor put back; the next Send/Receive decides. Never counted in `removed`.
    pub kept_unasked: u64,
    /// An Azlin account's: messages the drive no longer lists, left where they are in the folder because the
    /// clock of this computer could not date a hold ([`SyncReport::hold_refused`]). Nothing was moved,
    /// held or deleted, and the rest of the Send/Receive went on; a later Send/Receive that can date the hold
    /// takes them out. Never counted in `removed` (X-DELTA-APPS5-1).
    pub kept_undated: u64,
    /// An IMAP account's: the newest INTERNALDATE - the SERVER's clock - of a message this Send/Receive fetched the
    /// metadata of, in seconds since 1970: a lower bound of the server's time that does not depend on this
    /// computer's clock. `None`: no new mail. The holding area is swept against it ([`sync_account`], X-APPS4B-3).
    pub server_time: Option<u64>,
    /// An IMAP account's: read and flag marks made here that this sync set on the server.
    pub marks_pushed: u64,
    /// An IMAP account's: messages whose flags another program changed on the server.
    pub flags_updated: u64,
    /// An IMAP account's: why the folder's marks and flags could not be brought up to date (the
    /// server refused a command). New mail was fetched all the same. `None`: nothing went wrong.
    pub problem: Option<String>,
    /// An IMAP account's: why messages the server lost stayed in the folder (the clock of this
    /// computer could not date their hold, [`Clocks::hold_time`]). `None`: none stayed.
    pub clock_refused: Option<String>,
    /// An IMAP account's: how many messages the server has below the folder's floor, not downloaded
    /// ([`Window`]); 0: all of the folder is here.
    pub not_downloaded: u64,
}

/// A step of a Send / Receive that did not do its work, while the rest went on. The next one tries it again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Problem {
    /// Drafts written here are not on the server: no other device has them.
    DraftsNotFiled(SyncError),
    /// Drafts that were sent or saved anew are still on the server as they were.
    OldDraftsStay(SyncError),
    /// Mail sent from here is not in the server's Sent folder.
    SentNotFiled(SyncError),
    /// A sent mail stands in the folder here a second time, beside the server's copy.
    SentTwice(SyncError),
    /// A POP3 account's: its folders on this computer could not be made.
    NoFolders(SyncError),
    /// So many messages did not come: the server did not give them out.
    NotGiven(usize),
    /// So many messages did not come: they weigh more than AzMail takes.
    TooLarge(usize),
    /// A rule that is on files mail in a folder (its name in the rule) that the server does not have: the mail stays in the Inbox.
    RuleFolderGone(String),
}

/// Why new mails stay in the storage of an account on Azlin servers. Nothing of them is deleted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Waits {
    /// An alarm: the mail server seals to a key that is not the one of this account.
    FalseKey,
    /// The signed list of the space does not let them in by themselves.
    Manager,
    /// This device has no key that opens them.
    NoKey,
    /// A newer program sealed them.
    Update,
    /// They are not what the mail server signed, or no mail.
    Damaged,
    /// Pieces of them are missing, and no other one has come for an hour.
    Pieces,
}

impl Waits {
    /// The sentence about it, with the number of the mails as `count`.
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Waits::FalseKey => "azmail-space-false-key",
            Waits::Manager => "azmail-space-waits-manager",
            Waits::NoKey => "azmail-space-waits-key",
            Waits::Update => "azmail-space-waits-update",
            Waits::Damaged => "azmail-space-waits-damaged",
            Waits::Pieces => "azmail-space-waits-pieces",
        }
    }
}

/// The whole sync's outcome. Every field is judged in [`crate::imap_actions::imap_sentences`] and in
/// [`crate::azlin_sync::drive_sentences`], which take it apart by name: a new one has to be placed there.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SyncReport {
    pub folders: Vec<FolderReport>,
    /// The steps that did not do their work this time.
    pub problems: Vec<Problem>,
    /// An Azlin account's: why the token server could not be asked whether the drive was restored
    /// (the text of the error), when some folder had mail the drive no longer lists. `None`:
    /// it was not needed, or it answered.
    pub restore_unknown: Option<String>,
    /// An Azlin account's: why the drive's incoming mail (its drops) was not filed this time, when the
    /// drive's drop key is no key this computer's drive key opens ([`crate::mail_drive::DropsWait`]): the
    /// mail waits in the drive and nothing was deleted; the sync of the folders went on. `None`: the
    /// drops were filed, or there were none.
    pub drops_waiting: Option<crate::mail_drive::DropsWait>,
    /// An account's on Azlin servers: how many new mails stay in the storage, by the reason.
    pub waiting: std::collections::BTreeMap<Waits, u64>,
    /// An account's on Azlin servers: what the person has to hear about its keys. `None`: nothing.
    pub keys: Option<azmail_core::account_keys::KeysSay>,
    /// Why the holding area could not be swept this time (the text of the
    /// error); nothing was deleted then. `None`: it was swept, or there was nothing to sweep.
    pub sweep_failed: Option<String>,
    /// An Azlin account's: why no hold was dated this time (the clock of this computer is not set, or far off the
    /// last Send/Receive and the drive), when some folder had mail the drive no longer lists
    /// ([`FolderReport::kept_undated`]). `None`: it was not needed, or the clock dated the hold.
    pub hold_refused: Option<String>,
    /// An IMAP or JMAP account's: what the account's rules did with the new mail of the Inbox
    /// ([`crate::rules_run`]). `None`: they did not run.
    pub rules: Option<crate::rules_run::Outcome>,
    /// Why the rules did not run, or stopped, this time: the rules file cannot be used, or the server refused a command.
    /// The next Send / Receive tries again. `None`: they ran, or there are none.
    pub rules_problem: Option<String>,
    /// An IMAP or JMAP account's: what the pass that puts the rules on the server as a Sieve script did
    /// ([`crate::sieve_run`]). `None`: it did not run.
    pub sieve: Option<crate::sieve_run::Outcome>,
    /// Why the server did not take the script: it refused it, or the sign-in. The next Send / Receive tries again.
    pub sieve_problem: Option<String>,
    /// What the on-device sorting pass did with the new mail of the Inbox ([`crate::ai_run`]). `None`: it did not run (no rules of
    /// its own in `ai-rules.json`).
    pub ai: Option<crate::ai_run::Outcome>,
    /// Why the on-device sorting did not run, or stopped, this time. The next Send / Receive tries again.
    pub ai_problem: Option<String>,
    /// The same reason in the words of the app, when it has some of its own (the runtime library is not on this computer): the window
    /// says this instead of the text of `ai_problem`.
    pub ai_problem_said: Option<azul_localai::local::Said>,
    /// A provider other than this device took part in the sorting: who, how many requests, why it stopped. `None`: the models on
    /// this device did it, or nothing ran.
    pub ai_remote: Option<crate::ai_run::AiRemote>,
    /// An Azlin account's: the mail server the drive names (`.azlin/mail/settings/server.json`, read at the end of the pass).
    /// `None`: the drive names none.
    pub server: Option<crate::server_settings::ServerSettings>,
    /// An Azlin account's: the drive answered what OAuth app IDs it has.
    pub apps_read: bool,
    /// An Azlin account's: the app IDs for everybody of the drive, and what became of them.
    pub apps_shared: Vec<(crate::migrate::ForTeam, crate::migrate::Shared)>,
    /// Why the drive's file about its mail server could not be used (the text). The next Send / Receive reads it again.
    pub server_problem: Option<String>,
}

impl SyncReport {
    pub fn fetched(&self) -> u64 {
        self.folders.iter().map(|f| f.fetched).sum()
    }

    pub fn reused(&self) -> u64 {
        self.folders.iter().map(|f| f.reused).sum()
    }

    pub fn pushed(&self) -> u64 {
        self.folders.iter().map(|f| f.pushed).sum()
    }

    pub fn removed(&self) -> u64 {
        self.folders.iter().map(|f| f.removed).sum()
    }

    pub fn kept_after_restore(&self) -> u64 {
        self.folders.iter().map(|f| f.kept_after_restore).sum()
    }

    pub fn kept_unasked(&self) -> u64 {
        self.folders.iter().map(|f| f.kept_unasked).sum()
    }

    pub fn kept_undated(&self) -> u64 {
        self.folders.iter().map(|f| f.kept_undated).sum()
    }

    pub fn header_only_after_restore(&self) -> u64 {
        self.folders
            .iter()
            .map(|f| f.header_only_after_restore)
            .sum()
    }
}

/// How the sync batches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SyncOptions {
    /// Messages per body fetch at most.
    pub batch_messages: usize,
    /// Bytes per body fetch at most (a bigger message goes alone).
    pub batch_bytes: u64,
    /// UIDs per metadata fetch at most.
    pub meta_chunk: usize,
    /// Now, seconds since 1970, for `synced_at`.
    pub now: i64,
    /// How much of a folder the first Send/Receive downloads; `None`: all of it.
    pub window: Option<Window>,
    /// Load older mail: this many of the messages below the folder's floor, instead of looking for new
    /// mail ([`sync_folder`]).
    pub older: Option<usize>,
}

/// How much of a folder the first Send/Receive downloads: the mail of the last `months` months, and at
/// most `max_messages` of it, the newest. 0 leaves that limit out. The rest stays on the server and is
/// loaded on demand ([`SyncOptions::older`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Window {
    pub months: u32,
    pub max_messages: u32,
}

impl Window {
    /// The window of a new account: a year, 5000 messages.
    pub const RECENT: Window = Window {
        months: 12,
        max_messages: 5000,
    };
}

impl Default for SyncOptions {
    fn default() -> SyncOptions {
        SyncOptions {
            batch_messages: 25,
            batch_bytes: 8 * 1024 * 1024,
            meta_chunk: 500,
            now: 0,
            window: Some(Window::RECENT),
            older: None,
        }
    }
}

/// What to do with a folder, from its state file and `SELECT`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FolderPlan {
    /// The server renumbered the folder: move its files from this UIDVALIDITY aside.
    pub renumbered: Option<u32>,
    /// Messages up to this UID are synced.
    pub last_uid: u32,
    /// Nothing can be new: no search needed.
    pub nothing_new: bool,
}

/// See [`FolderPlan`].
pub fn plan_folder(state: Option<&FolderState>, selected: &Selected) -> FolderPlan {
    let empty = selected.exists == 0;
    match state {
        Some(s) if s.uidvalidity == selected.uidvalidity => FolderPlan {
            renumbered: None,
            last_uid: s.last_uid,
            nothing_new: empty
                || selected
                    .uid_next
                    .is_some_and(|next| next <= s.last_uid.saturating_add(1)),
        },
        // A folder AzMail made itself (a draft saved before the server's folder was synced):
        // adopted as it is, its messages fetched from the start.
        Some(s) if s.uidvalidity == 0 => FolderPlan {
            renumbered: None,
            last_uid: 0,
            nothing_new: empty,
        },
        Some(s) => FolderPlan {
            renumbered: Some(s.uidvalidity),
            last_uid: 0,
            nothing_new: empty,
        },
        None => FolderPlan {
            renumbered: None,
            last_uid: 0,
            nothing_new: empty,
        },
    }
}

/// The UIDs of `found` above `last`, ascending, once each.
pub fn new_uids(found: &[u32], last: u32) -> Vec<u32> {
    let mut uids: Vec<u32> = found.iter().copied().filter(|&uid| uid > last).collect();
    uids.sort_unstable();
    uids.dedup();
    uids
}

/// A UID set for a command: ascending runs as `a:b`, joined with commas (`1:3,7,9:10`).
pub fn uid_set(uids: &[u32]) -> String {
    let mut sorted = uids.to_vec();
    sorted.sort_unstable();
    sorted.dedup();
    let mut parts = Vec::new();
    let mut i = 0;
    while i < sorted.len() {
        let start = sorted[i];
        let mut end = start;
        while i + 1 < sorted.len() && sorted[i + 1] == end + 1 {
            i += 1;
            end = sorted[i];
        }
        parts.push(if start == end {
            start.to_string()
        } else {
            format!("{start}:{end}")
        });
        i += 1;
    }
    parts.join(",")
}

/// Consecutive batches of `metas` (in their order), each with at most `max_count` messages and,
/// counting only messages to fetch (`to_fetch[i]`), at most `max_bytes` bytes - except that a
/// message bigger than `max_bytes` is a batch of its own.
pub fn batches(
    metas: &[MessageMeta],
    to_fetch: &[bool],
    max_count: usize,
    max_bytes: u64,
) -> Vec<std::ops::Range<usize>> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut count = 0usize;
    let mut bytes = 0u64;
    for (i, meta) in metas.iter().enumerate() {
        let size = if to_fetch.get(i).copied().unwrap_or(true) {
            meta.size.unwrap_or(0)
        } else {
            0
        };
        if count > 0 && (count >= max_count.max(1) || bytes.saturating_add(size) > max_bytes) {
            out.push(start..i);
            start = i;
            count = 0;
            bytes = 0;
        }
        count += 1;
        bytes = bytes.saturating_add(size);
    }
    if count > 0 {
        out.push(start..metas.len());
    }
    out
}

/// Whether the index and state are due to be written, `since` messages after the last time,
/// for an index of `index_len` lines: every 200 messages, or every tenth of the index when that
/// is more, so a big folder's index is not rewritten over and over.
pub fn checkpoint_due(since: u64, index_len: usize) -> bool {
    since >= 200u64.max(index_len as u64 / 10)
}

/// Syncs every folder of `source` into `store`. `progress` is told what is happening; when it
/// answers `false`, the sync writes what it has and stops with [`SyncError::Stopped`].
pub fn sync_account(
    source: &mut dyn MailSource,
    store: &MailStore,
    options: &SyncOptions,
    progress: &mut dyn FnMut(Progress) -> bool,
) -> Result<SyncReport, SyncError> {
    let listed = source.list()?;
    let mailboxes = folders::local_mailboxes(&listed);
    let count = mailboxes.len();
    let mut report = SyncReport::default();
    // What the clock of this computer is set against, read before this Send/Receive writes a stamp (a floor that
    // cannot be read records nothing: [`Clocks::recorded`]).
    let clocks = Clocks::of(store, None);
    for (index, mailbox) in mailboxes.iter().enumerate() {
        if !progress(Progress::Folder {
            index,
            count,
            display: mailbox.display.clone(),
        }) {
            return Err(SyncError::Stopped);
        }
        report.folders.push(sync_folder_with(
            source, store, mailbox, options, &clocks, progress,
        )?);
    }
    // Housekeeping: what Delete in the Outbox held under `removed/outbox/` is deleted after its 90 days by the one rule of
    // the Azlin sweep - the earlier of the clock of this computer and an independent reading, here the server's newest
    // INTERNALDATE of the mail fetched now (X-APPS4B-3: it was never swept for an IMAP account). No new mail, no
    // reading, no sweep; a sweep that cannot read its list deletes nothing and never fails the Send/Receive.
    let reading = report.folders.iter().filter_map(|f| f.server_time).max();
    report.sweep_failed = crate::azlin_sync::sweep_removed(store, options.now, reading).err().map(|why| why.to_string());
    Ok(report)
}

/// Syncs one folder (see the module documentation).
pub fn sync_folder(
    source: &mut dyn MailSource,
    store: &MailStore,
    mailbox: &LocalMailbox,
    options: &SyncOptions,
    progress: &mut dyn FnMut(Progress) -> bool,
) -> Result<FolderReport, SyncError> {
    let clocks = Clocks::of(store, None);
    sync_folder_with(source, store, mailbox, options, &clocks, progress)
}

/// [`sync_folder`] with the readings the whole Send/Receive was set against ([`sync_account`] reads them once): the
/// `synced_at` of the folder is the clock of this computer when `clocks` accept it, else what the folder's file said
/// (X-DELTA-APPS5-1: the one rule of the Azlin sync, [`Clocks::recorded`], for this writer of the floor too).
fn sync_folder_with(
    source: &mut dyn MailSource,
    store: &MailStore,
    mailbox: &LocalMailbox,
    options: &SyncOptions,
    clocks: &Clocks,
    progress: &mut dyn FnMut(Progress) -> bool,
) -> Result<FolderReport, SyncError> {
    let key = mailbox.key.as_str();
    // Marks made here wait in flags.json to be set on the server: the folder is opened for changes
    // then, and read-only otherwise, as the sync always opened it.
    let selected = if has_marks(store, key) {
        source.select_rw(&mailbox.server_name)?
    } else {
        source.select(&mailbox.server_name)?
    };
    // A state that is not there is a new folder. One that cannot be READ is an error: taken for
    // "new", the folder would be synced from UID 1 over the lines of another numbering
    // (X-DELTA-SYNC4-21).
    let old_state = match store.get(&store::state_key(key)) {
        Ok(bytes) => String::from_utf8(bytes)
            .ok()
            .and_then(|text| FolderState::from_json(&text)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(storage(e)),
    };
    let plan = plan_folder(old_state.as_ref(), &selected);
    // What the folder's file said of the last Send/Receive: it stays when this one has no clock to record.
    let synced_before = old_state
        .as_ref()
        .map(|old| old.synced_at.clone())
        .unwrap_or_default();
    // Mail written here (a sent mail SEND filed, a draft) has a LOCAL UID, not one of the
    // server's numbering: it is carried across a renumbering instead of going to stale/.
    let local: Vec<(IndexEntry, Vec<u8>)> = if plan.renumbered.is_some() {
        let mut carried = Vec::new();
        for entry in read_index(store, key)?
            .into_values()
            .filter(|e| e.uid >= crate::send::LOCAL_UID_FLOOR)
        {
            match store.get(&entry.path) {
                Ok(bytes) => carried.push((entry, bytes)),
                // A line without a file carries nothing.
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                // A read that FAILED ends the sync before anything is moved: the mail filed here
                // would be left out of the new index and hidden in stale/ (X-DELTA-SYNC4-21).
                Err(e) => return Err(storage(e)),
            }
        }
        carried
    } else {
        Vec::new()
    };
    if let Some(old) = plan.renumbered {
        store
            .move_prefix(&store::folder_prefix(key), &store::stale_prefix(key, old))
            .map_err(storage)?;
    }
    let mut index = if plan.renumbered.is_some() {
        BTreeMap::new()
    } else {
        read_index(store, key)?
    };
    // A folder without an index file (new, or renumbered) gets one even when it is empty.
    let mut index_dirty = store.size_of(&store::index_key(key)).is_none();
    for (entry, bytes) in local {
        store.put(&entry.path, &bytes).map_err(storage)?;
        index.insert(entry.uid, entry);
        index_dirty = true;
    }
    let mut state =
        FolderState::create(&mailbox.server_name, &mailbox.display, selected.uidvalidity);
    state.last_uid = plan.last_uid;
    if plan.renumbered.is_none() {
        if let Some(old) = &old_state {
            // What the folder's first Send/Receive left on the server stays there until it is asked for.
            state.floor_uid = old.floor_uid;
            state.not_downloaded = old.not_downloaded;
        }
    }
    let mut report = FolderReport {
        key: key.to_string(),
        server_name: mailbox.server_name.clone(),
        display: mailbox.display.clone(),
        renumbered: plan.renumbered,
        ..FolderReport::default()
    };

    // What happened to the mail already here: flags another program changed, messages the server
    // lost, marks made here to set on the server.
    if plan.renumbered.is_none() && !index.is_empty() {
        match reconcile_folder(
            source,
            store,
            key,
            &selected,
            &mut index,
            clocks,
            options.now,
            &mut report,
        ) {
            Ok(changed) => index_dirty |= changed,
            // A refused command does not keep the new mail from coming; the window says why.
            Err(SyncError::Protocol(why)) => report.problem = Some(why),
            Err(e) => return Err(e),
        }
    }

    // The messages written since the last checkpoint: the source is told when they are recorded.
    let mut unacked: Vec<u32> = Vec::new();
    let result = (|| -> Result<(), SyncError> {
        let new = match options.older {
            // Load older mail: the next messages below the floor, not the new ones.
            Some(count) => older_uids(source, &mut state, count)?,
            None => {
                let new = if plan.nothing_new {
                    Vec::new()
                } else {
                    new_uids(
                        &source.search_from(plan.last_uid.saturating_add(1))?,
                        plan.last_uid,
                    )
                };
                // The first Send/Receive of a folder downloads its recent mail only.
                if plan.last_uid == 0 {
                    windowed(source, &mut state, new, options)?
                } else {
                    new
                }
            }
        };
        let mut metas = Vec::with_capacity(new.len());
        for chunk in new.chunks(options.meta_chunk.max(1)) {
            metas.extend(source.fetch_meta(chunk)?);
        }
        metas.sort_by_key(|m| m.uid);
        metas.dedup_by_key(|m| m.uid);
        report.server_time = metas
            .iter()
            .filter_map(|m| m.internal_date)
            .filter_map(|date| u64::try_from(date).ok())
            .max();
        let total = metas.len() as u64;
        let paths: Vec<String> = metas.iter().map(|m| message_path(key, m)).collect();
        let to_fetch: Vec<bool> = metas
            .iter()
            .zip(&paths)
            .map(|(m, path)| !already_written(store, path, m.size))
            .collect();
        if total > 0
            && !progress(Progress::Messages {
                display: mailbox.display.clone(),
                done: 0,
                total,
            })
        {
            return Err(SyncError::Stopped);
        }
        let mut done = 0u64;
        let mut since_checkpoint = 0u64;
        for range in batches(
            &metas,
            &to_fetch,
            options.batch_messages,
            options.batch_bytes,
        ) {
            let wanted: Vec<u32> = range
                .clone()
                .filter(|&i| to_fetch[i])
                .map(|i| metas[i].uid)
                .collect();
            let mut bodies: HashMap<u32, Vec<u8>> = if wanted.is_empty() {
                HashMap::new()
            } else {
                source.fetch_bodies(&wanted)?.into_iter().collect()
            };
            for i in range.clone() {
                let meta = &metas[i];
                let path = &paths[i];
                let bytes = if to_fetch[i] {
                    // A message expunged since the metadata came has no body: it is gone.
                    let Some(bytes) = bodies.remove(&meta.uid) else {
                        continue;
                    };
                    store.put(path, &bytes).map_err(storage)?;
                    report.fetched += 1;
                    bytes
                } else {
                    let bytes = store.get(path).map_err(storage)?;
                    report.reused += 1;
                    bytes
                };
                index.insert(
                    meta.uid,
                    message::index_entry(meta.uid, &bytes, &meta.flags, meta.internal_date, path),
                );
                index_dirty = true;
                unacked.push(meta.uid);
            }
            if let Some(last) = range.clone().last().filter(|_| options.older.is_none()) {
                state.last_uid = state.last_uid.max(metas[last].uid);
            }
            done += range.len() as u64;
            since_checkpoint += range.len() as u64;
            if checkpoint_due(since_checkpoint, index.len()) {
                write_checkpoint(
                    store,
                    key,
                    &index,
                    &mut state,
                    Stamp::of(clocks, options.now, &synced_before),
                    true,
                )?;
                index_dirty = false;
                since_checkpoint = 0;
                source.stored(&mailbox.server_name, &unacked)?;
                unacked.clear();
            }
            if !progress(Progress::Messages {
                display: mailbox.display.clone(),
                done,
                total,
            }) {
                return Err(SyncError::Stopped);
            }
        }
        Ok(())
    })();

    // However the batches ended, what was written is recorded, so the next run picks up here.
    let recorded = write_checkpoint(
        store,
        key,
        &index,
        &mut state,
        Stamp::of(clocks, options.now, &synced_before),
        index_dirty,
    );
    // What the checkpoint recorded is the source's to take off the server, whatever stopped the batches.
    let acked = if recorded.is_ok() && !unacked.is_empty() {
        source.stored(&mailbox.server_name, &unacked)
    } else {
        Ok(())
    };
    result?;
    recorded?;
    acked?;
    report.messages = index.len() as u64;
    report.not_downloaded = state.not_downloaded;
    Ok(report)
}

/// The part of `new` (a new folder's UIDs, ascending) that the first Send/Receive downloads: the messages of
/// the last `months` months, and of those the newest `max_messages`. What is left out is counted in `state`
/// (`floor_uid`: the lowest UID downloaded, or past the newest when nothing is). A source that cannot say
/// which messages are recent leaves the date out and keeps to the count.
fn windowed(
    source: &mut dyn MailSource,
    state: &mut FolderState,
    new: Vec<u32>,
    options: &SyncOptions,
) -> Result<Vec<u32>, SyncError> {
    let Some(window) = options.window else {
        return Ok(new);
    };
    // Nothing new, nothing to ask the server about (an empty folder, or no mail since the last time).
    if new.is_empty() {
        return Ok(new);
    }
    let mut keep = new.clone();
    if window.months > 0 {
        if let Some(since) = since_date(options.now, window.months) {
            if let Some(recent) = source.search_since(&since)? {
                let recent: std::collections::HashSet<u32> = recent.into_iter().collect();
                keep.retain(|uid| recent.contains(uid));
            }
        }
    }
    let max = window.max_messages as usize;
    if max > 0 && keep.len() > max {
        keep.drain(..keep.len() - max);
    }
    let left_out = new.len() - keep.len();
    if left_out > 0 {
        let past_newest = new.last().map_or(0, |last| last.saturating_add(1));
        state.floor_uid = keep.first().copied().unwrap_or(past_newest);
        state.not_downloaded = left_out as u64;
        if keep.is_empty() {
            // Nothing to download now: the next Send/Receive looks only above what the server has today.
            state.last_uid = new.last().copied().unwrap_or(0);
        }
    }
    Ok(keep)
}

/// The date `months` months before `now`, as IMAP's SEARCH writes one (`5-Dec-2025`); 30 days a month.
fn since_date(now: i64, months: u32) -> Option<String> {
    let secs = now.checked_sub(i64::from(months) * 30 * 86_400)?;
    chrono::DateTime::from_timestamp(secs, 0).map(|date| date.format("%-d-%b-%Y").to_string())
}

/// The next `count` messages below the folder's floor (the newest of them), for Load older mail; the floor
/// and the count of what is left move down with them. None when the folder has no floor.
fn older_uids(
    source: &mut dyn MailSource,
    state: &mut FolderState,
    count: usize,
) -> Result<Vec<u32>, SyncError> {
    if state.floor_uid == 0 {
        return Ok(Vec::new());
    }
    let below: Vec<u32> = new_uids(&source.search_from(1)?, 0)
        .into_iter()
        .filter(|uid| *uid < state.floor_uid)
        .collect();
    let take = below.len().min(count);
    let taken = below[below.len() - take..].to_vec();
    state.not_downloaded = (below.len() - take) as u64;
    state.floor_uid = if state.not_downloaded == 0 {
        0
    } else {
        taken.first().copied().unwrap_or(state.floor_uid)
    };
    Ok(taken)
}

fn storage(e: std::io::Error) -> SyncError {
    SyncError::Storage(e.to_string())
}

/// Whether the folder has read or flag marks made here that are not on the server yet. A marks
/// file that cannot be read counts as none: it is left as it is.
fn has_marks(store: &MailStore, folder: &str) -> bool {
    crate::read_flags(store, folder)
        .is_ok_and(|marks| !marks.read.is_empty() || !marks.flagged.is_empty())
}

/// Whether `flags` has `flag`, in any case.
fn has_flag(flags: &[String], flag: &str) -> bool {
    flags.iter().any(|f| f.eq_ignore_ascii_case(flag))
}

/// Whether two lists name the same flags, in any order and case.
fn same_flags(a: &[String], b: &[String]) -> bool {
    let norm = |flags: &[String]| {
        let mut out: Vec<String> = flags.iter().map(|f| f.to_ascii_lowercase()).collect();
        out.sort();
        out.dedup();
        out
    };
    norm(a) == norm(b)
}

/// Brings one folder's mail up to date with what the server says of it now. `selected` is the
/// folder as `SELECT` found it, `index` its lines, by UID. In this order:
///
/// 1. The read and flag marks made here (`flags.json`) are set on the server where it says
///    otherwise, and dropped; a mark of a message that is not here yet waits, and so does a mark
///    of mail written here (a local UID), which the server does not have.
/// 2. A message the server no longer lists is taken out of the folder and held under `removed/`
///    for 90 days like every message a sync takes out ([`crate::azlin_sync::hold`]), unless the
///    clock of this computer cannot date the hold (then it stays, and the report counts it). The
///    answer must list at least as many messages as `SELECT` counted: a shorter one (a server
///    that was changing) takes nothing out.
/// 3. The flags another program changed on the server (read, starred, answered) replace the ones
///    in the index.
///
/// Returns whether the index changed. A source that cannot list the flags changes nothing.
#[allow(clippy::too_many_arguments)]
fn reconcile_folder(
    source: &mut dyn MailSource,
    store: &MailStore,
    key: &str,
    selected: &Selected,
    index: &mut BTreeMap<u32, IndexEntry>,
    clocks: &Clocks,
    now: i64,
    report: &mut FolderReport,
) -> Result<bool, SyncError> {
    let floor = crate::send::LOCAL_UID_FLOOR;
    let mut server: HashMap<u32, Vec<String>> = match source.all_flags(selected.exists)? {
        Some(listed) => listed.into_iter().collect(),
        None => return Ok(false),
    };
    let mut changed = false;

    // 1. The marks made here.
    let mut marks = crate::read_flags(store, key).ok();
    if let Some(marks) = marks.as_mut() {
        for (flag, wanted) in [
            ("\\Seen", marks.read.clone()),
            ("\\Flagged", marks.flagged.clone()),
        ] {
            let (mut on, mut off) = (Vec::new(), Vec::new());
            for (&uid, &want) in &wanted {
                let Some(flags) = server.get(&uid) else {
                    continue;
                };
                if uid >= floor || !index.contains_key(&uid) || has_flag(flags, flag) == want {
                    continue;
                }
                let list = if want { &mut on } else { &mut off };
                list.push(uid);
            }
            for (uids, want) in [(on, true), (off, false)] {
                if uids.is_empty() {
                    continue;
                }
                match source.store_flags(&uids, flag, want) {
                    Ok(()) => {
                        report.marks_pushed += uids.len() as u64;
                        for uid in uids {
                            if let Some(flags) = server.get_mut(&uid) {
                                crate::azlin_sync::set_flag(flags, flag, want);
                            }
                        }
                    }
                    // The marks stay, and the next Send/Receive tries again.
                    Err(SyncError::Protocol(why)) => report.problem = Some(why),
                    Err(e) => return Err(e),
                }
            }
        }
    }

    // 2. What the server no longer has.
    let complete = server.len() as u64 >= u64::from(selected.exists);
    let gone: Vec<IndexEntry> = if complete {
        index
            .values()
            .filter(|entry| entry.uid < floor && !server.contains_key(&entry.uid))
            .cloned()
            .collect()
    } else {
        Vec::new()
    };
    if !gone.is_empty() {
        match clocks.hold_time(now) {
            Ok(at) => {
                crate::azlin_sync::hold(store, key, &gone, at, index, report)?;
                changed = true;
            }
            Err(refusal) => {
                report.kept_undated += gone.len() as u64;
                report.clock_refused = Some(refusal.to_string());
            }
        }
    }

    // The marks the server has now are dropped, so are those of messages that are gone.
    if let Some(marks) = marks.as_mut() {
        let before = (marks.read.len(), marks.flagged.len());
        let settled = |uid: u32, flag: &str, want: bool| match server.get(&uid) {
            Some(flags) => uid < floor && index.contains_key(&uid) && has_flag(flags, flag) == want,
            None => uid < floor && complete && !index.contains_key(&uid) && gone.iter().any(|g| g.uid == uid),
        };
        marks.read.retain(|&uid, &mut want| !settled(uid, "\\Seen", want));
        marks.flagged.retain(|&uid, &mut want| !settled(uid, "\\Flagged", want));
        if (marks.read.len(), marks.flagged.len()) != before {
            store
                .put(&crate::listing::flags_key(key), marks.to_json().as_bytes())
                .map_err(storage)?;
        }
    }

    // 3. The flags other programs changed.
    for entry in index.values_mut() {
        let Some(flags) = server.get(&entry.uid) else {
            continue;
        };
        if entry.uid < floor && !same_flags(&entry.flags, flags) {
            entry.flags = flags.clone();
            report.flags_updated += 1;
            changed = true;
        }
    }
    Ok(changed)
}

/// The `.eml` key of a message: the month the server received it.
fn message_path(folder: &str, meta: &MessageMeta) -> String {
    let (year, month) = meta.internal_date.map_or((0, 0), message::year_month);
    store::message_key(folder, year, month, meta.uid)
}

/// Whether the message's file is there whole: not empty, and as big as the server says.
fn already_written(store: &MailStore, path: &str, size: Option<u64>) -> bool {
    match store.size_of(path) {
        Some(len) if len > 0 => size.is_none_or(|size| size == len),
        _ => false,
    }
}

/// The folder's index, by UID; empty when there is none (a file that is not there). A read that
/// FAILED is an error, never an empty folder: the index written from the server's mail alone would
/// drop every line it held (X-DELTA-SYNC4-21).
pub(crate) fn read_index(
    store: &MailStore,
    folder: &str,
) -> Result<BTreeMap<u32, IndexEntry>, SyncError> {
    match store.get(&store::index_key(folder)) {
        Ok(bytes) => Ok(store::index_from_jsonl(&String::from_utf8_lossy(&bytes))
            .into_iter()
            .map(|entry| (entry.uid, entry))
            .collect()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(BTreeMap::new()),
        Err(e) => Err(storage(e)),
    }
}

/// The `synced_at` a checkpoint writes: the clock of this computer when [`Clocks::recorded`] accepts it, else what the
/// folder's file said before (none for a folder never synced).
struct Stamp(String);

impl Stamp {
    fn of(clocks: &Clocks, now: i64, before: &str) -> Stamp {
        Stamp(match clocks.recorded(now) {
            Some(at) => message::rfc3339_utc(i64::try_from(at).unwrap_or(i64::MAX)),
            None => before.to_string(),
        })
    }
}

/// Writes the index (when `with_index`) and then the state: the state never names a UID the
/// index file does not have.
fn write_checkpoint(
    store: &MailStore,
    folder: &str,
    index: &BTreeMap<u32, IndexEntry>,
    state: &mut FolderState,
    synced_at: Stamp,
    with_index: bool,
) -> Result<(), SyncError> {
    if with_index {
        let entries: Vec<IndexEntry> = index.values().cloned().collect();
        store
            .put(
                &store::index_key(folder),
                store::index_to_jsonl(&entries).as_bytes(),
            )
            .map_err(storage)?;
    }
    state.messages = index.len() as u64;
    state.synced_at = synced_at.0;
    store
        .put(&store::state_key(folder), state.to_json().as_bytes())
        .map_err(storage)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;
    use crate::{
        store::{index_from_jsonl, index_key, message_key, state_key},
        testutil::{MailFolder, TempDir},
    };

    /// 2026-09-30T08:42:00Z
    const SEP_30: i64 = 1_790_757_720;

    fn message(n: u32) -> Vec<u8> {
        format!(
            "Message-ID: <m{n}@example.org>\r\nDate: Wed, 30 Sep 2026 10:42:00 +0200\r\n\
             From: Ada <ada@example.org>\r\nTo: ben@example.org\r\nSubject: Message {n}\r\n\r\n\
             Body {n}\r\n"
        )
        .into_bytes()
    }

    #[derive(Default)]
    struct FakeFolder {
        attributes: Vec<String>,
        uidvalidity: u32,
        messages: BTreeMap<u32, Vec<u8>>,
    }

    /// An in-memory server that counts what it is asked for.
    #[derive(Default)]
    struct FakeServer {
        folders: BTreeMap<String, FakeFolder>,
        selected: Option<String>,
        /// UIDs whose bodies were fetched, per folder, in order.
        fetched: Vec<(String, u32)>,
        body_fetches: usize,
        searches: usize,
        /// Fail the n-th body fetch (from 1), once.
        fail_body_fetch: Option<usize>,
        /// UIDs to leave out of body answers (expunged meanwhile).
        vanished: Vec<u32>,
        /// Answer SELECT without UIDNEXT (it is optional in IMAP4rev1).
        hide_uid_next: bool,
        /// The INTERNALDATE every message answers: the server's clock (default SEP_30).
        internal: Option<i64>,
        /// Answers flags and takes changes of them: the flags of a message by folder and UID (a
        /// message without an entry has `\Seen`). `None`: the server cannot tell.
        flags: Option<BTreeMap<(String, u32), Vec<String>>>,
        /// Every `store_flags`: folder, UIDs, flag, on.
        stored: Vec<(String, Vec<u32>, String, bool)>,
        /// The folders opened for changes.
        opened_rw: Vec<String>,
        /// Refuse every change of flags.
        refuse_store: bool,
        /// Answer the list of flags with nothing, whatever the folder holds.
        flags_answer_empty: bool,
        /// The UIDs `search_since` answers (the recent mail); `None`: the server cannot say.
        recent: Option<Vec<u32>>,
    }

    impl FakeServer {
        /// Adds a folder with these attributes and messages (UIDVALIDITY 1).
        fn with_folder(mut self, name: &str, attributes: &[&str], uids: &[u32]) -> FakeServer {
            self.folders.insert(
                name.to_string(),
                FakeFolder {
                    attributes: attributes.iter().map(|a| a.to_string()).collect(),
                    uidvalidity: 1,
                    messages: uids.iter().map(|&u| (u, message(u))).collect(),
                },
            );
            self
        }

        fn folder(&self) -> &FakeFolder {
            &self.folders[self.selected.as_ref().unwrap()]
        }

        fn fetched_uids(&self, folder: &str) -> Vec<u32> {
            self.fetched
                .iter()
                .filter(|(f, _)| f == folder)
                .map(|(_, u)| *u)
                .collect()
        }
    }

    impl MailSource for FakeServer {
        fn list(&mut self) -> Result<Vec<ServerMailbox>, SyncError> {
            Ok(self
                .folders
                .iter()
                .map(|(name, f)| ServerMailbox {
                    name: name.clone(),
                    delimiter: Some(String::from("/")),
                    attributes: f.attributes.clone(),
                })
                .collect())
        }

        fn select(&mut self, name: &str) -> Result<Selected, SyncError> {
            let f = self
                .folders
                .get(name)
                .ok_or_else(|| SyncError::Protocol(format!("no folder {name}")))?;
            let selected = Selected {
                uidvalidity: f.uidvalidity,
                uid_next: if self.hide_uid_next {
                    None
                } else {
                    Some(f.messages.keys().last().map_or(1, |u| u + 1))
                },
                exists: f.messages.len() as u32,
            };
            self.selected = Some(name.to_string());
            Ok(selected)
        }

        fn search_from(&mut self, first: u32) -> Result<Vec<u32>, SyncError> {
            self.searches += 1;
            let uids: Vec<u32> = self.folder().messages.keys().copied().collect();
            let mut found: Vec<u32> = uids.iter().copied().filter(|&u| u >= first).collect();
            // `n:*` matches the newest message even when n is above it (RFC 3501).
            if let Some(&newest) = uids.last() {
                if !found.contains(&newest) {
                    found.push(newest);
                }
            }
            found.reverse();
            Ok(found)
        }

        fn fetch_meta(&mut self, uids: &[u32]) -> Result<Vec<MessageMeta>, SyncError> {
            let internal = self.internal.unwrap_or(SEP_30);
            let name = self.selected.clone().unwrap();
            let f = self.folder();
            Ok(uids
                .iter()
                .filter_map(|u| {
                    f.messages.get(u).map(|m| MessageMeta {
                        uid: *u,
                        size: Some(m.len() as u64),
                        flags: self
                            .flags
                            .as_ref()
                            .and_then(|state| state.get(&(name.clone(), *u)).cloned())
                            .unwrap_or_else(|| vec![String::from("\\Seen")]),
                        internal_date: Some(internal),
                    })
                })
                .collect())
        }

        fn search_since(&mut self, _since: &str) -> Result<Option<Vec<u32>>, SyncError> {
            Ok(self.recent.clone())
        }

        fn select_rw(&mut self, name: &str) -> Result<Selected, SyncError> {
            self.opened_rw.push(name.to_string());
            self.select(name)
        }

        fn all_flags(&mut self, _exists: u32) -> Result<Option<UidFlags>, SyncError> {
            let Some(state) = &self.flags else {
                return Ok(None);
            };
            if self.flags_answer_empty {
                return Ok(Some(Vec::new()));
            }
            let name = self.selected.clone().unwrap();
            Ok(Some(
                self.folders[&name]
                    .messages
                    .keys()
                    .map(|&u| {
                        let flags = state
                            .get(&(name.clone(), u))
                            .cloned()
                            .unwrap_or_else(|| vec![String::from("\\Seen")]);
                        (u, flags)
                    })
                    .collect(),
            ))
        }

        fn store_flags(&mut self, uids: &[u32], flag: &str, on: bool) -> Result<(), SyncError> {
            if self.refuse_store {
                return Err(SyncError::Protocol(String::from("UID STORE: no permission")));
            }
            let name = self.selected.clone().unwrap();
            self.stored
                .push((name.clone(), uids.to_vec(), flag.to_string(), on));
            let state = self.flags.get_or_insert_with(BTreeMap::new);
            for &uid in uids {
                let flags = state
                    .entry((name.clone(), uid))
                    .or_insert_with(|| vec![String::from("\\Seen")]);
                crate::azlin_sync::set_flag(flags, flag, on);
            }
            Ok(())
        }

        fn fetch_bodies(&mut self, uids: &[u32]) -> Result<Vec<(u32, Vec<u8>)>, SyncError> {
            self.body_fetches += 1;
            if self.fail_body_fetch == Some(self.body_fetches) {
                self.fail_body_fetch = None;
                return Err(SyncError::Connect(String::from("connection reset")));
            }
            let name = self.selected.clone().unwrap();
            let mut out = Vec::new();
            for u in uids {
                if self.vanished.contains(u) {
                    continue;
                }
                if let Some(m) = self.folders[&name].messages.get(u) {
                    out.push((*u, m.clone()));
                    self.fetched.push((name.clone(), *u));
                }
            }
            Ok(out)
        }
    }

    fn options() -> SyncOptions {
        SyncOptions {
            batch_messages: 2,
            batch_bytes: 1 << 20,
            meta_chunk: 3,
            now: SEP_30,
            window: None,
            older: None,
        }
    }

    fn run(server: &mut FakeServer, store: &MailStore) -> Result<SyncReport, SyncError> {
        sync_account(server, store, &options(), &mut |_| true)
    }

    fn index(store: &MailStore, folder: &str) -> Vec<IndexEntry> {
        index_from_jsonl(&String::from_utf8(store.get(&index_key(folder)).unwrap()).unwrap())
    }

    const DAY: i64 = 86_400;

    /// X-APPS4B-3, RED on the code before: `removed/outbox/` - what Delete in the Outbox holds, for every kind of account -
    /// was swept only by an Azlin account's Send/Receive; an IMAP account's holds stayed for ever. Now the IMAP
    /// Send/Receive sweeps by the one rule: the EARLIER of the clock of this computer and an independent reading, the
    /// server's newest INTERNALDATE of the mail it fetched. A hold made at SEP_30: 100 days on by this computer's clock
    /// with the server's newest mail 30 days after the hold, it stays; a Send/Receive that fetches no mail has no reading
    /// and sweeps nothing; mail the server dated 95 days on lets the sweep delete it.
    #[test]
    fn x_apps4b_3_the_outbox_hold_of_an_imap_account_is_swept_by_the_earlier_of_the_clock_and_the_servers_mail(
    ) {
        let dir = TempDir::new("imap-sweep");
        let store = MailStore::new(dir.folder());
        let mut server = FakeServer::default().with_folder("INBOX", &[], &[1]);
        run(&mut server, &store).unwrap();
        let held = "removed/outbox/20260930T084200Z";
        store.put(&format!("{held}/a.eml"), b"the letter").unwrap();
        store.put(&format!("{held}/a.json"), b"{}").unwrap();
        let swept = |store: &MailStore| store.keys(store::REMOVED_PREFIX).is_empty();
        let at = |now: i64| SyncOptions { now, ..options() };
        let arrive = |server: &mut FakeServer, uid: u32, internal: i64| {
            server.internal = Some(internal);
            server
                .folders
                .get_mut("INBOX")
                .unwrap()
                .messages
                .insert(uid, message(uid));
        };
        // The server's newest mail says 30 days; this computer says 100: the earlier reading decides.
        arrive(&mut server, 2, SEP_30 + 30 * DAY);
        sync_account(&mut server, &store, &at(SEP_30 + 100 * DAY), &mut |_| true).unwrap();
        assert!(!swept(&store), "{:?}", store.keys(store::REMOVED_PREFIX));
        // No mail is fetched: no reading, no sweep, whatever the clock says.
        let report =
            sync_account(&mut server, &store, &at(SEP_30 + 100 * DAY), &mut |_| true).unwrap();
        assert_eq!(report.fetched(), 0);
        assert!(!swept(&store), "no reading, no sweep");
        // Mail the server dated 95 days on: the server agrees that the hold is 90 days old.
        arrive(&mut server, 3, SEP_30 + 95 * DAY);
        sync_account(&mut server, &store, &at(SEP_30 + 100 * DAY), &mut |_| true).unwrap();
        assert!(swept(&store), "{:?}", store.keys(store::REMOVED_PREFIX));
        // And a clock that is behind the server's mail decides by itself: a second hold, 89 days by the clock.
        let second = "removed/outbox/20270108T000000Z";
        store.put(&format!("{second}/b.json"), b"{}").unwrap();
        arrive(&mut server, 4, SEP_30 + 400 * DAY);
        sync_account(&mut server, &store, &at(SEP_30 + 189 * DAY), &mut |_| true).unwrap();
        assert!(
            !swept(&store),
            "the clock says 89 days since the second hold: {:?}",
            store.keys(store::REMOVED_PREFIX)
        );
    }

    /// X-DELTA-APPS5-1, the other writer of the floor: the IMAP Send/Receive recorded its `synced_at` as the raw clock, so
    /// a Send/Receive on a clock ten years ahead made every later right clock "a day behind" it - and the floor that
    /// Delete in the Outbox of an IMAP account is set against was a clock that was wrong. Now it records by the rule of the
    /// Azlin sync: a clock ten years ahead, one a year back and one that is not set record nothing (the file keeps
    /// what it said); one a day on is the time.
    #[test]
    fn x_delta_apps5_1_an_imap_send_receive_records_no_clock_the_rule_refused() {
        let dir = TempDir::new("imap-stamp");
        let store = MailStore::new(dir.folder());
        let mut server = FakeServer::default().with_folder("INBOX", &[], &[1]);
        run(&mut server, &store).unwrap();
        let stamp = |s: &MailStore| {
            FolderState::from_json(
                &String::from_utf8(s.get(&store::state_key("inbox")).unwrap()).unwrap(),
            )
            .unwrap()
            .synced_at
        };
        assert_eq!(stamp(&store), "2026-09-30T08:42:00Z");
        let at = |now: i64| SyncOptions { now, ..options() };
        for now in [SEP_30 + 10 * 366 * DAY, SEP_30 - 365 * DAY, 0] {
            sync_account(&mut server, &store, &at(now), &mut |_| true).unwrap();
            assert_eq!(stamp(&store), "2026-09-30T08:42:00Z", "clock {now}");
        }
        sync_account(&mut server, &store, &at(SEP_30 + DAY), &mut |_| true).unwrap();
        assert_eq!(stamp(&store), message::rfc3339_utc(SEP_30 + DAY));
    }

    /// X-DELTA-SYNC4-21. RED on the code before: an index that could not be READ was an empty one,
    /// and the next mail that arrived was written into an index of its own line alone - the lines
    /// of the mail synced before were gone from the folder.
    #[test]
    fn x_delta_sync4_21_an_unreadable_index_ends_the_imap_sync_and_rewrites_nothing() {
        let dir = TempDir::new("imap-unreadable");
        let store = MailStore::new(dir.folder());
        let mut server = FakeServer::default().with_folder("INBOX", &[], &[1, 2]);
        run(&mut server, &store).unwrap();
        // A new message arrives; the index cannot be read.
        server
            .folders
            .get_mut("INBOX")
            .unwrap()
            .messages
            .insert(3, message(3));
        let file = dir.0.join(index_key("inbox"));
        let before = std::fs::read(&file).unwrap();
        crate::testutil::make_unreadable(&file);
        let failed = run(&mut server, &store);
        crate::testutil::make_readable(&file);
        assert!(matches!(failed, Err(SyncError::Storage(_))), "{failed:?}");
        assert_eq!(
            std::fs::read(&file).unwrap(),
            before,
            "the index was not written from nothing"
        );
        // Readable again: the message comes, the other lines stay.
        run(&mut server, &store).unwrap();
        assert_eq!(index(&store, "inbox").len(), 3);
    }

    /// X-DELTA-SYNC4-21. RED on the code before: the renumbering carried the mail filed here with
    /// `store.get().ok()`: a file that could not be READ was left out of the new index and moved into
    /// stale/ with the old numbering - hidden from the folder.
    #[test]
    fn x_delta_sync4_21_an_unreadable_local_mail_ends_a_renumbering_before_anything_is_moved() {
        let dir = TempDir::new("imap-renumber-unreadable");
        let store = MailStore::new(dir.folder());
        let mut server = FakeServer::default().with_folder("INBOX", &[], &[1, 2]);
        run(&mut server, &store).unwrap();
        let flags = [String::from("\\Seen")];
        let filed =
            crate::send::file_message(&dir.folder(), "inbox", &message(9), &flags, SEP_30).unwrap();
        // The server renumbers the folder.
        server.folders.get_mut("INBOX").unwrap().uidvalidity = 2;
        let file = dir.0.join(&filed.path);
        crate::testutil::make_unreadable(&file);
        let failed = run(&mut server, &store);
        crate::testutil::make_readable(&file);
        assert!(matches!(failed, Err(SyncError::Storage(_))), "{failed:?}");
        assert!(
            store.get(&filed.path).is_ok(),
            "the file is where it was, not in stale/"
        );
        // Readable again: the renumbering carries the mail.
        run(&mut server, &store).unwrap();
        assert!(index(&store, "inbox")
            .iter()
            .any(|e| e.uid >= crate::send::LOCAL_UID_FLOOR));
    }

    #[test]
    fn x_delta_sync4_21_an_unreadable_state_ends_the_imap_sync_and_rewrites_nothing() {
        let dir = TempDir::new("imap-unreadable-state");
        let store = MailStore::new(dir.folder());
        let mut server = FakeServer::default().with_folder("INBOX", &[], &[1, 2]);
        run(&mut server, &store).unwrap();
        let file = dir.0.join(state_key("inbox"));
        let before = std::fs::read(&file).unwrap();
        crate::testutil::make_unreadable(&file);
        let failed = run(&mut server, &store);
        crate::testutil::make_readable(&file);
        assert!(matches!(failed, Err(SyncError::Storage(_))), "{failed:?}");
        assert_eq!(
            std::fs::read(&file).unwrap(),
            before,
            "the state was not started anew"
        );
    }

    fn windowed_options(months: u32, max_messages: u32) -> SyncOptions {
        SyncOptions {
            window: Some(Window {
                months,
                max_messages,
            }),
            ..options()
        }
    }

    fn inbox_mailbox(server: &mut FakeServer) -> LocalMailbox {
        folders::local_mailboxes(&server.list().unwrap()).remove(0)
    }

    fn uids_of(store: &MailStore, folder: &str) -> Vec<u32> {
        index(store, folder).iter().map(|e| e.uid).collect()
    }

    /// RED before: the first sync downloaded the whole folder, whatever its size: a mailbox of 20 GB
    /// was twenty hours of waiting. Now a new folder gets its newest messages, its recent mail, and the
    /// rest is counted, not downloaded.
    #[test]
    fn the_first_sync_downloads_the_newest_messages_up_to_the_limit_and_counts_the_rest() {
        let dir = TempDir::new("imap-window-count");
        let store = MailStore::new(dir.folder());
        let all: Vec<u32> = (1..=10).collect();
        let mut server = FakeServer::default().with_folder("INBOX", &[], &all);
        let report = sync_account(&mut server, &store, &windowed_options(0, 4), &mut |_| true).unwrap();
        assert_eq!(uids_of(&store, "inbox"), vec![7, 8, 9, 10]);
        assert_eq!(report.fetched(), 4);
        assert_eq!(report.folders[0].not_downloaded, 6);
        let kept = state(&store, "inbox");
        assert_eq!((kept.floor_uid, kept.not_downloaded, kept.last_uid), (7, 6, 10));
        // The next one fetches only what is new, and the left-out count stays.
        server.folders.get_mut("INBOX").unwrap().messages.insert(11, message(11));
        let again = sync_account(&mut server, &store, &windowed_options(0, 4), &mut |_| true).unwrap();
        assert_eq!(again.fetched(), 1);
        assert_eq!(uids_of(&store, "inbox"), vec![7, 8, 9, 10, 11]);
        assert_eq!(again.folders[0].not_downloaded, 6);
    }

    #[test]
    fn the_months_and_the_count_both_limit_and_the_fewer_wins() {
        let all: Vec<u32> = (1..=10).collect();
        for (recent, months, max, want) in [
            (vec![8, 9, 10], 12, 5000, vec![8, 9, 10]),
            ((2..=10).collect::<Vec<u32>>(), 12, 3, vec![8, 9, 10]),
            ((1..=10).collect::<Vec<u32>>(), 12, 0, (1..=10).collect()),
        ] {
            let dir = TempDir::new("imap-window-both");
            let store = MailStore::new(dir.folder());
            let mut server = FakeServer {
                recent: Some(recent),
                ..FakeServer::default()
            }
            .with_folder("INBOX", &[], &all);
            sync_account(&mut server, &store, &windowed_options(months, max), &mut |_| true).unwrap();
            assert_eq!(uids_of(&store, "inbox"), want, "months {months}, max {max}");
        }
    }

    #[test]
    fn a_folder_of_old_mail_only_downloads_nothing_and_is_not_asked_again() {
        let dir = TempDir::new("imap-window-old");
        let store = MailStore::new(dir.folder());
        let mut server = FakeServer {
            recent: Some(Vec::new()),
            ..FakeServer::default()
        }
        .with_folder("INBOX", &[], &[1, 2, 3]);
        let report = sync_account(&mut server, &store, &windowed_options(12, 5000), &mut |_| true).unwrap();
        assert_eq!(report.fetched(), 0);
        assert_eq!(report.folders[0].not_downloaded, 3);
        let kept = state(&store, "inbox");
        assert_eq!((kept.floor_uid, kept.last_uid), (4, 3));
        // Mail that arrives is fetched even though it is not "recent" to a server that lists none.
        server.folders.get_mut("INBOX").unwrap().messages.insert(4, message(4));
        let again = sync_account(&mut server, &store, &windowed_options(12, 5000), &mut |_| true).unwrap();
        assert_eq!(again.fetched(), 1);
        assert_eq!(uids_of(&store, "inbox"), vec![4]);
    }

    #[test]
    fn load_older_mail_takes_the_next_newest_below_the_floor_until_none_is_left() {
        let dir = TempDir::new("imap-window-older");
        let store = MailStore::new(dir.folder());
        let all: Vec<u32> = (1..=10).collect();
        let mut server = FakeServer::default().with_folder("INBOX", &[], &all);
        sync_account(&mut server, &store, &windowed_options(0, 4), &mut |_| true).unwrap();
        let mailbox = inbox_mailbox(&mut server);
        let older = |count: usize| SyncOptions {
            older: Some(count),
            ..windowed_options(0, 4)
        };
        let report = sync_folder(&mut server, &store, &mailbox, &older(3), &mut |_| true).unwrap();
        assert_eq!(report.fetched, 3);
        assert_eq!(report.not_downloaded, 3);
        assert_eq!(uids_of(&store, "inbox"), vec![4, 5, 6, 7, 8, 9, 10]);
        let kept = state(&store, "inbox");
        assert_eq!((kept.floor_uid, kept.last_uid), (4, 10), "new mail is still looked for above the last UID");
        let report = sync_folder(&mut server, &store, &mailbox, &older(10), &mut |_| true).unwrap();
        assert_eq!((report.fetched, report.not_downloaded), (3, 0));
        assert_eq!(uids_of(&store, "inbox"), all);
        assert_eq!(state(&store, "inbox").floor_uid, 0, "everything is here");
        // Nothing older is left: nothing is fetched.
        let report = sync_folder(&mut server, &store, &mailbox, &older(10), &mut |_| true).unwrap();
        assert_eq!(report.fetched, 0);
    }

    /// A folder that was synced whole before the window existed, and a folder with no window set, keep
    /// downloading everything new.
    #[test]
    fn a_folder_without_a_floor_is_not_windowed_and_a_renumbered_one_is() {
        let dir = TempDir::new("imap-window-old-state");
        let store = MailStore::new(dir.folder());
        let all: Vec<u32> = (1..=6).collect();
        let mut server = FakeServer::default().with_folder("INBOX", &[], &[1, 2]);
        run(&mut server, &store).unwrap();
        for uid in 3..=6 {
            server.folders.get_mut("INBOX").unwrap().messages.insert(uid, message(uid));
        }
        sync_account(&mut server, &store, &windowed_options(0, 2), &mut |_| true).unwrap();
        assert_eq!(uids_of(&store, "inbox"), all, "a synced folder takes all that is new");
        server.folders.get_mut("INBOX").unwrap().uidvalidity = 2;
        sync_account(&mut server, &store, &windowed_options(0, 2), &mut |_| true).unwrap();
        assert_eq!(uids_of(&store, "inbox"), vec![5, 6], "renumbered: a new folder, windowed");
    }

    /// A server that tells and takes flags, with these messages in its INBOX.
    fn flag_server(uids: &[u32]) -> FakeServer {
        FakeServer {
            flags: Some(BTreeMap::new()),
            ..FakeServer::default()
        }
        .with_folder("INBOX", &[], uids)
    }

    fn flags_of(store: &MailStore, folder: &str, uid: u32) -> Vec<String> {
        index(store, folder)
            .into_iter()
            .find(|e| e.uid == uid)
            .map(|e| e.flags)
            .unwrap_or_default()
    }

    fn marks_file(store: &MailStore, folder: &str) -> crate::listing::LocalFlags {
        crate::read_flags(store, folder).unwrap()
    }

    fn put_marks(store: &MailStore, folder: &str, read: &[(u32, bool)], flagged: &[(u32, bool)]) {
        let mut marks = crate::listing::LocalFlags::create();
        marks.read.extend(read.iter().copied());
        marks.flagged.extend(flagged.iter().copied());
        store
            .put(&crate::listing::flags_key(folder), marks.to_json().as_bytes())
            .unwrap();
    }

    /// RED before: the sync read the flags of a message once, when it fetched it. Read on the
    /// phone or starred on the web, the message stayed as it was here for good.
    #[test]
    fn a_flag_another_program_changed_on_the_server_reaches_the_index() {
        let dir = TempDir::new("imap-flags-in");
        let store = MailStore::new(dir.folder());
        let mut server = flag_server(&[1, 2, 3]);
        run(&mut server, &store).unwrap();
        let state = server.flags.as_mut().unwrap();
        state.insert((String::from("INBOX"), 1), vec![]);
        state.insert(
            (String::from("INBOX"), 2),
            vec![String::from("\\Seen"), String::from("\\Flagged")],
        );
        let report = run(&mut server, &store).unwrap();
        assert_eq!(report.folders[0].flags_updated, 2);
        assert_eq!(report.fetched(), 0);
        assert_eq!(flags_of(&store, "inbox", 1), Vec::<String>::new());
        assert_eq!(
            flags_of(&store, "inbox", 2),
            vec![String::from("\\Seen"), String::from("\\Flagged")]
        );
        assert_eq!(flags_of(&store, "inbox", 3), vec![String::from("\\Seen")]);
        assert!(server.opened_rw.is_empty(), "no marks: the folder is only examined");
    }

    /// RED before: a message deleted on the server (by the webmail, by a filter, by the user on
    /// another device) stayed in the folder here for ever.
    #[test]
    fn a_message_the_server_lost_is_held_under_removed_and_leaves_the_folder() {
        let dir = TempDir::new("imap-gone");
        let store = MailStore::new(dir.folder());
        let mut server = flag_server(&[1, 2, 3]);
        run(&mut server, &store).unwrap();
        let path = index(&store, "inbox")[1].path.clone();
        server.folders.get_mut("INBOX").unwrap().messages.remove(&2);
        let report = run(&mut server, &store).unwrap();
        assert_eq!(report.removed(), 1);
        let uids: Vec<u32> = index(&store, "inbox").iter().map(|e| e.uid).collect();
        assert_eq!(uids, vec![1, 3]);
        assert_eq!(store.size_of(&path), None, "the file left the folder");
        let held = store.keys(store::REMOVED_PREFIX);
        assert!(
            held.iter().any(|key| key.ends_with("/2.eml")),
            "the copy is held, not deleted: {held:?}"
        );
        // A second run finds nothing more to do.
        let again = run(&mut server, &store).unwrap();
        assert_eq!(again.removed(), 0);
    }

    /// An answer that lists fewer messages than SELECT counted is a server that was changing, or
    /// one that failed half way: it takes nothing out of the folder.
    #[test]
    fn a_short_answer_of_flags_takes_nothing_out_of_the_folder() {
        let dir = TempDir::new("imap-short");
        let store = MailStore::new(dir.folder());
        let mut server = flag_server(&[1, 2, 3]);
        run(&mut server, &store).unwrap();
        server.flags_answer_empty = true;
        let report = run(&mut server, &store).unwrap();
        assert_eq!(report.removed(), 0);
        assert_eq!(index(&store, "inbox").len(), 3);
        assert!(store.keys(store::REMOVED_PREFIX).is_empty());
    }

    /// A folder the user emptied on the server is empty here too (after the 90 days' hold).
    #[test]
    fn an_emptied_folder_empties_the_index() {
        let dir = TempDir::new("imap-emptied");
        let store = MailStore::new(dir.folder());
        let mut server = flag_server(&[1, 2]);
        run(&mut server, &store).unwrap();
        server.folders.get_mut("INBOX").unwrap().messages.clear();
        let report = run(&mut server, &store).unwrap();
        assert_eq!(report.removed(), 2);
        assert!(index(&store, "inbox").is_empty());
    }

    /// A clock that cannot date the hold keeps the lines where they are and says how many.
    #[test]
    fn a_clock_that_cannot_date_the_hold_keeps_the_messages_the_server_lost() {
        let dir = TempDir::new("imap-gone-clock");
        let store = MailStore::new(dir.folder());
        let mut server = flag_server(&[1, 2]);
        run(&mut server, &store).unwrap();
        server.folders.get_mut("INBOX").unwrap().messages.remove(&1);
        let behind = SyncOptions {
            now: SEP_30 - 365 * DAY,
            ..options()
        };
        let report = sync_account(&mut server, &store, &behind, &mut |_| true).unwrap();
        assert_eq!(report.removed(), 0);
        assert_eq!(report.kept_undated(), 1);
        assert_eq!(index(&store, "inbox").len(), 2);
        // A right clock takes it out.
        let report = run(&mut server, &store).unwrap();
        assert_eq!(report.removed(), 1);
    }

    /// RED before: a mark made here (read, unread, starred) never left this computer.
    #[test]
    fn marks_made_here_are_set_on_the_server_and_dropped() {
        let dir = TempDir::new("imap-marks-out");
        let store = MailStore::new(dir.folder());
        let mut server = flag_server(&[1, 2, 3]);
        run(&mut server, &store).unwrap();
        // The user marked message 1 unread, 2 starred, and 3 read (it is read already).
        put_marks(&store, "inbox", &[(1, false), (3, true)], &[(2, true)]);
        let report = run(&mut server, &store).unwrap();
        assert_eq!(report.folders[0].marks_pushed, 2);
        assert_eq!(server.opened_rw, vec![String::from("INBOX")]);
        let mut stored = server.stored.clone();
        stored.sort();
        assert_eq!(
            stored,
            vec![
                (String::from("INBOX"), vec![1], String::from("\\Seen"), false),
                (String::from("INBOX"), vec![2], String::from("\\Flagged"), true),
            ]
        );
        assert_eq!(flags_of(&store, "inbox", 1), Vec::<String>::new());
        assert_eq!(
            flags_of(&store, "inbox", 2),
            vec![String::from("\\Seen"), String::from("\\Flagged")]
        );
        let marks = marks_file(&store, "inbox");
        assert!(marks.read.is_empty() && marks.flagged.is_empty(), "{marks:?}");
        // The next run has nothing to push and opens the folder read-only.
        server.stored.clear();
        server.opened_rw.clear();
        run(&mut server, &store).unwrap();
        assert!(server.stored.is_empty() && server.opened_rw.is_empty());
    }

    /// A server that refuses the change keeps the marks for the next try; the new mail comes.
    #[test]
    fn a_server_that_refuses_a_mark_keeps_it_and_the_new_mail_still_comes() {
        let dir = TempDir::new("imap-marks-refused");
        let store = MailStore::new(dir.folder());
        let mut server = flag_server(&[1, 2]);
        run(&mut server, &store).unwrap();
        put_marks(&store, "inbox", &[(1, false)], &[]);
        server.refuse_store = true;
        server
            .folders
            .get_mut("INBOX")
            .unwrap()
            .messages
            .insert(3, message(3));
        let report = run(&mut server, &store).unwrap();
        assert_eq!(report.fetched(), 1);
        assert_eq!(report.folders[0].marks_pushed, 0);
        assert!(
            report.folders[0]
                .problem
                .as_deref()
                .is_some_and(|why| why.contains("no permission")),
            "{:?}",
            report.folders[0].problem
        );
        assert_eq!(marks_file(&store, "inbox").read.get(&1), Some(&false));
        // Allowed again: the mark goes.
        server.refuse_store = false;
        let report = run(&mut server, &store).unwrap();
        assert_eq!(report.folders[0].marks_pushed, 1);
        assert!(marks_file(&store, "inbox").read.is_empty());
    }

    /// The marks of a message the server lost are dropped with it; a mark of mail written here
    /// (a local UID) and one of a message not fetched yet stay.
    #[test]
    fn marks_of_lost_messages_are_dropped_and_the_others_wait() {
        let dir = TempDir::new("imap-marks-gone");
        let store = MailStore::new(dir.folder());
        let mut server = flag_server(&[1, 2]);
        run(&mut server, &store).unwrap();
        let local = crate::send::LOCAL_UID_FLOOR;
        put_marks(&store, "inbox", &[(1, false), (7, true), (local, true)], &[]);
        server.folders.get_mut("INBOX").unwrap().messages.remove(&1);
        run(&mut server, &store).unwrap();
        let marks = marks_file(&store, "inbox");
        assert_eq!(
            marks.read.keys().copied().collect::<Vec<u32>>(),
            vec![7, local],
            "{marks:?}"
        );
        assert!(server.stored.is_empty());
    }

    fn state(store: &MailStore, folder: &str) -> FolderState {
        FolderState::from_json(&String::from_utf8(store.get(&state_key(folder)).unwrap()).unwrap())
            .unwrap()
    }

    #[test]
    fn the_first_sync_writes_every_message_its_index_and_its_state() {
        let dir = TempDir::new("sync");
        let store = MailStore::new(dir.folder());
        let mut server = FakeServer::default()
            .with_folder("INBOX", &[], &[1, 2, 3, 5, 8])
            .with_folder("Junk", &["\\Junk"], &[4]);
        let report = run(&mut server, &store).unwrap();
        assert_eq!(report.fetched(), 6);
        assert_eq!(report.reused(), 0);
        for uid in [1, 2, 3, 5, 8] {
            assert_eq!(
                store.get(&message_key("inbox", 2026, 9, uid)).unwrap(),
                message(uid)
            );
        }
        assert_eq!(
            store.get(&message_key("spam", 2026, 9, 4)).unwrap(),
            message(4)
        );
        let inbox = index(&store, "inbox");
        assert_eq!(
            inbox.iter().map(|e| e.uid).collect::<Vec<_>>(),
            vec![1, 2, 3, 5, 8]
        );
        assert_eq!(inbox[0].subject, "Message 1");
        assert_eq!(inbox[0].path, "mail/inbox/2026/09/1.eml");
        assert_eq!(inbox[0].flags, vec![String::from("\\Seen")]);
        let s = state(&store, "inbox");
        assert_eq!(
            (s.server_name.as_str(), s.uidvalidity, s.last_uid),
            ("INBOX", 1, 8)
        );
        assert_eq!(s.messages, 5);
        assert_eq!(s.synced_at, "2026-09-30T08:42:00Z");
        assert_eq!(state(&store, "spam").server_name, "Junk");
        assert_eq!(
            store.folders(),
            vec![String::from("inbox"), String::from("spam")]
        );
    }

    #[test]
    fn a_second_sync_fetches_nothing_twice() {
        let dir = TempDir::new("sync");
        let store = MailStore::new(dir.folder());
        let mut server = FakeServer::default()
            .with_folder("INBOX", &[], &[1, 2, 3])
            .with_folder("Spam", &[], &[7]);
        run(&mut server, &store).unwrap();
        let fetches = server.body_fetches;
        let again = run(&mut server, &store).unwrap();
        assert_eq!(again.fetched(), 0);
        assert_eq!(server.body_fetches, fetches, "no body fetch at all");
        assert_eq!(server.fetched_uids("INBOX"), vec![1, 2, 3]);
        assert_eq!(index(&store, "inbox").len(), 3);
        assert_eq!(index(&store, "spam").len(), 1);
    }

    #[test]
    fn new_mail_is_fetched_alone_even_when_the_server_has_no_uidnext() {
        let dir = TempDir::new("sync");
        let store = MailStore::new(dir.folder());
        let mut server = FakeServer::default().with_folder("INBOX", &[], &[1, 2]);
        server.hide_uid_next = true;
        run(&mut server, &store).unwrap();
        // Without UIDNEXT the folder is searched, and `3:*` answers UID 2: nothing is new.
        assert_eq!(run(&mut server, &store).unwrap().fetched(), 0);
        assert_eq!(server.fetched_uids("INBOX"), vec![1, 2]);
        server
            .folders
            .get_mut("INBOX")
            .unwrap()
            .messages
            .insert(9, message(9));
        let report = run(&mut server, &store).unwrap();
        assert_eq!(report.fetched(), 1);
        assert_eq!(server.fetched_uids("INBOX"), vec![1, 2, 9]);
        assert_eq!(
            index(&store, "inbox")
                .iter()
                .map(|e| e.uid)
                .collect::<Vec<_>>(),
            vec![1, 2, 9]
        );
        assert_eq!(state(&store, "inbox").last_uid, 9);
    }

    #[test]
    fn a_renumbered_folder_moves_aside_and_syncs_from_the_start() {
        let dir = TempDir::new("sync");
        let store = MailStore::new(dir.folder());
        let mut server = FakeServer::default().with_folder("INBOX", &[], &[1, 2]);
        run(&mut server, &store).unwrap();
        {
            let inbox = server.folders.get_mut("INBOX").unwrap();
            inbox.uidvalidity = 2;
            inbox.messages = [(1, message(21))].into_iter().collect();
        }
        let report = run(&mut server, &store).unwrap();
        assert_eq!(report.folders[0].renumbered, Some(1));
        assert_eq!(
            store.get(&message_key("inbox", 2026, 9, 1)).unwrap(),
            message(21)
        );
        assert_eq!(
            store.get("stale/inbox/1/2026/09/1.eml").unwrap(),
            message(1)
        );
        assert_eq!(
            store.get("stale/inbox/1/2026/09/2.eml").unwrap(),
            message(2)
        );
        let inbox = index(&store, "inbox");
        assert_eq!(inbox.len(), 1);
        assert_eq!(inbox[0].subject, "Message 21");
        assert_eq!(state(&store, "inbox").uidvalidity, 2);
    }

    /// A mail sent from this computer, filed by SEND into Sent before that folder was ever
    /// synced (its state says UIDVALIDITY 0, its UID is a local one).
    fn file_local_sent(store: &MailStore) -> IndexEntry {
        let flags = [String::from("\\Seen")];
        crate::send::file_message(store.folder(), "sent", &message(99), &flags, SEP_30).unwrap()
    }

    #[test]
    fn mail_sent_from_here_stays_in_sent_when_the_first_sync_adopts_the_folder() {
        let dir = TempDir::new("sync");
        let store = MailStore::new(dir.folder());
        let local = file_local_sent(&store);
        assert_eq!(state(&store, "sent").uidvalidity, 0);
        let mut server = FakeServer::default().with_folder("Sent", &["\\Sent"], &[1, 2]);
        let report = run(&mut server, &store).unwrap();
        assert_eq!(report.folders[0].renumbered, None, "nothing is moved aside");
        assert_eq!(
            index(&store, "sent").iter().map(|e| e.uid).collect::<Vec<_>>(),
            vec![1, 2, local.uid]
        );
        assert_eq!(store.get(&local.path).unwrap(), message(99));
        assert_eq!(state(&store, "sent").uidvalidity, 1, "the server's from now on");
        assert_eq!(state(&store, "sent").last_uid, 2, "a local UID is never the server's");
    }

    #[test]
    fn mail_sent_from_here_survives_the_server_renumbering_the_folder() {
        let dir = TempDir::new("sync");
        let store = MailStore::new(dir.folder());
        let mut server = FakeServer::default().with_folder("Sent", &["\\Sent"], &[1, 2]);
        run(&mut server, &store).unwrap();
        let local = file_local_sent(&store);
        {
            let sent = server.folders.get_mut("Sent").unwrap();
            sent.uidvalidity = 2;
            sent.messages = [(1, message(21))].into_iter().collect();
        }
        let report = run(&mut server, &store).unwrap();
        assert_eq!(report.folders[0].renumbered, Some(1));
        assert_eq!(
            store.get("stale/sent/1/2026/09/2.eml").unwrap(),
            message(2),
            "the server's old numbering is moved aside"
        );
        let sent = index(&store, "sent");
        assert_eq!(
            sent.iter().map(|e| e.uid).collect::<Vec<_>>(),
            vec![1, local.uid],
            "the local mail is carried across"
        );
        assert_eq!(store.get(&local.path).unwrap(), message(99));
        assert_eq!(sent[0].subject, "Message 21");
    }

    #[test]
    fn a_sync_that_broke_off_is_picked_up_without_fetching_twice() {
        let dir = TempDir::new("sync");
        let store = MailStore::new(dir.folder());
        let mut server = FakeServer::default().with_folder("INBOX", &[], &[1, 2, 3, 4, 5]);
        // Batches of 2: the second body fetch (UIDs 3 and 4) fails.
        server.fail_body_fetch = Some(2);
        assert!(run(&mut server, &store).is_err());
        assert_eq!(server.fetched_uids("INBOX"), vec![1, 2]);
        let report = run(&mut server, &store).unwrap();
        assert_eq!(report.fetched(), 3);
        assert_eq!(server.fetched_uids("INBOX"), vec![1, 2, 3, 4, 5]);
        assert_eq!(
            index(&store, "inbox")
                .iter()
                .map(|e| e.uid)
                .collect::<Vec<_>>(),
            vec![1, 2, 3, 4, 5]
        );
    }

    #[test]
    fn a_message_written_before_a_crash_is_read_back_not_fetched() {
        let dir = TempDir::new("sync");
        let store = MailStore::new(dir.folder());
        // UIDs 1 and 2 were written, but the index and state never were.
        store
            .put(&message_key("inbox", 2026, 9, 1), &message(1))
            .unwrap();
        store
            .put(&message_key("inbox", 2026, 9, 2), &message(2))
            .unwrap();
        // A file cut short is fetched again: its size is not the server's.
        store
            .put(&message_key("inbox", 2026, 9, 3), b"From: a")
            .unwrap();
        let mut server = FakeServer::default().with_folder("INBOX", &[], &[1, 2, 3]);
        let report = run(&mut server, &store).unwrap();
        assert_eq!(report.reused(), 2);
        assert_eq!(server.fetched_uids("INBOX"), vec![3]);
        assert_eq!(
            store.get(&message_key("inbox", 2026, 9, 3)).unwrap(),
            message(3)
        );
        let inbox = index(&store, "inbox");
        assert_eq!(inbox.len(), 3);
        assert_eq!(inbox[1].subject, "Message 2");
    }

    #[test]
    fn a_message_gone_before_its_body_came_is_skipped() {
        let dir = TempDir::new("sync");
        let store = MailStore::new(dir.folder());
        let mut server = FakeServer::default().with_folder("INBOX", &[], &[1, 2, 3]);
        server.vanished = vec![2];
        run(&mut server, &store).unwrap();
        assert_eq!(
            index(&store, "inbox")
                .iter()
                .map(|e| e.uid)
                .collect::<Vec<_>>(),
            vec![1, 3]
        );
        assert_eq!(state(&store, "inbox").last_uid, 3);
    }

    #[test]
    fn a_stopped_sync_keeps_what_it_wrote() {
        let dir = TempDir::new("sync");
        let store = MailStore::new(dir.folder());
        let mut server = FakeServer::default().with_folder("INBOX", &[], &[1, 2, 3, 4, 5]);
        let mut seen = Vec::new();
        let stopped = sync_account(&mut server, &store, &options(), &mut |p| {
            let go_on = !matches!(p, Progress::Messages { done: 2, .. });
            seen.push(p);
            go_on
        });
        assert_eq!(stopped, Err(SyncError::Stopped));
        assert!(seen.contains(&Progress::Folder {
            index: 0,
            count: 1,
            display: String::from("Inbox")
        }));
        assert_eq!(index(&store, "inbox").len(), 2);
        assert_eq!(state(&store, "inbox").last_uid, 2);
        let report = run(&mut server, &store).unwrap();
        assert_eq!(report.fetched(), 3);
    }

    #[test]
    fn progress_counts_the_folders_new_messages() {
        let dir = TempDir::new("sync");
        let store = MailStore::new(dir.folder());
        let mut server = FakeServer::default().with_folder("INBOX", &[], &[1, 2, 3]);
        let mut seen = Vec::new();
        sync_account(&mut server, &store, &options(), &mut |p| {
            seen.push(p);
            true
        })
        .unwrap();
        let counts: Vec<(u64, u64)> = seen
            .iter()
            .filter_map(|p| match p {
                Progress::Messages { done, total, .. } => Some((*done, *total)),
                _ => None,
            })
            .collect();
        assert_eq!(counts.last(), Some(&(3, 3)));
        assert!(counts.windows(2).all(|w| w[0].0 <= w[1].0), "{counts:?}");
    }

    #[test]
    fn an_empty_folder_is_still_a_synced_folder() {
        let dir = TempDir::new("sync");
        let store = MailStore::new(dir.folder());
        let mut server = FakeServer::default()
            .with_folder("INBOX", &[], &[])
            .with_folder("Drafts", &["\\Drafts"], &[]);
        run(&mut server, &store).unwrap();
        assert_eq!(server.searches, 0);
        assert_eq!(
            store.folders(),
            vec![String::from("drafts"), String::from("inbox")]
        );
        assert_eq!(state(&store, "inbox").last_uid, 0);
        assert_eq!(index(&store, "inbox").len(), 0);
    }

    #[test]
    fn a_folder_azmail_made_locally_is_adopted_by_the_first_sync_not_moved_aside() {
        // A draft saved before the server's Drafts folder was ever synced: the folder's state
        // says UIDVALIDITY 0 ("local only"). The first sync keeps its files and index and
        // fetches the server's messages from the start.
        let sel = Selected {
            uidvalidity: 9,
            uid_next: Some(4),
            exists: 3,
        };
        let local = FolderState::create("", "Drafts", 0);
        assert_eq!(
            plan_folder(Some(&local), &sel),
            FolderPlan {
                renumbered: None,
                last_uid: 0,
                nothing_new: false
            }
        );
        let empty = Selected {
            exists: 0,
            ..sel
        };
        assert_eq!(
            plan_folder(Some(&local), &empty),
            FolderPlan {
                renumbered: None,
                last_uid: 0,
                nothing_new: true
            }
        );
    }

    #[test]
    fn the_plan_follows_the_state_and_select() {
        let sel = |uidvalidity, uid_next, exists| Selected {
            uidvalidity,
            uid_next,
            exists,
        };
        let mut s = FolderState::create("INBOX", "Inbox", 5);
        s.last_uid = 10;
        assert_eq!(
            plan_folder(None, &sel(5, Some(3), 2)),
            FolderPlan {
                renumbered: None,
                last_uid: 0,
                nothing_new: false
            }
        );
        assert_eq!(
            plan_folder(Some(&s), &sel(5, Some(11), 7)),
            FolderPlan {
                renumbered: None,
                last_uid: 10,
                nothing_new: true
            }
        );
        assert_eq!(
            plan_folder(Some(&s), &sel(5, Some(12), 8)),
            FolderPlan {
                renumbered: None,
                last_uid: 10,
                nothing_new: false
            }
        );
        assert_eq!(
            plan_folder(Some(&s), &sel(5, None, 8)),
            FolderPlan {
                renumbered: None,
                last_uid: 10,
                nothing_new: false
            }
        );
        assert_eq!(
            plan_folder(Some(&s), &sel(6, Some(4), 3)),
            FolderPlan {
                renumbered: Some(5),
                last_uid: 0,
                nothing_new: false
            }
        );
        assert_eq!(
            plan_folder(Some(&s), &sel(5, Some(40), 0)),
            FolderPlan {
                renumbered: None,
                last_uid: 10,
                nothing_new: true
            }
        );
    }

    #[test]
    fn only_uids_above_the_last_are_new() {
        assert_eq!(new_uids(&[9, 3, 12, 11, 12], 10), vec![11, 12]);
        // `11:*` on a folder whose newest UID is 10 answers 10.
        assert_eq!(new_uids(&[10], 10), Vec::<u32>::new());
        assert_eq!(new_uids(&[], 0), Vec::<u32>::new());
    }

    #[test]
    fn uid_sets_are_compressed_runs() {
        assert_eq!(uid_set(&[1, 2, 3, 7, 9, 10]), "1:3,7,9:10");
        assert_eq!(uid_set(&[5]), "5");
        assert_eq!(uid_set(&[]), "");
    }

    #[test]
    fn batches_are_bounded_by_count_and_bytes() {
        let meta = |uid, size| MessageMeta {
            uid,
            size: Some(size),
            flags: Vec::new(),
            internal_date: None,
        };
        let metas = [
            meta(1, 10),
            meta(2, 10),
            meta(3, 10),
            meta(4, 100),
            meta(5, 10),
        ];
        let all = [true; 5];
        assert_eq!(batches(&metas, &all, 2, 1000), vec![0..2, 2..4, 4..5]);
        assert_eq!(batches(&metas, &all, 10, 25), vec![0..2, 2..3, 3..4, 4..5]);
        // Messages read back from disk do not count against the bytes.
        let reused = [true, false, false, true, true];
        assert_eq!(batches(&metas, &reused, 10, 120), vec![0..5]);
        assert_eq!(
            batches(&[], &[], 2, 10),
            Vec::<std::ops::Range<usize>>::new()
        );
    }

    #[test]
    fn checkpoints_come_every_200_messages_or_every_tenth_of_the_index() {
        assert!(!checkpoint_due(199, 0));
        assert!(checkpoint_due(200, 0));
        assert!(checkpoint_due(200, 2000));
        assert!(!checkpoint_due(200, 50_000));
        assert!(checkpoint_due(5000, 50_000));
    }
}
