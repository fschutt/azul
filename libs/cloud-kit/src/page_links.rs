//! Links to files of an encrypted drive that anybody opens in a browser: made, listed and ended by the owner.
//!
//! A link is a share of azlin-storage ([`azul_storage::sharing`]): the bucket hands out sealed bytes to signed
//! addresses, and the page behind the link ([`azlin_linkkit::page`]) opens them in the browser with the key behind
//! the `#`. The storage and the host of the page never get the key.
//!
//! | what | who keeps it |
//! |---|---|
//! | the password | the key: without it the link opens nothing. Whoever has the whole link can guess, at the cost of Argon2id |
//! | the end | the bucket: the addresses are signed for at most seven days, and end with the key that signed them. For a link that lasts longer the token server, which signs addresses of a quarter of an hour ([`Signs::Server`]) |
//! | the device | a link of the token server ends when the device that made it is removed from the drive |
//! | "Stop" | the bucket. First the list of the files goes ([`close`]): nobody opens the link any more. Whoever opened it before may have kept the list, and with it the addresses of all its files: these work until their end, or until the key that signed them is taken back ([`MyLink::signer`]). A node of Azlin hears of that within half a minute, one that is cut off later |
//!
//! Beside each link lies a record of the owner, sealed with the drive's key ([`azul_storage::share_records`]):
//! "My links" is made of these, on every device of the drive.

use azlin_linkkit::page::{NewKeys, PageLink};
use azul_crypto::rng::OsRng;
use azul_storage::{
    crypto::{KeyId, ShareKey, Zeroizing},
    encrypted::EncryptedDrive,
    share_records,
    sharing::{close_share, list_shares, revoke_all_shares, revoke_share, share_with, Presigner},
    time::now_unix,
    transport::CallLimits,
    Drive, DriveError, HttpCall, ListRequest, Method, Transport,
};
use serde::{Deserialize, Serialize};

pub use crate::token::LinkTicket;

pub use azlin_linkkit::page::PASSWORD_MIN;
pub use azul_storage::sharing::MAX_PRESIGNED_SECS;

/// The most files a link opens: its list is read whole by a browser, and may be a phone's.
pub const FILES_MAX: usize = 10_000;
/// The most bytes of that list, some below what the page takes ([`fits`]).
const LIST_MAX: usize = 14 << 20;
/// What a file takes in the list besides its name: its address, its key, its sums.
const LINE: usize = 1000;
/// How far the clock of a device may be off: the storage answers none that is further off. For so long after its end
/// a link is still in [`mine`], and its key is left alone.
const CLOCKS_SECS: u64 = 900;
/// How long a key that was promised to a link is left alone ([`promise`]).
const PROMISE_SECS: u64 = 86_400;
/// How long a link that has ended is kept before its list is swept.
const SWEEP_SECS: u64 = 3600;
/// The same for a link with a key of its own, which works for whole days: until then somebody may still end the key
/// ([`over`]), and afterwards it has ended by itself. A key without a link may work much longer (`Kept::key_ends`).
const KEY_SWEEP_SECS: u64 = 86_400 + SWEEP_SECS;

/// Who signs the addresses of a new link.
#[derive(Clone, Copy)]
pub enum Signs<'a> {
    /// This computer, with a key of the drive: nobody is asked when the link is opened, and it lasts at most seven days.
    Storage(&'a dyn Presigner),
    /// The token server, whenever the link is opened: it lasts as long as its key. Is given the id of the sealed list.
    Server(&'a dyn Fn(&str) -> Result<LinkTicket, DriveError>),
}

/// What a new link is to be.
#[derive(Clone, Copy)]
pub struct Wish<'a> {
    /// Files, and folders that end in `/`.
    pub paths: &'a [&'a str],
    /// When it ends, in seconds since 1970: at most [`MAX_PRESIGNED_SECS`] from now, or a year when a server signs.
    pub ends: u64,
    /// The password, of at least [`PASSWORD_MIN`] characters.
    pub password: Option<&'a str>,
    /// The id of the key that signs the addresses, when the link has one of its own.
    pub signer: Option<&'a str>,
}

