//! The mail the IMAP and SMTP servers serve, behind [`MailStore`]: mailboxes by their path in
//! the store (`Inbox`, `Work/Projects`), messages by their name in a mailbox, the three marks
//! every device shares (read, flagged, answered) by the message's id. The protocol servers
//! know nothing else about where mail lives.
//!
//! [`DriveMailStore`] is the Azlin drive's mailbox exactly as AzMail keeps it (`AZLIN_MAIL.md`,
//! through azlin-mail-core's `azlin` module): `mail/<Folder>/<stamp>-<hash>.eml`, the markers
//! `mail/.state/<id>/seen|flagged|answered`, the folders and their roles by AzMail's folder
//! rules (a missing well-known folder is listed all the same and made by its first message).
//! An encrypted store (AZL1 objects and an encrypted index) is another implementation of the
//! same trait later; the servers do not change.

use std::{
    collections::{BTreeSet, HashMap, HashSet},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use azmail_core::{
    azlin,
    folders::{self, Role},
};
use azul_storage::{ops, time::now_unix, ByteRange, Drive, DriveError};

/// A mailbox: its path in the store (`/` between levels, UTF-8) and what it is for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MailboxInfo {
    pub path: String,
    pub role: Role,
}

/// A message of a mailbox.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredMessage {
    /// What its marks are filed under (the name without `.eml`).
    pub id: String,
    /// Its name in the mailbox (`20261008T091500Z-3f2a9c1e5b7d4a60.eml`).
    pub name: String,
    /// Bytes.
    pub size: u64,
    /// When it arrived, in seconds since 1970 (IMAP's INTERNALDATE).
    pub arrived: u64,
}

/// The marks every device shares: read, flagged, answered, marked deleted (not expunged yet),
/// and the labels (IMAP's keywords, AzMail's categories).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Marks {
    pub seen: bool,
    pub flagged: bool,
    pub answered: bool,
    pub deleted: bool,
    pub labels: BTreeSet<String>,
}

/// One of the yes / no [`Marks`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    Seen,
    Flagged,
    Answered,
    Deleted,
}

impl Mark {
    /// The marker's name in the drive (`seen`, `flagged`, `answered`, `deleted`).
    #[must_use]
    pub fn marker(self) -> &'static str {
        match self {
            Mark::Seen => azlin::SEEN,
            Mark::Flagged => azlin::FLAGGED,
            Mark::Answered => azlin::ANSWERED,
            Mark::Deleted => azlin::DELETED,
        }
    }
}

/// Why a store call failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StoreError {
    /// No such mailbox or message.
    NotFound(String),
    /// A name the store cannot take, or a change it does not allow.
    Invalid(String),
    /// Something has this name already.
    Exists(String),
    /// The drive could not help (no connection, a refusal).
    Failed(String),
}

impl std::fmt::Display for StoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            StoreError::NotFound(what) => write!(f, "{what} does not exist"),
            StoreError::Invalid(why) | StoreError::Failed(why) => write!(f, "{why}"),
            StoreError::Exists(what) => write!(f, "{what} exists already"),
        }
    }
}

fn drive_error(e: DriveError) -> StoreError {
    match e {
        DriveError::NotFound { key } => StoreError::NotFound(key),
        DriveError::InvalidKey { key, reason } => {
            StoreError::Invalid(format!("\"{key}\" is not a valid name: {reason}"))
        }
        other => StoreError::Failed(other.to_string()),
    }
}

/// The mail the servers serve. Every call blocks (the drive is a bucket on the network).
pub trait MailStore: Send + Sync {
    /// Every mailbox, the well-known ones included.
    ///
    /// # Errors
    ///
    /// The store's.
    fn mailboxes(&self) -> Result<Vec<MailboxInfo>, StoreError>;

    /// The messages of the mailbox `path`, by name (that is arrival order for the drive's
    /// names); a well-known mailbox that holds nothing yet is empty.
    ///
    /// # Errors
    ///
    /// The store's.
    fn messages(&self, path: &str) -> Result<Vec<StoredMessage>, StoreError>;

    /// Whether the mailbox `path` holds a message called `name` (the copies of one message keep
    /// its name: COPY and MOVE do not rename it).
    ///
    /// # Errors
    ///
    /// The store's.
    fn holds(&self, path: &str, name: &str) -> Result<bool, StoreError>;

    /// Every message's marks, by id (a message without any is not there).
    ///
    /// # Errors
    ///
    /// The store's.
    fn marks(&self) -> Result<HashMap<String, Marks>, StoreError>;

    /// The message `name` of the mailbox `path`, whole.
    ///
    /// # Errors
    ///
    /// Not found, or the store's.
    fn read(&self, path: &str, name: &str) -> Result<Vec<u8>, StoreError>;

    /// Its first `max` bytes at most (a header fetch of a big message).
    ///
    /// # Errors
    ///
    /// Not found, or the store's.
    fn read_head(&self, path: &str, name: &str, max: u64) -> Result<Vec<u8>, StoreError> {
        let mut bytes = self.read(path, name)?;
        bytes.truncate(usize::try_from(max).unwrap_or(usize::MAX));
        Ok(bytes)
    }

