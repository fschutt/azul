//! The log of a site: the lines of the app (its standard output and error, without any secret), one line for every request that
//! was passed to it, and the notes of the runner (start, restart, kill). The last lines stay in memory for `azrun logs`; the
//! lines also go to `app.log` in the folder of the site, which is rotated by size (the file, then `.1`, `.2`).
//!
//! An address, a cookie or a query never reaches a log: the request line has the method, the path without its query, the status,
//! the milliseconds, the bytes and the version.
//!
//! A person reads the log in a terminal, and an app writes what it likes. So a control character, and a mark that turns or hides text, stands there as
//! a word: `\u{1b}[2J` for the four bytes that empty a terminal.

use std::{
    collections::VecDeque,
    fs::{self, File, OpenOptions},
    io::Write,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{SystemTime, UNIX_EPOCH},
};

use crate::{limits::Limits, refusals::Refusals};

/// The secrets shorter than this are looked for as a whole word only: a short one is part of many other words.
pub(crate) const MIN_SECRET_BYTES: usize = 6;
/// The ones shorter than this are not looked for: `1` stands in every line.
const MIN_WORD_BYTES: usize = 3;

/// The text of a line with every secret value replaced by `***`. A secret of three to five bytes is replaced where it stands alone: the PIN `4711`
/// in `pin=4711`, and not in the time `1647112`.
///
/// All of them are looked for in the line as it came. One secret can be a part of another: with the user `app` gone from `mysql://app:PASSWORD@db`, the
/// address as a whole would not be found any more, and the password would stay.
#[must_use]
pub fn redact(text: &str, secrets: &[String]) -> String {
    let mut places: Vec<(usize, usize)> = Vec::new();
    for secret in secrets.iter().filter(|secret| secret.len() >= MIN_WORD_BYTES) {
        let found = text.match_indices(secret.as_str()).map(|(at, _)| (at, at + secret.len()));
        places.extend(found.filter(|(at, end)| secret.len() >= MIN_SECRET_BYTES || stands_alone(text, *at, *end)));
    }
    places.sort_unstable();
    let mut out = String::with_capacity(text.len());
    let mut done = 0;
    for (at, end) in places {
        // One that begins inside another is covered by its `***`, and what it has beyond that one goes too.
        if at >= done {
            out.push_str(&text[done..at]);
            out.push_str("***");
        }
        done = done.max(end);
    }
    out.push_str(&text[done..]);
    out
}

fn stands_alone(text: &str, at: usize, end: usize) -> bool {
    !text[..at].ends_with(char::is_alphanumeric) && !text[end..].starts_with(char::is_alphanumeric)
}

/// A time as `2026-12-17T11:14:49Z`, from seconds since 1970.
#[must_use]
pub fn iso(seconds: u64) -> String {
    let days = i64::try_from(seconds / 86_400).unwrap_or(0);
    let rest = seconds % 86_400;
    // The civil date of a day number (Howard Hinnant's days_from_civil, inverted).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if month <= 2 { year + 1 } else { year };
    format!("{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z", rest / 3600, rest % 3600 / 60, rest % 60)
}

/// The seconds since 1970.
#[must_use]
pub fn now() -> u64 {
    now_ms() / 1_000
}

/// The milliseconds since 1970.
#[must_use]
pub fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |since| u64::try_from(since.as_millis()).unwrap_or(u64::MAX))
}

struct Inner {
    ring: VecDeque<String>,
    file: Option<(File, u64)>,
    write_failed: bool,
}

/// The log of one site.
pub struct Logs {
    dir: Option<PathBuf>,
    ring_lines: usize,
    line_bytes: usize,
    file_bytes: u64,
    files: usize,
    inner: Mutex<Inner>,
    /// What the kernel refused the engines of the site.
    pub refusals: Refusals,
}

impl Logs {
    /// A log that keeps its files in `dir` (`None`: memory only).
    #[must_use]
    pub fn open(dir: Option<PathBuf>, limits: &Limits) -> Arc<Logs> {
        let mut inner = Inner { ring: VecDeque::new(), file: None, write_failed: false };
        if let Some(dir) = &dir {
            if fs::create_dir_all(dir).is_ok() {
                if let Ok(file) = OpenOptions::new().create(true).append(true).open(dir.join("app.log")) {
                    let size = file.metadata().map_or(0, |meta| meta.len());
                    inner.file = Some((file, size));
                }
            }
        }
        Arc::new(Logs { dir, ring_lines: limits.log_ring_lines, line_bytes: limits.log_line_bytes, file_bytes: limits.log_file_bytes, files: limits.log_files.max(1), inner: Mutex::new(inner), refusals: Refusals::default() })
    }

    /// Writes one line: `TIME KIND TEXT`. A line over the cap is cut and says so; a newline in the text ends it.
    pub fn line(&self, kind: &str, text: &str) {
        let mut text = azlin_sdt::text::visible_lines(text.lines().next().unwrap_or(""));
        if text.len() > self.line_bytes {
            let mut end = self.line_bytes;
            while !text.is_char_boundary(end) {
                end -= 1;
            }
            text.truncate(end);
            text.push_str(" [line cut]");
        }
        let line = format!("{} {kind} {text}", iso(now()));
        let mut inner = self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if inner.ring.len() >= self.ring_lines {
            inner.ring.pop_front();
        }
        inner.ring.push_back(line.clone());
        let needs_rotation = inner.file.as_ref().is_some_and(|(_, size)| *size + line.len() as u64 + 1 > self.file_bytes);
        if needs_rotation {
            self.rotate(&mut inner);
        }
        let mut failed = false;
        if let Some((file, size)) = inner.file.as_mut() {
            match writeln!(file, "{line}") {
                Ok(()) => *size += line.len() as u64 + 1,
                Err(_) => failed = true,
            }
        }
        if failed && !inner.write_failed {
            inner.write_failed = true;
            let message = format!("{} runner the log file cannot be written: the lines stay in memory only", iso(now()));
            inner.ring.push_back(message);
        }
    }

    fn rotate(&self, inner: &mut Inner) {
        let Some(dir) = &self.dir else { return };
        inner.file = None;
        for at in (1..self.files).rev() {
            let from = if at == 1 { dir.join("app.log") } else { dir.join(format!("app.log.{}", at - 1)) };
            let to = dir.join(format!("app.log.{at}"));
            let _ = fs::rename(from, to);
        }
        if self.files == 1 {
            let _ = fs::remove_file(dir.join("app.log"));
        }
        if let Ok(file) = OpenOptions::new().create(true).append(true).open(dir.join("app.log")) {
            inner.file = Some((file, 0));
        }
    }

    /// The last `count` lines, oldest first.
    #[must_use]
    pub fn tail(&self, count: usize) -> Vec<String> {
        let inner = self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let skip = inner.ring.len().saturating_sub(count);
        inner.ring.iter().skip(skip).cloned().collect()
    }
}

#[cfg(test)]
#[path = "logs_test.rs"]
mod tests;