impl std::fmt::Debug for Wish<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Wish({} items, until {}, password: {})", self.paths.len(), self.ends, self.password.is_some())
    }
}

/// What became of the files of a link since it was made. The link opens them as they were.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Since {
    /// They are there, as far as this can be seen.
    Same,
    /// The file is another one now.
    Changed,
    /// There is nothing at this path any more: moved, renamed or deleted.
    Gone,
}

/// A link of the owner.
#[derive(Clone)]
pub struct MyLink {
    /// The id: what [`stop`] takes.
    pub id: String,
    /// The whole link. A secret.
    pub url: Zeroizing<String>,
    /// What it shares.
    pub paths: Vec<String>,
    /// How many files it opens.
    pub files: u64,
    /// Their sizes together.
    pub bytes: u64,
    /// When it was made, in seconds since 1970.
    pub made: u64,
    /// When it ends.
    pub ends: u64,
    /// Whether it needs a password.
    pub password: bool,
    /// Whether a server says where its list is ([`Signs::Server`]).
    pub served: bool,
    /// The id of the key that signed the addresses, when the link has one of its own. Taken back, it ends every
    /// address of the link.
    pub signer: Option<String>,
    /// Nobody opens the link any more, and the key that signed its addresses is still to be taken back.
    pub closing: bool,
    /// What became of the files.
    pub since: Since,
}

impl std::fmt::Debug for MyLink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "MyLink({}, {} files, {:?})", self.id, self.files, self.since)
    }
}

/// The record as it is stored.
#[derive(Serialize, Deserialize)]
struct Kept {
    v: u32,
    url: String,
    paths: Vec<String>,
    files: u64,
    bytes: u64,
    made: u64,
    ends: u64,
    password: bool,
    /// The BLAKE3 of the one file of the link, to see whether the file is still that one.
    hash: Option<[u8; 32]>,
    #[serde(default)]
    signer: Option<String>,
    #[serde(default)]
    served: bool,
    /// When the key `signer` ends by itself: in a note about a key alone ([`promise`]), which stays until then.
    #[serde(default)]
    key_ends: Option<u64>,
}

impl Kept {
    /// Whether this is no link yet, only the key of one ([`promise`]).
    fn promised(&self) -> bool {
        self.url.is_empty()
    }

    fn link(self, id: &KeyId, since: Since) -> MyLink {
        MyLink {
            id: id.to_hex(),
            url: Zeroizing::new(self.url),
            paths: self.paths,
            files: self.files,
            bytes: self.bytes,
            made: self.made,
            ends: self.ends,
            password: self.password,
            served: self.served,
            signer: self.signer,
            closing: false,
            since,
        }
    }
}

fn invalid(why: impl Into<String>) -> DriveError {
    DriveError::InvalidConfig(why.into())
}

/// Whether what is under `paths` is little enough for one link: at most [`FILES_MAX`] files, whose names and addresses
/// a browser takes. Asked before anything is done for the link: each small file is given an object of its own.
///
/// # Errors
///
/// What the drive says.
pub fn fits<D: Drive>(drive: &EncryptedDrive<D>, paths: &[&str]) -> Result<bool, DriveError> {
    let (mut files, mut bytes) = (0, 0);
    for path in paths {
        if !path.ends_with('/') {
            (files, bytes) = (files + 1, bytes + LINE + path.len());
            continue;
        }
        let mut request = ListRequest::recursive(path);
        loop {
            let page = drive.list(&request)?;
            for object in page.objects.iter().filter(|object| !object.key.ends_with('/')) {
                (files, bytes) = (files + 1, bytes + LINE + object.key.len());
            }
            if files > FILES_MAX || bytes > LIST_MAX {
                return Ok(false);
            }
            let Some(next) = page.next else { break };
            request = request.with_continuation(next);
        }
    }
    Ok(files <= FILES_MAX && bytes <= LIST_MAX)
}

fn keep<D: Drive>(drive: &EncryptedDrive<D>, id: &KeyId, kept: &Kept) -> Result<(), DriveError> {
    let record = Zeroizing::new(serde_json::to_vec(kept).map_err(|e| invalid(e.to_string()))?);
    share_records::keep(drive, id, &record)
}