    /// Sets (`on`) or clears the mark of the message `id`.
    ///
    /// # Errors
    ///
    /// The store's.
    fn set_mark(&self, id: &str, mark: Mark, on: bool) -> Result<(), StoreError>;

    /// Sets (`on`) or clears the label `label` of the message `id`.
    ///
    /// # Errors
    ///
    /// The store's.
    fn set_label(&self, id: &str, label: &str, on: bool) -> Result<(), StoreError>;

    /// Files `bytes` in the mailbox `path` as having arrived at `arrived`, with `marks`.
    ///
    /// # Errors
    ///
    /// A mailbox path the store cannot take, or the store's.
    fn append(
        &self,
        path: &str,
        bytes: &[u8],
        arrived: u64,
        marks: Marks,
    ) -> Result<StoredMessage, StoreError>;

    /// Copies the message `name` of `from` into `to` (same name and id: the marks are
    /// shared, as AzMail's moves keep them).
    ///
    /// # Errors
    ///
    /// Not found, a mailbox path the store cannot take, or the store's.
    fn copy(&self, from: &str, name: &str, to: &str) -> Result<(), StoreError>;

    /// Moves the message `name` of `from` into `to`; its marks stay.
    ///
    /// # Errors
    ///
    /// As [`MailStore::copy`].
    fn move_to(&self, from: &str, name: &str, to: &str) -> Result<(), StoreError>;

    /// Removes the messages `names` of the mailbox `path` for good, and the marks of every one
    /// that no other mailbox holds.
    ///
    /// # Errors
    ///
    /// The store's.
    fn expunge(&self, path: &str, names: &[String]) -> Result<(), StoreError>;

    /// Makes the (empty) mailbox `path`.
    ///
    /// # Errors
    ///
    /// A path the store cannot take, one that exists, or the store's.
    fn create_mailbox(&self, path: &str) -> Result<(), StoreError>;

    /// Removes the mailbox `path` with its messages (not the inbox, not one with mailboxes
    /// under it).
    ///
    /// # Errors
    ///
    /// As said, or the store's.
    fn delete_mailbox(&self, path: &str) -> Result<(), StoreError>;

    /// Renames the mailbox `from` (with what is under it) to `to` (not the inbox).
    ///
    /// # Errors
    ///
    /// As said, or the store's.
    fn rename_mailbox(&self, from: &str, to: &str) -> Result<(), StoreError>;
}

/// Mailbox paths nest at most this deep.
pub const MAX_DEPTH: usize = 16;
/// A mailbox path is at most this many bytes.
pub const MAX_PATH_BYTES: usize = 255;

/// Whether `path` can be a mailbox: levels separated by `/`, each a name a file system and an
/// object key take as it is (AzMail's `safe_segment` leaves it unchanged: no `\ : * ? " < > |`,
/// no control character, no surrounding blanks, no leading `.`), at most [`MAX_DEPTH`] deep.
///
/// # Errors
///
/// [`StoreError::Invalid`] saying why.
pub fn check_mailbox_path(path: &str) -> Result<(), StoreError> {
    let invalid = |why: &str| -> Result<(), StoreError> {
        Err(StoreError::Invalid(format!(
            "\"{path}\" cannot be a mailbox: {why}"
        )))
    };
    if path.is_empty() {
        return invalid("it is empty");
    }
    if path.len() > MAX_PATH_BYTES {
        return invalid("it is too long");
    }
    let levels: Vec<&str> = path.split('/').collect();
    if levels.len() > MAX_DEPTH {
        return invalid("it is nested too deep");
    }
    for level in levels {
        if level.is_empty() {
            return invalid("it has an empty level");
        }
        if level == "." || level == ".." || level.starts_with('.') {
            return invalid("a level starts with a dot");
        }
        if folders::safe_segment(level) != level {
            return invalid("it has a character a folder name cannot have");
        }
    }
    Ok(())
}

/// How long a listing of the mailboxes is reused (a mail program asks for every mailbox's
/// STATUS in a row).
const MAILBOX_CACHE: Duration = Duration::from_secs(5);

/// How often a folder listing looks for incoming mail ([`DriveMailStore::with_incoming`]).
pub const INCOMING_EVERY: Duration = Duration::from_secs(2);

/// Files the drive's incoming mail into its folders (an encrypted drive's AZD1 drops,
/// [`drops_incoming`]); how many messages it filed.
pub type Incoming = Arc<dyn Fn() -> Result<u64, StoreError> + Send + Sync>;

/// The incoming mail of an encrypted drive opened with azlin-mail-core's
/// `mail_drive::wrap_auto` - AzMail's own path: the AZD1 drops the mail Worker leaves in the
/// bucket, filed into the same open drive's folders (`mail_drive::receive_drops_into`). Nothing
/// for a plain drive or one whose key this computer does not keep.
#[cfg(feature = "encryption")]
#[must_use]
pub fn drops_incoming(
    auto: Arc<azul_storage::encrypted::AutoEncrypted>,
    keyring: Arc<dyn azul_storage::keyring::KeyringStore>,
) -> Incoming {
    let said = Mutex::new(None);
    Arc::new(move || {
        let filed = azmail_core::mail_drive::receive_drops_into(&auto, keyring.as_ref())
            .map_err(drive_error)?;
        // Mail that waits for a drop key this computer's key does not open is no error of the drive: the
        // listing goes on, and the wait is said once while it lasts (X-DELTA-KEYS4-1).
        let mut said = said
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(wait) = to_say_now(&mut said, filed.waiting) {
            eprintln!("[azul-bridge] {wait}");
        }
        Ok(filed.delivered)
    })
}

