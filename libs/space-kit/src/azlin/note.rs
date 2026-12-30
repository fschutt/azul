//! What this device keeps of a log on its disk.
//!
//! | file | what | when it is damaged |
//! |---|---|---|
//! | `own.json` | the messages of this device that the log does not have yet, and the restore after which the log was read | it is put aside under another name, and a person hears of it |
//! | `rows-0`, `rows-1`, ... | the records of the log, 256 in each file | the device reads them again from the storage |
//!
//! The records are as the storage has them: their words are sealed. The own messages are open, in a file that only the account of the person on this computer
//! can read, as a draft of a letter would be. Somebody who was taken out of the space gets no key for it any more, and he still gets his own words back.

use std::{
    fs, io,
    path::{Path, PathBuf},
};

use azlin_known::{bytes_of, Read, Why};
use azlin_regbase::{LogName, RecordNumber, RecordPlace, SignerId};
use azlin_seams::{hash48, Hash48, RestoreEpoch, SpaceId, Stamp};
use azlin_sync_node::{BeforeRecord, SignedRecord};
use azul_storage::{durable, DriveError};
use serde::{Deserialize, Serialize};

use super::{
    lines::{Lines, Row},
    own::{Entry, Queue, Step},
    text::MessageId,
};
use crate::util::{b64, corrupt, hex, unb64, unhex, Result};

const OWN: &str = "own.json";
const FORM: u32 = 1;
const ROWS_MARK: &[u8; 16] = b"azlin-log-rows1\n";
const ROWS_SUM: &str = "azlin 2026-12 rows of a log on a device v1";
/// So many records are in one file, so a new message rewrites a small one.
pub(super) const ROWS_IN_A_FILE: usize = 256;
/// The longest files that are read. A record with its signatures has 75 KiB at most.
const ROWS_MOST: u64 = ROWS_IN_A_FILE as u64 * 80 * 1024;
const OWN_MOST: u64 = 256 * 1024 * 1024;

/// What stands in `own.json`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct OwnNote {
    pub(super) queue: Queue,
    /// The newest restore of the storage after which this device has read the log.
    pub(super) restores: RestoreEpoch,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Written {
    form: u32,
    restores: u64,
    own: Vec<EntryNote>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct EntryNote {
    id: String,
    at: u64,
    text: String,
    step: StepNote,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "is", rename_all = "snake_case", deny_unknown_fields)]
enum StepNote {
    Waits,
    Sent { record: String, signatures: String },
    NotSent,
}

/// The folder of one log on this device.
pub(super) struct Folder {
    /// `None` keeps everything in memory, for a program that reads a log and ends.
    dir: Option<PathBuf>,
    space: SpaceId,
    log: LogName,
}

impl Folder {
    /// `of_the_space`: the folder of this device for the space alone.
    pub(super) fn new(of_the_space: Option<&Path>, space: SpaceId, log: LogName) -> Folder {
        let dir = of_the_space.map(|dir| dir.join("logs").join(hex(log.as_bytes())));
        Folder { dir, space, log }
    }

    /// What the disk has. [`Read::NotThere`]: this device has never read the log.
    pub(super) fn own(&self) -> Read<OwnNote> {
        let Some(dir) = &self.dir else {
            return Read::NotThere;
        };
        bytes_of(&dir.join(OWN), OWN_MOST).and_then(|bytes| match own_from(&bytes) {
            Ok(note) => Read::Known(note),
            Err(_) => Read::NotKnown(Why::Unreadable),
        })
    }

    /// Gives `own.json` another name, so that the next one does not go over it. The words in it are open, so a person can still read them.
    pub(super) fn put_aside(&self, now: u64) -> Result<PathBuf> {
        let dir = self.dir.clone().unwrap_or_default();
        let aside = dir.join(format!("own-damaged-{now}.json"));
        fs::rename(dir.join(OWN), &aside)?;
        Ok(aside)
    }