/// Writes down that the key `signer` was made for a link that is not there yet. When the link never comes to be
/// (the app is killed, the network goes), [`over`] names the key a day later, so that it takes no place for ever.
/// The note stays until the key is taken back, or ends by itself at `key_ends`: a key of a year must not be forgotten.
/// Answers the id of the note: [`stop`] takes it away, once the link is there or the key is taken back.
///
/// # Errors
///
/// What the bucket says.
pub fn promise<D: Drive>(drive: &EncryptedDrive<D>, signer: &str, key_ends: u64) -> Result<String, DriveError> {
    let id = ShareKey::generate().map_err(|e| invalid(e.to_string()))?.id();
    let made = now_unix();
    let kept = Kept {
        v: 1,
        url: String::new(),
        paths: Vec::new(),
        files: 0,
        bytes: 0,
        made,
        ends: made + PROMISE_SECS,
        password: false,
        hash: None,
        signer: Some(signer.to_string()),
        served: false,
        key_ends: Some(key_ends),
    };
    keep(drive, &id, &kept)?;
    Ok(id.to_hex())
}

/// Makes a link to the page at the address `page`, and keeps the owner's record of it.
///
/// # Errors
///
/// `NotFound` for a path that is not there or a folder without files, `InvalidConfig` for an end or a password that
/// cannot be and for more files than [`fits`], `Conflict` when a file changed just now (try again), and what the bucket says. Then there is no link.
pub fn make<D: Drive>(
    drive: &EncryptedDrive<D>,
    signs: Signs<'_>,
    page: &str,
    wish: &Wish<'_>,
) -> Result<MyLink, DriveError> {
    if wish.password.is_some_and(|password| password.chars().count() < PASSWORD_MIN) {
        return Err(invalid(format!("the password of a link has at least {PASSWORD_MIN} characters")));
    }
    if !fits(drive, wish.paths)? {
        return Err(invalid(format!("a link opens at most {FILES_MAX} files")));
    }
    let keys = NewKeys::new(wish.password, &mut OsRng).map_err(|e| invalid(e.to_string()))?;
    let key = ShareKey::from_bytes(*keys.list_key);
    let ticket = match signs {
        Signs::Server(ask) => Some(ask(&key.id().to_hex())?),
        Signs::Storage(_) => None,
    };
    let signer = match (&ticket, signs) {
        (Some(ticket), _) => ticket as &dyn Presigner,
        (None, Signs::Storage(signer)) => signer,
        (None, Signs::Server(_)) => return Err(invalid("the server gave no ticket")),
    };
    let served = ticket.is_some();
    let shared = share_with(drive, key, wish.paths, None, Some(wish.ends), Some(signer))?;
    let entries = &shared.manifest.entries;
    // From here on the share is there: whatever fails, it goes again, so that no link is there that the owner
    // does not see.
    let kept = (|| {
        if entries.is_empty() {
            return Err(DriveError::NotFound { key: wish.paths.join(", ") });
        }
        let list = shared.manifest_url.as_deref().ok_or_else(|| invalid("the bucket signs no addresses"))?;
        let url = keys.link(list, served).to_text(page).map_err(|e| invalid(e.to_string()))?;
        let one = matches!(wish.paths, [path] if !path.ends_with('/'));
        let kept = Kept {
            v: 1,
            url: url.to_string(),
            paths: wish.paths.iter().map(ToString::to_string).collect(),
            files: entries.len() as u64,
            bytes: entries.iter().fold(0, |sum, entry| sum.saturating_add(entry.size)),
            made: shared.manifest.created,
            ends: wish.ends,
            password: wish.password.is_some(),
            hash: entries.first().filter(|_| one).map(|entry| entry.blake3),
            signer: wish.signer.map(ToString::to_string),
            served,
            key_ends: None,
        };
        keep(drive, &shared.id, &kept)?;
        Ok(kept)
    })();
    match kept {
        Ok(kept) => Ok(kept.link(&shared.id, Since::Same)),
        Err(why) => {
            // What failed is what the caller hears. A share that stays is one nobody has the link of, and its
            // addresses end by themselves.
            let _ = revoke_share(drive.inner(), &shared.id);
            Err(why)
        }
    }
}