/// The wait of the drive's incoming mail ([`azmail_core::mail_drive::DropsWait`]) that is to be said now: the
/// first time it is seen, and again when it changed - never at every listing while it lasts - and `None`
/// when it is over (what is said next, when it comes back, is new).
#[cfg(feature = "encryption")]
fn to_say_now(
    last: &mut Option<azmail_core::mail_drive::DropsWait>,
    now: Option<azmail_core::mail_drive::DropsWait>,
) -> Option<azmail_core::mail_drive::DropsWait> {
    if *last == now {
        return None;
    }
    *last = now;
    now
}

/// The Azlin drive's mailbox (`AZLIN_MAIL.md`) as a [`MailStore`].
pub struct DriveMailStore {
    drive: Arc<dyn Drive>,
    mailboxes: Mutex<Option<(Instant, Vec<MailboxInfo>)>>,
    /// Run before a folder is listed ([`DriveMailStore::with_incoming`]).
    incoming: Option<Incoming>,
    /// When it last ran; held while it runs (the other listings go on with what is there).
    incoming_at: Mutex<Option<Instant>>,
}

impl std::fmt::Debug for DriveMailStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DriveMailStore").finish_non_exhaustive()
    }
}

impl DriveMailStore {
    #[must_use]
    pub fn new(drive: Arc<dyn Drive>) -> DriveMailStore {
        DriveMailStore {
            drive,
            mailboxes: Mutex::new(None),
            incoming: None,
            incoming_at: Mutex::new(None),
        }
    }

    /// Runs `incoming` before a folder is listed - at most every [`INCOMING_EVERY`], one at a
    /// time - so a mail program sees new mail the drive keeps outside its folders (an encrypted
    /// drive's drops) as AzMail's Send / Receive does.
    #[must_use]
    pub fn with_incoming(mut self, incoming: Incoming) -> DriveMailStore {
        self.incoming = Some(incoming);
        self
    }

    /// The incoming mail into the folders, when it is due. A failure is said; the listing goes on
    /// with what is there.
    fn receive(&self) {
        let Some(incoming) = &self.incoming else {
            return;
        };
        let mut at = match self.incoming_at.try_lock() {
            Ok(at) => at,
            Err(std::sync::TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
            // Another listing is filing it now.
            Err(std::sync::TryLockError::WouldBlock) => return,
        };
        if at.is_some_and(|then| then.elapsed() < INCOMING_EVERY) {
            return;
        }
        match incoming() {
            Ok(0) => {}
            // A drop may bring a folder the listing of the mailboxes did not have yet.
            Ok(_) => self.forget_mailboxes(),
            Err(e) => eprintln!("[azul-bridge] incoming mail: {e}"),
        }
        *at = Some(Instant::now());
    }

    /// The drive under it.
    #[must_use]
    pub fn drive(&self) -> &Arc<dyn Drive> {
        &self.drive
    }

    fn forget_mailboxes(&self) {
        *self
            .mailboxes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
    }

    /// The folders the drive really has (no well-known one added), by path.
    fn folder_paths(&self) -> Result<Vec<String>, StoreError> {
        Ok(azlin::list_mailbox(&*self.drive)
            .map_err(drive_error)?
            .into_iter()
            .map(|folder| folder.path)
            .collect())
    }

    /// The mailbox `path` as the drive has it (exactly, else in another case).
    fn existing(&self, path: &str) -> Result<Option<String>, StoreError> {
        let paths = self.folder_paths()?;
        Ok(paths
            .iter()
            .find(|p| p.as_str() == path)
            .or_else(|| paths.iter().find(|p| p.eq_ignore_ascii_case(path)))
            .cloned())
    }

    /// The mailbox `path` as the drive has it, spelt exactly: what a DELETE or a RENAME names.
    /// IMAP's mailbox names are case-sensitive (INBOX alone is not), so `work` is not `Work`:
    /// [`DriveMailStore::existing`] finds the other spelling for a lookup, never for a command that
    /// removes or moves a mailbox with its mail (X-DELTA-SYNC4-21).
    fn exactly(&self, path: &str) -> Result<Option<String>, StoreError> {
        Ok(self.folder_paths()?.into_iter().find(|p| p == path))
    }

    fn role_of(&self, path: &str) -> Result<Role, StoreError> {
        let boxes = self.mailboxes()?;
        Ok(boxes
            .iter()
            .find(|m| m.path == path)
            .or_else(|| boxes.iter().find(|m| m.path.eq_ignore_ascii_case(path)))
            .map_or(Role::Other, |m| m.role))
    }
}

impl MailStore for DriveMailStore {
    fn mailboxes(&self) -> Result<Vec<MailboxInfo>, StoreError> {
        {
            let cached = self
                .mailboxes
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some((at, boxes)) = cached.as_ref() {
                if at.elapsed() < MAILBOX_CACHE {
                    return Ok(boxes.clone());
                }
            }
        }
        let paths = self.folder_paths()?;
        let boxes: Vec<MailboxInfo> = azlin::local_folders(&paths)
            .into_iter()
            .map(|m| MailboxInfo {
                path: m.server_name,
                role: m.role,
            })
            .collect();
        *self
            .mailboxes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) =
            Some((Instant::now(), boxes.clone()));
        Ok(boxes)
    }