    pub(super) fn write_own(&self, queue: &Queue, restores: RestoreEpoch) -> Result<()> {
        let Some(dir) = &self.dir else {
            return Ok(());
        };
        let note = Written {
            form: FORM,
            restores: restores.get(),
            own: queue.entries().iter().map(EntryNote::of).collect(),
        };
        let bytes = serde_json::to_vec(&note).map_err(|e| DriveError::Io(e.to_string()))?;
        durable::create_private_dirs(dir)?;
        durable::replace(&dir.join(OWN), &bytes, durable::Mode::Private)?;
        Ok(())
    }

    /// The log as far as the disk has it. What is damaged, and what is behind it, is not in it: the next look asks the storage for that.
    pub(super) fn rows(&self) -> Lines {
        let Some(dir) = &self.dir else {
            return self.nothing();
        };
        let mut lines: Option<Lines> = None;
        for index in 0.. {
            let Read::Known(bytes) = bytes_of(&dir.join(rows_file(index)), ROWS_MOST) else {
                break;
            };
            let Some((before, rows)) = self.rows_from(index, &bytes) else {
                break;
            };
            let lines = match &mut lines {
                Some(lines) if lines.before() == before => lines,
                Some(_) => break,
                None => lines.insert(Lines::new(self.space, self.log, before)),
            };
            let is_full = rows.len() == ROWS_IN_A_FILE;
            let is_taken = rows.into_iter().try_for_each(|row| lines.take(row.number, row.taken, row.record, row.signed));
            if is_taken.is_err() || !is_full {
                break;
            }
        }
        lines.unwrap_or_else(|| self.nothing())
    }

    fn nothing(&self) -> Lines {
        Lines::new(self.space, self.log, BeforeRecord::First)
    }

    /// Writes the records from this one on, counted from 0. The ones before are on the disk already.
    pub(super) fn write_rows(&self, lines: &Lines, from: usize) -> Result<()> {
        let Some(dir) = &self.dir else {
            return Ok(());
        };
        durable::create_private_dirs(dir)?;
        let first = from / ROWS_IN_A_FILE;
        let files = lines.rows().len().div_ceil(ROWS_IN_A_FILE);
        let mut before = match first.checked_mul(ROWS_IN_A_FILE).and_then(|rows| rows.checked_sub(1)) {
            Some(last) => lines.rows().get(last).map_or(lines.begin(), |row| BeforeRecord::At { place: row.place }),
            None => lines.begin(),
        };
        for (index, rows) in lines.rows().chunks(ROWS_IN_A_FILE).enumerate().skip(first) {
            durable::replace_cache_private(&dir.join(rows_file(index)), &self.rows_to(index, before, rows))?;
            before = rows.last().map_or(before, |row| BeforeRecord::At { place: row.place });
        }
        // A log that was set back is shorter. The files behind it are of the former one.
        for index in files.. {
            match fs::remove_file(dir.join(rows_file(index))) {
                Ok(()) => {}
                Err(why) if why.kind() == io::ErrorKind::NotFound => break,
                Err(why) => return Err(why.into()),
            }
        }
        Ok(())
    }

    fn sum(&self, index: usize, body: &[u8]) -> Hash48 {
        let index = (index as u64).to_le_bytes();
        hash48(ROWS_SUM, &[self.space.as_bytes(), self.log.as_bytes(), &index, body])
    }

    fn rows_to(&self, index: usize, before: BeforeRecord, rows: &[Row]) -> Vec<u8> {
        let mut out = ROWS_MARK.to_vec();
        match before {
            BeforeRecord::First => out.push(0),
            BeforeRecord::At { place } => {
                out.push(1);
                out.extend_from_slice(&place.number.get().to_le_bytes());
                out.extend_from_slice(place.running.as_bytes());
            }
        }
        for row in rows {
            out.extend_from_slice(&row.place.number.get().to_le_bytes());
            out.extend_from_slice(&row.taken.as_secs().to_le_bytes());
            match &row.signed {
                Some(signer) => {
                    out.push(1);
                    out.extend_from_slice(signer.as_bytes());
                }
                None => {
                    out.push(0);
                    put(&mut out, row.record.signatures());
                }
            }
            put(&mut out, row.record.text_bytes());
        }
        let sum = self.sum(index, &out);
        out.extend_from_slice(sum.as_bytes());
        out
    }