/// The links of the drive that have not ended, the newest first. What is left of older ones is swept.
///
/// # Errors
///
/// What the bucket says.
pub fn mine<D: Drive>(drive: &EncryptedDrive<D>) -> Result<Vec<MyLink>, DriveError> {
    let now = now_unix();
    // The records first: a link that another device makes just now has its list before its record.
    let records = records(drive)?;
    let there = list_shares(drive.inner())?;
    let mut out = Vec::new();
    for (id, kept) in records {
        let closing = !there.contains(&id);
        let sweep = if kept.signer.is_some() { KEY_SWEEP_SECS } else { SWEEP_SECS };
        let late = now.saturating_sub(kept.ends) > sweep && kept.key_ends.is_none_or(|ends| ends + CLOCKS_SECS < now);
        if late || (closing && kept.signer.is_none()) {
            // The next look does it when this one cannot.
            let _ = revoke_share(drive.inner(), &id);
        } else if kept.ends + CLOCKS_SECS > now && !kept.promised() {
            // What cannot be looked at just now is no reason to hide a link that works.
            let since = since(drive, &kept).unwrap_or(Since::Same);
            out.push(MyLink { closing, ..kept.link(&id, since) });
        }
    }
    out.sort_by(|a, b| (b.made, &b.id).cmp(&(a.made, &a.id)));
    Ok(out)
}

/// The keys that no link needs any more and that may still work, each with the id for [`stop`]: those of links that
/// have ended, and those that were promised to a link that never came to be ([`promise`]). A key works for whole days,
/// and a drive has only so many of them.
///
/// # Errors
///
/// What the bucket says.
pub fn over<D: Drive>(drive: &EncryptedDrive<D>) -> Result<Vec<(String, String)>, DriveError> {
    let now = now_unix();
    let (ended, others): (Vec<_>, Vec<_>) =
        records(drive)?.into_iter().partition(|(_, kept)| kept.ends + CLOCKS_SECS <= now);
    // The note of a key that did come to its link, and stayed: the link still needs the key.
    let needed = |key: &str| others.iter().any(|(_, kept)| !kept.promised() && kept.signer.as_deref() == Some(key));
    let free = ended.into_iter().filter_map(|(id, kept)| Some((kept.signer?, id.to_hex())));
    Ok(free.filter(|(key, _)| !needed(key)).collect())
}

/// The ids of what the owner keeps of links, for [`signer`] and [`stop`]: also of what is in no list.
///
/// # Errors
///
/// What the bucket says.
pub fn ids(bucket: &dyn Drive) -> Result<Vec<String>, DriveError> {
    Ok(share_records::records_of(bucket)?.iter().map(KeyId::to_hex).collect())
}

/// The key that signed the addresses of the link `id`, when it has one of its own and its record can be read.
///
/// # Errors
///
/// As [`stop`].
pub fn signer<D: Drive>(drive: &EncryptedDrive<D>, id: &str) -> Result<Option<String>, DriveError> {
    let record = share_records::one(drive, &id_of(id)?)?;
    Ok(record.and_then(|record| serde_json::from_slice::<Kept>(&record).ok()?.signer))
}

/// The records of the drive. One of a newer program is left out: that one shows it.
fn records<D: Drive>(drive: &EncryptedDrive<D>) -> Result<Vec<(KeyId, Kept)>, DriveError> {
    let all = share_records::all(drive)?.into_iter();
    let read = all.filter_map(|(id, record)| Some((id, serde_json::from_slice::<Kept>(&record).ok()?)));
    Ok(read.filter(|(_, kept)| kept.v == 1).collect())
}

