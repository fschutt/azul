//! The list beside the copies: which accounts were erased, who was taken out of an account, and which printed codes open nothing any more.
//!
//! A snapshot is up to an hour old when the servers burn. Whoever threw out a stolen phone in the minutes before would have it back with the
//! snapshot. So each such line leaves this server on its own:
//!
//! ```text
//!  Anna's laptop: "the phone is out"  ──►  the group writes the entry
//!                                     ──►  journal/020817/<name>.list lies in the copy    [`tell`]
//!                                     ◄──  "it is out"
//!  nobody waits for the line of an account that was erased at night, so the leader looks for those         [`round`]
//!  all servers burn. The first new one reads every file from the day of the snapshot on                    [`read`]
//! ```
//!
//! A file is an [`azlin_erasure::Journal`] with the lines of one account and one day. Its name comes out of its bytes, so two servers that write
//! the same lines write the same file, and nobody ever has to change one. The program that has the login of the target takes no order to delete
//! one or to put another in its place.
//!
//! Each day also has a file without a line, which the leader writes when all lines that it knows are there. It says that somebody kept the list on
//! this day. When it is not there, a restore stops: an empty folder can mean that nobody was thrown out, or that the list is lost.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;

use azlin_erasure::{Erased, Journal, Out, Ways};
use azlin_proto::outcome::Read;
use azlin_proto::units::{ByteSize, Secs, UnixSecs};
use azlin_regbase::AccountId;
use azlin_registry::restore::out::{list, of_account};

use super::{client, copy_groups, dav_err, dir_for, DavClient, GroupDir, Source};
use crate::s3d::meta::db::MetaError;
use crate::s3d::meta::registry::look;
use crate::s3d::{Node, NodeError};

/// The folder, below the directory of a group.
pub const DIR: &str = "journal/";
/// The end of the name of a file.
pub const END: &str = ".list";
/// The days since 1970 have so many digits in the name of a folder.
pub const DAY_DIGITS: usize = 6;
/// The hexadecimal digits of the name of a file.
pub const NAME_DIGITS: usize = 32;

/// How often the leader looks for lines for which nobody has waited.
pub const LOOK_EVERY: Secs = Secs::mins(10);
/// A line of the day before can still come: the clocks of two servers are not the same, and the entry of a removal names its day.
const DAYS_BACK: u64 = 2;
/// The most that a file has. A line has 49 bytes, so an account can lose 80,000 devices within one day.
const FILE_MOST: ByteSize = ByteSize::mib(4);
const DAY: i64 = 86_400;
/// The most names that are kept in the memory. After that they are written once more, which changes nothing.
const NAMES_MOST: usize = 100_000;

/// Which files lie in the copy already, as far as this server knows.
#[derive(Default)]
pub struct Told {
    names: Mutex<BTreeSet<String>>,
    looked: Mutex<Option<std::time::Instant>>,
}

impl Told {
    fn has(&self, path: &str) -> bool {
        let names = self.names.lock().unwrap_or_else(|p| p.into_inner());
        names.contains(path)
    }

    fn add(&self, path: String) {
        let mut names = self.names.lock().unwrap_or_else(|p| p.into_inner());
        if names.len() >= NAMES_MOST {
            names.clear();
        }
        names.insert(path);
    }

    /// Whether the leader looks now. It does so at its first round and every [`LOOK_EVERY`] after that.
    fn is_due(&self, now: std::time::Instant) -> bool {
        let looked = self.looked.lock().unwrap_or_else(|p| p.into_inner());
        looked.is_none_or(|at| now.saturating_duration_since(at) >= LOOK_EVERY.to_duration())
    }

    fn looked_at(&self, now: std::time::Instant) {
        *self.looked.lock().unwrap_or_else(|p| p.into_inner()) = Some(now);
    }
}

/// The day of a time, counted from 1970. A clock before 1970 is one that is not set.
fn day_of(at: UnixSecs) -> u64 {
    u64::try_from(at.get().div_euclid(DAY)).unwrap_or(0)
}

fn folder(day: u64) -> String {
    format!("{DIR}{day:0DAY_DIGITS$}/")
}