    fn rows_from(&self, index: usize, bytes: &[u8]) -> Option<(BeforeRecord, Vec<Kept>)> {
        let (body, sum) = bytes.split_last_chunk::<48>()?;
        if self.sum(index, body) != Hash48::from_bytes(*sum) {
            return None;
        }
        let rest = &mut body.strip_prefix(ROWS_MARK)?;
        let before = match take::<1>(rest)? {
            [0] => BeforeRecord::First,
            [1] => {
                let number = RecordNumber::new(u64::from_le_bytes(take(rest)?))?;
                let running = Hash48::from_bytes(take(rest)?);
                BeforeRecord::At { place: RecordPlace { number, running } }
            }
            _ => return None,
        };
        let mut rows = Vec::new();
        while !rest.is_empty() {
            let number = RecordNumber::new(u64::from_le_bytes(take(rest)?))?;
            let taken = Stamp::from_secs(u64::from_le_bytes(take(rest)?));
            let (signed, signatures) = match take::<1>(rest)? {
                [0] => (None, get(rest)?.to_vec()),
                [1] => (Some(SignerId::from_bytes(take(rest)?)), Vec::new()),
                _ => return None,
            };
            let record = SignedRecord::read(get(rest)?, signatures, Vec::new()).ok()?;
            rows.push(Kept { number, taken, signed, record });
        }
        (!rows.is_empty()).then_some((before, rows))
    }
}

/// A record as it lies on the disk.
struct Kept {
    number: RecordNumber,
    taken: Stamp,
    signed: Option<SignerId>,
    record: SignedRecord,
}

fn rows_file(index: usize) -> String {
    format!("rows-{index}")
}

/// Bytes with their length in front.
fn put(out: &mut Vec<u8>, bytes: &[u8]) {
    out.extend_from_slice(&(bytes.len() as u64).to_le_bytes());
    out.extend_from_slice(bytes);
}

fn get<'a>(rest: &mut &'a [u8]) -> Option<&'a [u8]> {
    let length = usize::try_from(u64::from_le_bytes(take(rest)?)).ok()?;
    let (bytes, behind) = rest.split_at_checked(length)?;
    *rest = behind;
    Some(bytes)
}

fn take<const N: usize>(rest: &mut &[u8]) -> Option<[u8; N]> {
    let (bytes, behind) = rest.split_first_chunk::<N>()?;
    *rest = behind;
    Some(*bytes)
}

impl EntryNote {
    fn of(entry: &Entry) -> EntryNote {
        let step = match &entry.step {
            Step::Waits => StepNote::Waits,
            Step::Sent(record) => StepNote::Sent {
                record: b64(record.text_bytes()),
                signatures: b64(record.signatures()),
            },
            Step::NotSent => StepNote::NotSent,
        };
        EntryNote { id: hex(&entry.id.0), at: entry.at, text: entry.text.clone(), step }
    }

    fn entry(self) -> Result<Entry> {
        let step = match self.step {
            StepNote::Waits => Step::Waits,
            StepNote::Sent { record, signatures } => {
                let read = SignedRecord::read(&unb64(OWN, &record)?, unb64(OWN, &signatures)?, Vec::new());
                Step::Sent(Box::new(read.map_err(|why| corrupt(OWN, why.to_string()))?))
            }
            StepNote::NotSent => Step::NotSent,
        };
        Ok(Entry { id: MessageId(unhex(OWN, &self.id)?), at: self.at, text: self.text, step })
    }
}

fn own_from(bytes: &[u8]) -> Result<OwnNote> {
    let note: Written = serde_json::from_slice(bytes).map_err(|e| corrupt(OWN, e.to_string()))?;
    if note.form != FORM {
        return Err(corrupt(OWN, format!("it has the form {}, and this program knows {FORM}", note.form)));
    }
    Ok(OwnNote {
        queue: Queue::of(note.own.into_iter().map(EntryNote::entry).collect::<Result<_>>()?),
        restores: RestoreEpoch::new(note.restores),
    })
}
