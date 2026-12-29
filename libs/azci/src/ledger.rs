//! The calls to GitHub that azci made in the last hour: a file for each hour of the clock in a folder, a line (milliseconds) for each
//! call. The watches of ghwatch and the budget of the forge keep their hour in it.

use std::{fs, io::Write, path::{Path, PathBuf}, time::Duration};

use azlin_known::text_of;

use crate::job::{Job, Store};

/// The length of the hour that a ledger counts, in milliseconds.
pub const HOUR_MS: u64 = 3_600_000;
const BUSY_MS: u64 = 5_000;
/// The size limit for the file that counts the API calls of one hour.
const MOST_BYTES: u64 = 4 * 1024 * 1024;
const LOCK_WAIT: Duration = Duration::from_secs(10);

/// The looks that were made in the last hour, in a folder: a file for each hour of the clock, a line (milliseconds) for each look. The
/// global one is shared by all the watches of the store, the one of a watch is in its job folder.
pub struct Ledger {
    dir: PathBuf,
}

/// Why a look is refused, and when there is room again.
#[derive(Debug, PartialEq, Eq)]
pub struct Full {
    pub until_ms: u64,
    pub used: u32,
    /// The ledger is unreadable or unwritable: the cap is out of reach, and the look is refused.
    pub failure: Option<String>,
}

/// The error for a new API call while the ledger cannot be read.
fn unread(now: u64, why: String) -> Full {
    Full { until_ms: now + BUSY_MS, used: 0, failure: Some(why) }
}

/// A count as text for people, for example `42`, or the reason why it could not be read.
pub fn shown(count: &Result<u32, String>) -> String {
    match count {
        Ok(count) => count.to_string(),
        Err(_) => "an unknown number".to_string(),
    }
}

/// When the hour has room for one look more: at once, or the time at which enough of the looks are an hour old.
fn room_in(recent: &[u64], now: u64, limit: u32) -> Result<(), Full> {
    let used = recent.len() as u32;
    if used < limit {
        return Ok(());
    }
    let mut sorted = recent.to_vec();
    sorted.sort_unstable();
    // `used - limit + 1` looks must be an hour old: the youngest of them is at this place
    let last = sorted.get((used - limit) as usize).copied().unwrap_or(now);
    Err(Full { until_ms: last + HOUR_MS, used, failure: None })
}

impl Ledger {
    /// The ledger in the folder `dir`.
    pub fn at(dir: &Path) -> Ledger {
        Ledger { dir: dir.to_path_buf() }
    }

    pub fn global(store: &Store) -> Ledger {
        Ledger { dir: store.root.join("watch").join("looks") }
    }

    pub fn of(job: &Job) -> Ledger {
        Ledger { dir: job.dir.join("looks") }
    }

    fn file(&self, hour: u64) -> PathBuf {
        self.dir.join(hour.to_string())
    }

    /// The API calls of the last hour. Fails when the file cannot be read, so that the hourly limit stays in force.
    fn recent(&self, now: u64) -> Result<Vec<u64>, String> {
        let hour = now / HOUR_MS;
        let mut hours = vec![hour];
        if hour > 0 {
            hours.insert(0, hour - 1);
        }
        let mut times = Vec::new();
        for h in hours {
            let file = self.file(h);
            let text = text_of(&file, MOST_BYTES).or_empty(String::new()).map_err(|why| format!("{}: {why}", file.display()))?;
            times.extend(text.lines().filter_map(|l| l.trim().parse::<u64>().ok()).filter(|t| t + HOUR_MS > now));
        }
        Ok(times)
    }

    /// The looks of the last hour.
    pub fn count(&self, now: u64) -> Result<u32, String> {
        Ok(self.recent(now)?.len() as u32)
    }

    /// Whether one look more fits into the hour, and the count stays as it is.
    pub fn room(&self, now: u64, limit: u32) -> Result<(), Full> {
        room_in(&self.recent(now).map_err(|why| unread(now, why))?, now, limit)
    }

    /// The lock of the folder, waited for up to ten seconds, as every other lock of azci. The system drops it with the process, so a holder that died leaves it free.
    fn lock(&self) -> Option<crate::fsio::Lock> {
        fs::create_dir_all(&self.dir).ok()?;
        crate::fsio::lock_file_for(&self.dir.join("lock"), LOCK_WAIT).ok().flatten()
    }

    fn append(&self, now: u64) -> Result<(), String> {
        fs::create_dir_all(&self.dir).map_err(|e| format!("{}: {e}", self.dir.display()))?;
        let path = self.file(now / HOUR_MS);
        let mut file = fs::OpenOptions::new().append(true).create(true).open(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        writeln!(file, "{now}").and_then(|()| file.sync_data()).map_err(|e| format!("{}: {e}", path.display()))
    }

    /// Writes down that a look is made at `now`.
    pub fn record(&self, now: u64) -> Result<(), String> {
        self.append(now)
    }

    /// Takes one look of the hour when there is room, counting and writing under a lock so that the last place goes to one of two
    /// watches: the number of looks of the hour with this one.
    pub fn take(&self, now: u64, limit: u32) -> Result<u32, Full> {
        self.take_calls(now, limit, 1)
    }

    /// Takes `calls` calls of the hour when one more call fits, counting and writing under a lock: the number of calls of the hour
    /// with these.
    pub fn take_calls(&self, now: u64, limit: u32, calls: u32) -> Result<u32, Full> {
        let busy = |why: &str| Full { until_ms: now + BUSY_MS, used: 0, failure: Some(why.to_string()) };
        let Some(_lock) = self.lock() else { return Err(busy("the ledger of the hour is in use by another process, or unwritable")) };
        let recent = self.recent(now).map_err(|why| unread(now, why))?;
        room_in(&recent, now, limit)?;
        for _ in 0..calls {
            self.append(now).map_err(|why| Full { until_ms: now + BUSY_MS, used: 0, failure: Some(why) })?;
        }
        // the files of hours that are over are dropped; every writer appends to the file of the current hour
        let hour = now / HOUR_MS;
        for entry in fs::read_dir(&self.dir).into_iter().flatten().flatten() {
            if let Some(h) = entry.file_name().to_str().and_then(|n| n.parse::<u64>().ok()) {
                if h + 1 < hour {
                    let _ = fs::remove_file(entry.path());
                }
            }
        }
        Ok(recent.len() as u32 + calls)
    }

    /// Gives back `calls` calls that were taken at the millisecond `now`: an answer that is read from the cache is free.
    pub fn give_back(&self, now: u64, calls: u32) -> Result<(), String> {
        let Some(_lock) = self.lock() else { return Err("the ledger of the hour is in use by another process, or unwritable".to_string()) };
        let path = self.file(now / HOUR_MS);
        let text = text_of(&path, MOST_BYTES).or_empty(String::new()).map_err(|why| format!("{}: {why}", path.display()))?;
        let mut left = calls;
        let kept: String = text
            .lines()
            .filter(|l| {
                let take = left > 0 && l.trim().parse::<u64>().ok() == Some(now);
                if take {
                    left -= 1;
                }
                !take
            })
            .map(|l| format!("{l}\n"))
            .collect();
        crate::fsio::write_whole(&path, kept)
    }
}

#[cfg(test)]
#[path = "ledger_test.rs"]
mod tests;