/// The path of the file with these bytes.
fn path_of(day: u64, bytes: &[u8]) -> String {
    let hash = blake3::hash(bytes).to_hex();
    let name: String = hash.chars().take(NAME_DIGITS).collect();
    format!("{}{name}{END}", folder(day))
}

/// The file that says that the list was kept on this day.
fn opened(day: u64) -> (String, Vec<u8>) {
    let bytes = Journal::default().to_bytes();
    (path_of(day, &bytes), bytes)
}

/// The name of a whole list: the BLAKE3 of its bytes, in hex. The operator writes it into his order, and the server that begins compares.
#[must_use]
pub fn name_of(all: &Journal) -> String {
    blake3::hash(&all.to_bytes()).to_hex().to_string()
}

/// The files with the lines of `all` from the day `from` on.
fn files(all: &Journal, from: u64) -> Vec<(String, Vec<u8>)> {
    let mut parts: BTreeMap<(u64, AccountId), Journal> = BTreeMap::new();
    let day = |start: azlin_regbase::DayStart| start.start().as_secs() / DAY.unsigned_abs();
    for line in all.lines() {
        let line: &Erased = line;
        let part = parts.entry((day(line.day), line.account)).or_default();
        part.add_line(*line);
    }
    for line in all.outs() {
        let line: &Out = line;
        let part = parts.entry((day(line.day), line.account)).or_default();
        part.add_out(*line);
    }
    for line in all.ways() {
        let line: &Ways = line;
        let part = parts.entry((day(line.day), line.account)).or_default();
        part.add_ways(*line);
    }
    let from = parts.split_off(&(from, AccountId::from_bytes([0; 16])));
    let files = from.into_iter().map(|((day, _), part)| {
        let bytes = part.to_bytes();
        (path_of(day, &bytes), bytes)
    });
    files.collect()
}

/// Writes the files that are not in the copy yet.
async fn write(told: &Told, dav: &DavClient, files: Vec<(String, Vec<u8>)>) -> Result<(), String> {
    for (path, bytes) in files {
        if told.has(&path) {
            continue;
        }
        dav.put_meta(&path, &bytes).await.map_err(dav_err)?;
        told.add(path);
    }
    Ok(())
}

/// Writes the lines of everybody who was taken out of `account` beside the copies. Whoever asked for it hears "it is out" after that, and so does
/// everybody who sends the same entry again. A server without an off-site copy has nothing to come back from, and nothing to write.
///
/// # Errors
/// The lines are not all there. The entry counts all the same, and the device is out.
pub async fn tell(node: &Node, account: AccountId) -> Result<(), NodeError> {
    let Some(root) = client(node) else {
        return match node.cfg.offsite.url {
            None => Ok(()),
            Some(_) => Err(not_beside("node.toml's [offsite] cannot be used")),
        };
    };
    let lines = look::look(&node.sm, move |rows| of_account(rows, &account));
    let all = lines.await.map_err(|why| not_beside(&why.to_string()))?;
    let today = day_of(UnixSecs::new(crate::util::now()));
    let mut files = files(&all, today.saturating_sub(DAYS_BACK));
    files.retain(|(path, _)| !node.offsite.journal.has(path));
    if files.is_empty() {
        return Ok(());
    }
    let written = async {
        let dav = group_of(node, &root).await?;
        dav.ready().await.map_err(dav_err)?;
        write(&node.offsite.journal, &dav, files).await
    };
    written.await.map_err(|why| not_beside(&why))
}

fn not_beside(why: &str) -> NodeError {
    NodeError::MaybeApplied(format!(
        "the entry counts, but its line does not lie beside the copies yet: {why}"
    ))
}

/// The directory of this group in the copy. A group that has no name yet has none.
async fn group_of(node: &Node, root: &DavClient) -> Result<DavClient, String> {
    let id = match Source::group_id(node).await {
        Read::Found(id) => id,
        Read::Absent => return Err("the metadata group has no name yet".into()),
        Read::Failed(why) => {
            return Err(format!(
                "the name of the metadata group does not read: {why}"
            ))
        }
    };
    let groups = copy_groups(root).await?;
    Ok(root.at(&dir_for(&groups, Some(&id)).dir))
}