fn since<D: Drive>(drive: &EncryptedDrive<D>, kept: &Kept) -> Result<Since, DriveError> {
    for path in &kept.paths {
        let there = if path.ends_with('/') {
            // A folder that lost its files is no better than none: its marker does not count.
            drive.list(&ListRequest::recursive(path))?.objects.iter().any(|object| !object.key.ends_with('/'))
        } else {
            match drive.entry(path) {
                Ok(entry) => {
                    let now = entry.object.as_ref().map(|object| object.blake3);
                    if kept.hash.is_some() && kept.hash != now {
                        return Ok(Since::Changed);
                    }
                    true
                }
                Err(DriveError::NotFound { .. }) => false,
                Err(e) => return Err(e),
            }
        };
        if !there {
            return Ok(Since::Gone);
        }
    }
    Ok(Since::Same)
}

fn id_of(id: &str) -> Result<KeyId, DriveError> {
    KeyId::from_hex(id).ok_or_else(|| invalid("this is the id of no link"))
}

/// The first half of the end of a link with a key of its own: nobody opens it any more, and it stays in [`mine`],
/// as `closing`, until [`stop`]. In between its key is taken back; when that fails the owner can try again.
///
/// # Errors
///
/// As [`stop`].
pub fn close(bucket: &dyn Drive, id: &str) -> Result<(), DriveError> {
    close_share(bucket, &id_of(id)?)
}

/// Ends the link `id`: nobody opens it any more, and it is in no list. Ending one that has ended does nothing.
///
/// # Errors
///
/// `InvalidConfig` for a text that is no id, and what the bucket says.
pub fn stop(bucket: &dyn Drive, id: &str) -> Result<(), DriveError> {
    revoke_share(bucket, &id_of(id)?)
}

/// [`close`] for every link of the drive, also those that have no record.
///
/// # Errors
///
/// What the bucket says.
pub fn close_all(bucket: &dyn Drive) -> Result<(), DriveError> {
    list_shares(bucket)?.iter().try_for_each(|id| close_share(bucket, id))
}

/// Ends every link of the drive, also those that have no record. Answers how many there were.
///
/// # Errors
///
/// What the bucket says.
pub fn stop_all(bucket: &dyn Drive) -> Result<usize, DriveError> {
    revoke_all_shares(bucket)
}

/// How many links the drive has, also those that have no record.
///
/// # Errors
///
/// What the bucket says.
pub fn count(bucket: &dyn Drive) -> Result<usize, DriveError> {
    Ok(list_shares(bucket)?.len())
}

/// Asks the server of a link, at `url`, where the sealed list is, as the page of `origin` does.
///
/// # Errors
///
/// No answer, or one that is none; `Denied` when a browser would not hand the answer to that page.
pub fn list_of_server(transport: &dyn Transport, url: &str, origin: &str) -> Result<String, DriveError> {
    let call = HttpCall {
        method: Method::Get,
        url: url.to_string(),
        headers: vec![(String::from("origin"), origin.to_string())],
        body: Vec::new(),
        content_type: String::new(),
        limits: CallLimits::json(),
    };
    let reply = transport.send(&call).map_err(DriveError::Transport)?;
    let list = serde_json::from_slice::<serde_json::Value>(&reply.body).ok();
    let list = list.filter(|_| reply.is_success()).and_then(|said| Some(said["list"].as_str()?.to_string()));
    let list = list.ok_or_else(|| DriveError::Protocol(format!("the server of the link answered {}", reply.status)))?;
    let said = reply.header("access-control-allow-origin").map(str::trim);
    if said.is_some_and(|said| said == "*" || said.eq_ignore_ascii_case(origin)) {
        Ok(list)
    } else {
        Err(DriveError::Denied { message: String::from("the server of the link lets no page read its answer") })
    }
}

/// The address of the sealed list of a link (of its server, for one that is served), and the key that opens it: what
/// the page works out in the browser.
///
/// # Errors
///
/// `InvalidConfig` for a text that is no such link, and for a password that none can be.
pub fn open_key(link: &str, password: Option<&str>) -> Result<(String, ShareKey), DriveError> {
    let link = PageLink::parse(link).map_err(|e| invalid(e.to_string()))?;
    let key = link.list_key(password).map_err(|e| invalid(e.to_string()))?;
    Ok((link.list.clone(), ShareKey::from_bytes(*key)))
}

#[cfg(test)]
#[path = "page_links_test.rs"]
mod page_links_test;
