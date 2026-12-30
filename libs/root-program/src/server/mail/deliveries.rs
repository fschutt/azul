//! What became of the mail that left the server, counted in the log of the mail server.
//!
//! ```text
//! /var/log/stalwart/stalwart.log.2026-12-30         one file a day
//! 2026-12-30T09:12:44Z INFO Message delivered (delivery.delivered) queueId = 7, ..., code = 250
//! <------ UTC ------->                         <---- event ----->
//! ```
//!
//! Only the first event of a line counts. What comes behind it can be written by others: the answer of another mail server stands there.

use std::{
    fs::{self, OpenOptions},
    io::{self, BufRead, BufReader},
    os::unix::fs::{MetadataExt as _, OpenOptionsExt as _},
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

use azlin_known::Read;
use azlin_orders::server::{account, kernel::as_account, Place};

use super::MAIL_USER;
use crate::{watch::reputation::Deliveries, Seen};

const LOG: &str = "/var/log/stalwart";
const NAME: &str = "stalwart.log";
const DAY: u64 = 24 * 3600;
/// How much of a line is looked at. The rest of a longer one is skipped.
const LINE_MOST: usize = 4096;

/// The last 24 hours.
pub(in crate::server) fn deliveries(place: &Place) -> Seen<Deliveries> {
    let Ok(now) = SystemTime::now().duration_since(UNIX_EPOCH) else { return Seen::NotKnown };
    let Read::Known(owner) = account(place, MAIL_USER) else { return Seen::NotKnown };
    let folder = place.at(Path::new(LOG));
    // the mail server writes in this folder, and could put a link there that leads root elsewhere
    match as_account(owner, move || count(&folder, now.as_secs())) {
        Read::Known(Ok(counted)) => Seen::Known(counted),
        Read::Known(Err(_)) | Read::NotThere | Read::NotKnown(_) => Seen::NotKnown,
    }
}

/// `now` is in seconds since 1970.
fn count(folder: &Path, now: u64) -> io::Result<Deliveries> {
    let from = now.saturating_sub(DAY);
    let first = utc(from);
    let mut counted = Deliveries::default();
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        if !entry.file_name().as_encoded_bytes().starts_with(NAME.as_bytes()) {
            continue;
        }
        let file = OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(entry.path())?;
        let about = file.metadata()?;
        // nothing was written into an older one in these hours
        if !about.is_file() || u64::try_from(about.mtime()).is_ok_and(|written| written < from) {
            continue;
        }
        each_line(&mut BufReader::new(file), &mut |line| {
            let is_new = line.first().is_some_and(u8::is_ascii_digit) && line.get(..first.len()).is_some_and(|time| time >= first.as_bytes());
            let number = match event(line).filter(|_| is_new) {
                Some(b"delivery.delivered") => &mut counted.delivered,
                Some(b"delivery.start-tls-unavailable" | b"delivery.start-tls-disabled") => &mut counted.plain,
                Some(b"queue.rescheduled") => &mut counted.deferred,
                Some(b"delivery.dsn-perm-fail") => &mut counted.bounced,
                Some(_) | None => return,
            };
            *number = number.saturating_add(1);
        })?;
    }
    Ok(counted)
}

/// The first word of the line that stands in brackets and has a dot in it.
fn event(line: &[u8]) -> Option<&[u8]> {
    line.split(|byte| *byte == b'(').skip(1).find_map(|rest| {
        let word = &rest[..rest.iter().position(|byte| *byte == b')')?];
        (word.contains(&b'.') && word.iter().all(|byte| byte.is_ascii_lowercase() || b".-".contains(byte))).then_some(word)
    })
}

fn each_line(from: &mut dyn BufRead, line: &mut dyn FnMut(&[u8])) -> io::Result<()> {
    let mut held = Vec::with_capacity(LINE_MOST);
    loop {
        let some = from.fill_buf()?;
        if some.is_empty() {
            line(&held);
            return Ok(());
        }
        let end = some.iter().position(|byte| *byte == b'\n');
        let part = &some[..end.unwrap_or(some.len())];
        held.extend_from_slice(&part[..part.len().min(LINE_MOST - held.len())]);
        let used = part.len() + usize::from(end.is_some());
        from.consume(used);
        if end.is_some() {
            line(&held);
            held.clear();
        }
    }
}

/// `2026-12-30T09:12:44`, as the lines of the log begin.
fn utc(seconds: u64) -> String {
    let (days, rest) = (seconds / DAY, seconds % DAY);
    // The years are counted from the 1st of March of the year 0, so a leap day is the last one of its year. 400 years have 146 097 days.
    let days = days + 719_468;
    let (era, day) = (days / 146_097, days % 146_097);
    let year = (day - day / 1460 + day / 36_524 - day / 146_096) / 365;
    let day = day - (365 * year + year / 4 - year / 100);
    let month = (5 * day + 2) / 153;
    let day = day - (153 * month + 2) / 5 + 1;
    let (month, next) = if month < 10 { (month + 3, 0) } else { (month - 9, 1) };
    format!("{:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}", era * 400 + year + next, rest / 3600, rest / 60 % 60, rest % 60)
}

#[cfg(test)]
#[path = "deliveries_test.rs"]
mod deliveries_test;