/// The regular look of the server that copies. `through` is the last day of which all lines are in the copy, `None` when nobody knows: then all
/// lines go there. It gives the day that holds after it.
///
/// # Errors
/// The rows or the target. The next look begins at the same day.
pub async fn round(
    node: &Node,
    dav: &DavClient,
    through: Option<u64>,
    now: UnixSecs,
) -> Result<Option<u64>, String> {
    let began = std::time::Instant::now();
    let today = day_of(now);
    if through == Some(today) && !node.offsite.journal.is_due(began) {
        return Ok(through);
    }
    let all: Result<Journal, MetaError> = look::look(&node.sm, |rows| list(rows)).await;
    let all = all.map_err(|why| format!("the list of removed devices: {why}"))?;
    let kept = keep(&node.offsite.journal, dav, &all, through, today).await?;
    node.offsite.journal.looked_at(began);
    Ok(Some(kept))
}

/// Writes every line that can be missing in the copy, and after them the file of the day that says so.
async fn keep(
    told: &Told,
    dav: &DavClient,
    all: &Journal,
    through: Option<u64>,
    today: u64,
) -> Result<u64, String> {
    dav.ready().await.map_err(dav_err)?;
    let from = through.map_or(0, |day| day.min(today).saturating_sub(DAYS_BACK));
    write(told, dav, files(all, from)).await?;
    write(told, dav, vec![opened(today)]).await?;
    Ok(today)
}

/// The list as somebody has read it out of the copy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Beside {
    pub lines: Journal,
    /// The last day of which the group of the snapshot has a list, counted from 1970. Whoever was thrown out later may be missing in it. Example: the
    /// servers burnt down on Friday and the target took no file since Tuesday, so this is Tuesday. The operator sees it before he signs.
    pub through: u64,
}

/// Reads the list for a snapshot that was made at `taken`: every line from the day before on, out of the directories of all groups. The lines
/// from before are rows of the snapshot itself. `of` is the group whose snapshot it is.
///
/// # Errors
/// The copy does not answer, a file is damaged, or nobody kept a list when the snapshot was made. Then the storage does not come back: it would
/// let in whoever was thrown out since.
///
/// Caller: `azctl restore`, and the server that begins the new storage. Both read it, and compare.
pub async fn read(
    root: &DavClient,
    groups: &[GroupDir],
    of: &GroupDir,
    taken: UnixSecs,
) -> Result<Beside, String> {
    let day = day_of(taken);
    let mut lines = Journal::default();
    let mut kept = false;
    let mut through = 0;
    for group in groups {
        let dav = root.at(&group.dir);
        for name in dav.list(DIR).await.map_err(dav_err)? {
            let Some(found) = day_named(&name) else {
                continue;
            };
            if found < day.saturating_sub(1) {
                continue;
            }
            let (opened, _) = opened(found);
            let dir = folder(found);
            for name in dav.list(&dir).await.map_err(dav_err)? {
                let path = format!("{dir}{name}");
                if !name.ends_with(END) {
                    continue;
                }
                lines.add(&one(&dav, &path).await?);
                if path == opened && *group == *of {
                    kept |= found <= day;
                    through = through.max(found);
                }
            }
        }
    }
    if kept {
        Ok(Beside { lines, through })
    } else {
        Err(format!(
            "{}{DIR} has no list of removed devices of the day on which the snapshot was made: whoever was thrown out since would be in again",
            of.dir
        ))
    }
}

/// The day that the name of a folder says.
fn day_named(name: &str) -> Option<u64> {
    let name = name.trim_end_matches('/');
    let digits = name.len() == DAY_DIGITS && name.bytes().all(|b| b.is_ascii_digit());
    digits.then(|| name.parse().ok()).flatten()
}

async fn one(dav: &DavClient, path: &str) -> Result<Journal, String> {
    let bytes = dav.get_meta(path, FILE_MOST).await;
    let bytes = bytes
        .map_err(|why| format!("{path}: {why}"))?
        .ok_or_else(|| format!("{path} went away while it was read"))?;
    Journal::from_bytes(&bytes).map_err(|why| format!("{path}: {why}"))
}

#[cfg(test)]
#[path = "journal_test.rs"]
pub(in crate::s3d) mod tests;