    fn messages(&self, path: &str) -> Result<Vec<StoredMessage>, StoreError> {
        self.receive();
        let level = ops::list_folder_all(&*self.drive, &azlin::folder_prefix(path))
            .map_err(drive_error)?;
        let mut out: Vec<StoredMessage> = level
            .objects
            .into_iter()
            .filter_map(|object| {
                let id = azlin::message_id(&object.key)?.to_string();
                let name = object.key.rsplit('/').next()?.to_string();
                let arrived = azlin::stamp_of(&id).or(object.modified).unwrap_or(0);
                Some(StoredMessage {
                    id,
                    name,
                    size: object.size,
                    arrived,
                })
            })
            .collect();
        out.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(out)
    }

    fn marks(&self) -> Result<HashMap<String, Marks>, StoreError> {
        Ok(azlin::list_states(&*self.drive)
            .map_err(drive_error)?
            .into_iter()
            .map(|(id, state)| {
                (
                    id,
                    Marks {
                        seen: state.seen,
                        flagged: state.flagged,
                        answered: state.answered,
                        deleted: state.deleted,
                        labels: state.labels,
                    },
                )
            })
            .collect())
    }

    fn holds(&self, path: &str, name: &str) -> Result<bool, StoreError> {
        match self.drive.head(&azlin::message_key(path, name)) {
            Ok(_) => Ok(true),
            Err(DriveError::NotFound { .. }) => Ok(false),
            Err(e) => Err(drive_error(e)),
        }
    }

    fn read(&self, path: &str, name: &str) -> Result<Vec<u8>, StoreError> {
        self.drive
            .get(&azlin::message_key(path, name))
            .map_err(drive_error)
    }

    fn read_head(&self, path: &str, name: &str, max: u64) -> Result<Vec<u8>, StoreError> {
        if max == 0 {
            return Ok(Vec::new());
        }
        match self
            .drive
            .get_range(&azlin::message_key(path, name), ByteRange::new(0, Some(max - 1)))
        {
            Ok(bytes) => Ok(bytes),
            // An empty message has no first byte.
            Err(DriveError::InvalidRange { .. }) => Ok(Vec::new()),
            Err(e) => Err(drive_error(e)),
        }
    }

    fn set_mark(&self, id: &str, mark: Mark, on: bool) -> Result<(), StoreError> {
        let key = azlin::marker_key(id, mark.marker());
        if on {
            self.drive.put(&key, &[]).map_err(drive_error)
        } else {
            self.drive.delete(&key).map_err(drive_error)
        }
    }

    fn set_label(&self, id: &str, label: &str, on: bool) -> Result<(), StoreError> {
        if label.is_empty() {
            return Err(StoreError::Invalid(format!("\"{label}\" cannot be a label")));
        }
        let key = azlin::label_marker_key(id, label);
        if on {
            self.drive.put(&key, &[]).map_err(drive_error)
        } else {
            self.drive.delete(&key).map_err(drive_error)
        }
    }

    fn append(
        &self,
        path: &str,
        bytes: &[u8],
        arrived: u64,
        marks: Marks,
    ) -> Result<StoredMessage, StoreError> {
        check_mailbox_path(path)?;
        let name = azlin::object_name(bytes, arrived);
        self.drive
            .put(&azlin::message_key(path, &name), bytes)
            .map_err(drive_error)?;
        let id = name
            .strip_suffix(azlin::EML)
            .unwrap_or(name.as_str())
            .to_string();
        for (mark, on) in [
            (Mark::Seen, marks.seen),
            (Mark::Flagged, marks.flagged),
            (Mark::Answered, marks.answered),
            (Mark::Deleted, marks.deleted),
        ] {
            if on {
                self.set_mark(&id, mark, true)?;
            }
        }
        for label in &marks.labels {
            self.set_label(&id, label, true)?;
        }
        // A first message makes a well-known folder real.
        self.forget_mailboxes();
        Ok(StoredMessage {
            id,
            name,
            size: bytes.len() as u64,
            arrived,
        })
    }

    fn copy(&self, from: &str, name: &str, to: &str) -> Result<(), StoreError> {
        check_mailbox_path(to)?;
        self.drive
            .copy(&azlin::message_key(from, name), &azlin::message_key(to, name))
            .map_err(drive_error)?;
        self.forget_mailboxes();
        Ok(())
    }

    fn move_to(&self, from: &str, name: &str, to: &str) -> Result<(), StoreError> {
        self.copy(from, name, to)?;
        self.drive
            .delete(&azlin::message_key(from, name))
            .map_err(drive_error)
    }

    fn expunge(&self, path: &str, names: &[String]) -> Result<(), StoreError> {
        if names.is_empty() {
            return Ok(());
        }
        let mut ids = Vec::new();
        for name in names {
            let key = azlin::message_key(path, name);
            self.drive.delete(&key).map_err(drive_error)?;
            if let Some(id) = azlin::message_id(&key) {
                ids.push(id.to_string());
            }
        }
        // The marks go with the last copy: a message another mailbox still holds keeps them -
        // all but its `deleted` marker, which would hide that copy too.
        let elsewhere: HashSet<String> = azlin::list_mailbox(&*self.drive)
            .map_err(drive_error)?
            .into_iter()
            .flat_map(|folder| folder.messages)
            .filter_map(|object| azlin::message_id(&object.key).map(str::to_string))
            .collect();
        for id in &ids {
            if elsewhere.contains(id) {
                self.set_mark(id, Mark::Deleted, false)?;
                continue;
            }
            for marker in ops::list_all(&*self.drive, &azlin::state_prefix(id)).map_err(drive_error)? {
                self.drive.delete(&marker.key).map_err(drive_error)?;
            }
        }
        Ok(())
    }

    fn create_mailbox(&self, path: &str) -> Result<(), StoreError> {
        check_mailbox_path(path)?;
        if self.existing(path)?.is_some() {
            return Err(StoreError::Exists(format!("the mailbox \"{path}\"")));
        }
        self.drive
            .create_folder(&azlin::folder_prefix(path))
            .map_err(drive_error)?;
        self.forget_mailboxes();
        Ok(())
    }

    fn delete_mailbox(&self, path: &str) -> Result<(), StoreError> {
        check_mailbox_path(path)?;
        if self.role_of(path)? == Role::Inbox {
            return Err(StoreError::Invalid(String::from("the inbox cannot be deleted")));
        }
        let Some(real) = self.exactly(path)? else {
            return Err(StoreError::NotFound(format!("the mailbox \"{path}\"")));
        };
        let below = format!("{real}/");
        if self.folder_paths()?.iter().any(|p| p.starts_with(&below)) {
            return Err(StoreError::Invalid(format!(
                "\"{path}\" has mailboxes in it: delete them first"
            )));
        }
        self.drive
            .delete_folder(&azlin::folder_prefix(&real))
            .map_err(drive_error)?;
        self.forget_mailboxes();
        Ok(())
    }

    fn rename_mailbox(&self, from: &str, to: &str) -> Result<(), StoreError> {
        check_mailbox_path(from)?;
        check_mailbox_path(to)?;
        if self.role_of(from)? == Role::Inbox {
            return Err(StoreError::Invalid(String::from("the inbox cannot be renamed")));
        }
        let Some(real) = self.exactly(from)? else {
            return Err(StoreError::NotFound(format!("the mailbox \"{from}\"")));
        };
        if self.existing(to)?.is_some() {
            return Err(StoreError::Exists(format!("the mailbox \"{to}\"")));
        }
        self.drive
            .rename(&azlin::folder_prefix(&real), &azlin::folder_prefix(to))
            .map_err(drive_error)?;
        self.forget_mailboxes();
        Ok(())
    }
}

/// Now, in seconds since 1970 (what a message filed without a date arrived at).
#[must_use]
pub fn now() -> u64 {
    now_unix()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::memory::MemoryDrive;

    /// 2026-10-01T08:30:00Z
    const OCT_1: u64 = 1_790_843_400;

    fn mail(subject: &str) -> Vec<u8> {
        format!("From: ada@example.org\r\nSubject: {subject}\r\n\r\nHello.\r\n").into_bytes()
    }

    fn store() -> (Arc<MemoryDrive>, DriveMailStore) {
        let drive = Arc::new(MemoryDrive::new());
        (drive.clone(), DriveMailStore::new(drive))
    }

    #[test]
    fn the_well_known_mailboxes_are_there_before_any_mail_and_junk_is_spam() {
        let (drive, store) = store();
        drive.put("mail/Junk/x.eml", &mail("spam")).unwrap();
        drive.put("mail/Work/Projects/y.eml", &mail("kickoff")).unwrap();
        drive.put("mail/.state/x/seen", b"").unwrap();
        let boxes = store.mailboxes().unwrap();
        let got: Vec<(&str, Role)> = boxes.iter().map(|b| (b.path.as_str(), b.role)).collect();
        assert!(got.contains(&("Inbox", Role::Inbox)), "{got:?}");
        assert!(got.contains(&("Junk", Role::Spam)), "{got:?}");
        assert!(got.contains(&("Sent", Role::Sent)), "{got:?}");
        assert!(got.contains(&("Work/Projects", Role::Other)), "{got:?}");
        assert!(!got.iter().any(|(p, _)| p.starts_with('.')), "{got:?}");
        assert_eq!(got.iter().filter(|(_, r)| *r == Role::Spam).count(), 1, "{got:?}");
    }

    #[test]
    fn appended_mail_gets_azlin_names_and_markers_and_lists_in_arrival_order() {
        let (drive, store) = store();
        let first = store
            .append("Inbox", &mail("one"), OCT_1, Marks { seen: true, ..Marks::default() })
            .unwrap();
        let second = store.append("Inbox", &mail("two"), OCT_1 + 60, Marks::default()).unwrap();
        assert_eq!(first.name, azlin::object_name(&mail("one"), OCT_1));
        assert!(first.name.starts_with("20261001T083000Z-") && first.name.ends_with(".eml"));
        assert_eq!(format!("{}.eml", first.id), first.name);
        assert!(drive.keys().contains(&format!("mail/.state/{}/seen", first.id)));
        let listed = store.messages("Inbox").unwrap();
        assert_eq!(listed, vec![first.clone(), second.clone()]);
        assert_eq!(listed[0].arrived, OCT_1);
        let marks = store.marks().unwrap();
        assert!(marks[&first.id].seen);
        assert!(!marks.contains_key(&second.id));
        assert_eq!(store.read("Inbox", &first.name).unwrap(), mail("one"));
        assert_eq!(store.read_head("Inbox", &first.name, 4).unwrap(), b"From");
        assert!(matches!(store.read("Inbox", "nope.eml"), Err(StoreError::NotFound(_))));
    }

    #[test]
    fn a_hand_placed_file_is_a_message_dated_by_the_drive() {
        let (drive, store) = store();
        drive.set_now(OCT_1);
        drive.put("mail/Inbox/invoice.EML", &mail("invoice")).unwrap();
        drive.put("mail/Inbox/notes.txt", b"not mail").unwrap();
        let listed = store.messages("Inbox").unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!((listed[0].id.as_str(), listed[0].name.as_str()), ("invoice", "invoice.EML"));
        assert_eq!(listed[0].arrived, OCT_1);
    }

    #[test]
    fn marks_are_set_and_cleared_as_empty_marker_objects() {
        let (drive, store) = store();
        store.set_mark("m1", Mark::Flagged, true).unwrap();
        store.set_mark("m1", Mark::Answered, true).unwrap();
        assert_eq!(
            store.marks().unwrap()["m1"],
            Marks { seen: false, flagged: true, answered: true, ..Marks::default() }
        );
        store.set_mark("m1", Mark::Flagged, false).unwrap();
        assert_eq!(drive.keys(), vec!["mail/.state/m1/answered"]);
    }

    /// RED on the code before: `DELETE work` found `Work` in another case and deleted the mailbox
    /// with all its mail (and RENAME moved it).
    #[test]
    fn x_delta_sync4_21_a_mailbox_is_deleted_or_renamed_by_its_exact_name_only() {
        let (drive, store) = store();
        let kept = store
            .append("Work", &mail("kept"), OCT_1, Marks::default())
            .unwrap();
        assert!(matches!(
            store.delete_mailbox("work"),
            Err(StoreError::NotFound(_))
        ));
        assert!(matches!(
            store.rename_mailbox("work", "Play"),
            Err(StoreError::NotFound(_))
        ));
        assert_eq!(
            store.messages("Work").unwrap().len(),
            1,
            "the mail is still there"
        );
        assert!(
            drive.keys().iter().any(|k| k.contains(&kept.name)),
            "{:?}",
            drive.keys()
        );
        store.delete_mailbox("Work").unwrap();
        assert!(
            !drive.keys().iter().any(|k| k.starts_with("mail/Work/")),
            "{:?}",
            drive.keys()
        );
    }

    #[test]
    fn a_move_keeps_the_name_and_the_marks_and_expunging_the_last_copy_drops_them() {
        let (drive, store) = store();
        let m = store
            .append("Inbox", &mail("move me"), OCT_1, Marks { seen: true, ..Marks::default() })
            .unwrap();
        store.copy("Inbox", &m.name, "Archive").unwrap();
        store.move_to("Inbox", &m.name, "Trash").unwrap();
        assert!(store.messages("Inbox").unwrap().is_empty());
        assert_eq!(store.messages("Trash").unwrap()[0].name, m.name);
        assert_eq!(store.messages("Archive").unwrap()[0].name, m.name);
        store.expunge("Trash", std::slice::from_ref(&m.name)).unwrap();
        assert!(store.marks().unwrap()[&m.id].seen, "Archive still holds it");
        store.expunge("Archive", std::slice::from_ref(&m.name)).unwrap();
        assert!(store.marks().unwrap().is_empty());
        assert!(drive.keys().iter().all(|k| !k.contains(&m.id)), "{:?}", drive.keys());
    }

    #[test]
    fn labels_and_the_deleted_mark_are_markers_and_a_kept_copy_loses_only_deleted() {
        let (drive, store) = store();
        let mut marks = Marks {
            deleted: true,
            ..Marks::default()
        };
        marks.labels.insert(String::from("$Forwarded"));
        let m = store.append("Inbox", &mail("labelled"), OCT_1, marks).unwrap();
        assert!(drive.keys().contains(&format!("mail/.state/{}/label/%24Forwarded", m.id)));
        assert!(drive.keys().contains(&format!("mail/.state/{}/deleted", m.id)));
        let all = store.marks().unwrap();
        let read = &all[&m.id];
        assert!(read.deleted && read.labels.contains("$Forwarded"), "{read:?}");
        store.set_label(&m.id, "Work", true).unwrap();
        store.set_label(&m.id, "$Forwarded", false).unwrap();
        assert_eq!(
            store.marks().unwrap()[&m.id].labels.iter().collect::<Vec<_>>(),
            vec!["Work"]
        );
        // A copy elsewhere keeps the labels but not the deleted mark of the expunged one.
        store.copy("Inbox", &m.name, "Archive").unwrap();
        store.expunge("Inbox", std::slice::from_ref(&m.name)).unwrap();
        let all = store.marks().unwrap();
        let kept = &all[&m.id];
        assert!(!kept.deleted && kept.labels.contains("Work"), "{kept:?}");
        assert!(matches!(store.set_label(&m.id, "", true), Err(StoreError::Invalid(_))));
    }

    #[test]
    fn mailboxes_are_made_renamed_and_deleted_but_never_the_inbox() {
        let (_drive, store) = store();
        store.create_mailbox("Receipts").unwrap();
        assert!(matches!(store.create_mailbox("Receipts"), Err(StoreError::Exists(_))));
        assert!(store.mailboxes().unwrap().iter().any(|m| m.path == "Receipts"));
        store.append("Receipts", &mail("r"), OCT_1, Marks::default()).unwrap();
        store.rename_mailbox("Receipts", "Old/Receipts").unwrap();
        assert_eq!(store.messages("Old/Receipts").unwrap().len(), 1);
        assert!(matches!(store.delete_mailbox("Old"), Err(StoreError::Invalid(_))));
        store.delete_mailbox("Old/Receipts").unwrap();
        assert!(store.messages("Old/Receipts").unwrap().is_empty());
        assert!(matches!(store.delete_mailbox("Inbox"), Err(StoreError::Invalid(_))));
        assert!(matches!(store.delete_mailbox("INBOX"), Err(StoreError::Invalid(_))));
        assert!(matches!(store.rename_mailbox("Inbox", "X"), Err(StoreError::Invalid(_))));
        assert!(matches!(store.delete_mailbox("Nothing"), Err(StoreError::NotFound(_))));
    }

    #[test]
    fn a_mailbox_path_cannot_climb_hide_or_carry_odd_characters() {
        for good in ["Inbox", "Work/Projects", "Entwürfe", "R&D", "[Gmail]"] {
            assert!(check_mailbox_path(good).is_ok(), "{good}");
        }
        for bad in [
            "", "..", "a/../b", ".state", "a/.hidden", "a//b", "/abs", "a/", " lead", "trail.",
            "a\\b", "a:b", "nul\0", "tab\there", "x?",
        ] {
            assert!(check_mailbox_path(bad).is_err(), "{bad:?}");
        }
        assert!(check_mailbox_path(&"a/".repeat(20)[..39]).is_err());
        assert!(check_mailbox_path(&"x".repeat(300)).is_err());
    }

    /// An encrypted drive, opened as AzMail opens it (azlin-mail-core's mail_drive): its incoming
    /// mail - AZD1 drops the mail Worker put into the bucket - is in the folder as soon as a mail
    /// program lists it, and the bucket never holds a message in the clear.
    #[cfg(feature = "encryption")]
    #[test]
    fn an_encrypted_drives_drops_are_filed_before_a_folder_is_listed() {
        use azmail_core::mail_drive;
        use azul_storage::{
            crypto::{
                device,
                drops::{self, DropFolder},
                keys::RecoveryKdf,
            },
            keyring::{KeyringStore, MemoryKeyring},
            meta::MemoryBucket,
        };
        const DRIVE: &str = "d_bridge";
        let keyring: Arc<dyn KeyringStore> = Arc::new(MemoryKeyring::new());
        let bucket = Arc::new(MemoryBucket::new());
        let cheap = RecoveryKdf::with_cost(64, 1, 1).unwrap();
        device::setup_new_drive(bucket.as_ref(), keyring.as_ref(), DRIVE, cheap).unwrap();
        let drive_key = device::load_drive_key(keyring.as_ref(), DRIVE).unwrap().unwrap();
        // What an app asks before it turns incoming mail on: the key permit's `DropKey`.
        let permit =
            device::drop_key_permit(bucket.as_ref(), keyring.as_ref(), DRIVE, &drive_key).unwrap();
        let public = drops::enable_drop(&permit, bucket.as_ref(), &drive_key, DRIVE).unwrap();
        let raw = mail("Lunch on Thursday");
        let key = drops::new_drop_key().unwrap();
        let sealed = drops::seal_drop(&public, DRIVE, &key, OCT_1, DropFolder::Inbox, &raw).unwrap();
        bucket.put(&key, &sealed).unwrap();

        let auto = mail_drive::wrap_auto(
            bucket.clone(),
            DRIVE,
            keyring.clone(),
            azul_storage::meta::RestoreSource::none("a test has no token server to ask"),
        );
        let store = DriveMailStore::new(auto.clone()).with_incoming(drops_incoming(auto, keyring));
        let inbox = store.messages("Inbox").unwrap();
        assert_eq!(inbox.len(), 1, "{inbox:?}");
        assert_eq!(inbox[0].arrived, OCT_1);
        assert_eq!(store.read("Inbox", &inbox[0].name).unwrap(), raw);
        // What a mail program files goes through the encryption too.
        store
            .append("Drafts", &mail("A draft"), OCT_1, Marks::default())
            .unwrap();
        let keys: Vec<String> = ops::list_all(bucket.as_ref(), "")
            .unwrap()
            .into_iter()
            .map(|object| object.key)
            .collect();
        assert!(
            keys.iter()
                .all(|k| !k.starts_with("mail/") && !k.starts_with(".azlin/drop/")),
            "{keys:?}"
        );
    }

    /// X-DELTA-KEYS4-1 (the bridge's side): the device whose own key change stopped between its Members step and
    /// the new drop key holds the newest key, and the drive's drop key is still sealed under the one before. The
    /// bridge's incoming mail used to answer an error at every look (`KeyRefused`, since 6011d4f59); it answers
    /// "nothing filed" now - the mail waits in the drive - and the listing of the folder goes on, as it did.
    #[cfg(feature = "encryption")]
    #[test]
    fn x_delta_keys4_1_incoming_mail_over_a_drop_key_this_key_does_not_open_files_nothing_and_the_listing_goes_on(
    ) {
        use azmail_core::mail_drive;
        use azul_storage::{
            crypto::{
                device,
                drops::{self, DropFolder, DROP_KEY_FILE},
                keys::RecoveryKdf,
                DriveKey,
            },
            keyring::{KeyringStore, MemoryKeyring},
            meta::MemoryBucket,
        };
        const DRIVE: &str = "d_bridge_window";
        let keyring: Arc<dyn KeyringStore> = Arc::new(MemoryKeyring::new());
        let bucket = Arc::new(MemoryBucket::new());
        let cheap = RecoveryKdf::with_cost(64, 1, 1).unwrap();
        device::setup_new_drive(bucket.as_ref(), keyring.as_ref(), DRIVE, cheap).unwrap();
        let k1 = device::load_drive_key(keyring.as_ref(), DRIVE)
            .unwrap()
            .unwrap();
        let permit =
            device::drop_key_permit(bucket.as_ref(), keyring.as_ref(), DRIVE, &k1).unwrap();
        let public = drops::enable_drop(&permit, bucket.as_ref(), &k1, DRIVE).unwrap();
        let key = drops::new_drop_key().unwrap();
        let raw = mail("Lunch on Thursday");
        let sealed =
            drops::seal_drop(&public, DRIVE, &key, OCT_1, DropFolder::Inbox, &raw).unwrap();
        bucket.put(&key, &sealed).unwrap();
        // The drive key is the new one; the drop key file is the one before's.
        device::store_drive_key(keyring.as_ref(), DRIVE, &DriveKey::generate().unwrap()).unwrap();
        let drop_key_file = bucket.get(DROP_KEY_FILE).unwrap();

        let auto = mail_drive::wrap_auto(
            bucket.clone(),
            DRIVE,
            keyring.clone(),
            azul_storage::meta::RestoreSource::none("a test has no token server to ask"),
        );
        let incoming = drops_incoming(auto.clone(), keyring.clone());
        assert_eq!(incoming().expect("no error of the drive"), 0);
        assert_eq!(incoming().expect("nor at the next look"), 0);
        let store = DriveMailStore::new(auto).with_incoming(incoming);
        assert!(
            store.messages("Inbox").unwrap().is_empty(),
            "the listing goes on"
        );
        assert_eq!(
            bucket.get(DROP_KEY_FILE).unwrap(),
            drop_key_file,
            "the file is as it was"
        );
        assert_eq!(
            ops::list_all(bucket.as_ref(), ".azlin/drop/")
                .unwrap()
                .len(),
            1,
            "the mail waits in the bucket"
        );
    }

    /// X-DELTA-KEYS4-1: the wait is said when it is first seen and when it changes - not at every listing, which
    /// asks every two seconds - and what comes back after it was over is new.
    #[cfg(feature = "encryption")]
    #[test]
    fn x_delta_keys4_1_a_wait_of_the_drops_is_said_once_while_it_lasts() {
        use azmail_core::mail_drive::DropsWait::{Damaged, KeyChangeUnfinished, OtherKey};
        let mut last = None;
        let said: Vec<_> = [
            None,
            Some(OtherKey),
            Some(OtherKey),
            Some(KeyChangeUnfinished),
            Some(Damaged),
            None,
            Some(OtherKey),
        ]
        .into_iter()
        .map(|now| to_say_now(&mut last, now))
        .collect();
        assert_eq!(
            said,
            [
                None,
                Some(OtherKey),
                None,
                Some(KeyChangeUnfinished),
                Some(Damaged),
                None,
                Some(OtherKey)
            ]
        );
    }
}
