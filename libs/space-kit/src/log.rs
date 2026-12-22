//! The logs of a space: lines that are only added, in one order for everybody.
//!
//! `l/<log>/<number>.rec` is one line. It is sealed under the space key, signed by the device that
//! wrote it, and names the hash of the line before it. Nobody can change a line, take one out of the middle or write one
//! in another member's name. A number is taken with "only when nothing is there", so the order is
//! the drive's. What a server can do is keep the newest lines back.
//!
//! The key of a line never goes back to an older one along a log. A line under an older key than a line
//! before it is of somebody who left the space and writes past its programs: it is passed over, and its
//! number stays empty. Until the log has a line under the newest key such a line is taken for one from
//! before the change. A reader that begins in the middle looks for the newest key in the 1,000 lines
//! before.
//!
//! The audit of a space is a log nobody writes: it is read from the signed chain and the links.

use std::collections::BTreeSet;

use azlin_seams::{hash32, DeviceId, Domain, Hash32};
use azul_crypto::kdf::{blake3_derive_key, blake3_keyed};
use azul_storage::{Drive, Limit};
use serde::{Deserialize, Serialize};

use crate::{
    chain::ChainOp,
    keys::id16,
    links::history_of,
    space::{Ready, Role, Space},
    util::{b64, conflict, corrupt, create, denied, hex, invalid, now, read, seal, unb64, unseal, Result},
};

/// The longest line, in bytes.
pub const LINE_MAX: usize = 64 * 1024;
/// The most lines one read answers.
pub const PAGE_MAX: usize = 10_000;
/// The longest name of a log.
pub const LOG_NAME_MAX: usize = 255;
/// The name of the log that is the audit of the space.
pub const AUDIT: &str = "audit";

/// How many lines a reader that begins in the middle looks back.
const LOOK_BACK_MAX: usize = 1_000;
const LINE_LIMIT: Limit = Limit::new("a line of a log", 256 * 1024);
const LINE_DOMAIN: Domain = Domain::new("azlin-space-kit-log-v1");
const LINE_HASH: &str = "azlin-space-kit log line v1";
const LINE_KEY: &str = "azlin-space-kit space key: logs v1";

/// A line of a log.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    /// Its number, from 1.
    pub number: u64,
    /// When it was written, in seconds since 1970, by the clock of the device that wrote it.
    pub at: u64,
    /// The name of the member who wrote it.
    pub by: String,
    /// The text.
    pub text: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Body {
    v: u32,
    space: String,
    log: String,
    number: u64,
    prev: String,
    at: u64,
    by: String,
    epoch: u32,
    text: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    body: String,
    sig: String,
}

/// A log of a space.
pub struct Log<'a> {
    space: &'a Space,
    name: String,
    /// The folder: a keyed hash of the name under the first key of the space, so the drive learns
    /// no name and the folder stays the same when the key changes.
    folder: String,
}

/// The newest epoch among the first lines of a log: the number of lines, and the epoch.
pub(crate) type Reached = (u64, u32);

fn line_key(ready: &Ready, epoch: u32) -> Result<zeroize::Zeroizing<[u8; 32]>> {
    let key = match ready.epoch.checked_sub(epoch) {
        Some(0) => Some(&ready.key),
        Some(back) => ready.older.get(back as usize - 1),
        None => None,
    };
    key.map(|key| blake3_derive_key(LINE_KEY, key.as_bytes())).ok_or_else(|| corrupt("a log", "the key of its epoch is gone"))
}

impl Space {
    /// Opens the log `name`. A log begins with its first line. `audit` is the audit of the space.
    ///
    /// # Errors
    ///
    /// `InvalidConfig` for a name that is none, `Denied` for a member that does not read.
    pub fn log(&self, name: &str) -> Result<Log<'_>> {
        if name.is_empty() || name.len() > LOG_NAME_MAX || name.chars().any(char::is_control) {
            return Err(invalid(format!("a log has a name of 1 to {LOG_NAME_MAX} bytes")));
        }
        let ready = self.ready()?;
        let folder = blake3_keyed(&*line_key(&ready, 1)?, name.as_bytes());
        Ok(Log { space: self, name: name.to_string(), folder: hex(folder.get(..16).unwrap_or(&folder)) })
    }

    /// Who did what with the members, the keys and the links of the space, oldest first. The members and the
    /// keys, and who made a link, are signed. When a link was opened or ended is the word of the service.
    ///
    /// # Errors
    ///
    /// `Denied` for a member that does not manage the space.
    pub fn audit(&self) -> Result<Vec<Line>> {
        if self.role()? != Role::Manager {
            return Err(denied("only a manager reads the audit"));
        }
        // The time of an entry is what its signer says. The order is that of the chain: an entry that claims to
        // be of last year stands where it was written.
        let (now, mut last) = (now(), 0);
        // Whoever ends a link signs it once, and once more for the files that landed in that moment.
        let mut ends = BTreeSet::new();
        let mut out: Vec<(u64, u64, String, String)> = self.with_chain(|chain, people| {
            let name = |text: &str| -> Result<String> {
                self.svc.name_of(people, &azlin_seams::MemberId::from_bytes(id16("the audit", text)?))
            };
            chain
                .done
                .iter()
                // The entries that only finish a key change or a removal are no news.
                .filter(|done| {
                    use ChainOp::{Arrived, LinkEnd, Seen, Sealed, Taken};
                    match &done.what {
                        LinkEnd { link, .. } => ends.insert((link.clone(), done.by)),
                        what => !matches!(what, Sealed { .. } | Seen | Arrived { .. } | Taken { .. }),
                    }
                })
                .map(|done| {
                    let text = match &done.what {
                        ChainOp::Create { .. } => String::from("made the space"),
                        ChainOp::Grant { member, role } => format!("gave {} the role {role}", name(member)?),
                        ChainOp::Revoke { member } => format!("removed {}", name(member)?),
                        ChainOp::Rekey { epoch, .. } => format!("changed the key (key {epoch})"),
                        ChainOp::LinkEnd { link, .. } => format!("ended the link {link}"),
                        ChainOp::Link { right, .. } => format!("made a link to a document ({right})"),
                        ChainOp::Sealed { .. } | ChainOp::Seen | ChainOp::Arrived { .. } | ChainOp::Taken { .. } => String::new(),
                    };
                    last = done.at.min(now).max(last);
                    Ok((last, done.at, self.svc.name_of(people, &done.by)?, text))
                })
                .collect::<Result<_>>()
        })?;
        for link in history_of(self)? {
            out.push((link.created, link.created, link.by, format!("made the link {}", link.id)));
            out.extend(link.opens.into_iter().map(|(at, who)| (at, at, who, format!("opened the link {}", link.id))));
            out.extend(link.ended.map(|at| (at, at, String::new(), format!("the link {} ended", link.id))));
        }
        out.sort_by_key(|(place, ..)| *place);
        Ok(out
            .into_iter()
            .zip(1u64..)
            .map(|((_, at, by, text), number)| Line { number, at, by, text })
            .collect())
    }
}

impl Log<'_> {
    fn key_of(&self, number: u64) -> String {
        format!("l/{}/{number:012}.rec", self.folder)
    }

    fn context(&self, number: u64) -> Vec<u8> {
        format!("space/{}/log/{}/{number}", hex(self.space.id.as_bytes()), self.folder).into_bytes()
    }

    fn load(&self, number: u64) -> Result<Option<(Entry, Vec<u8>, Body)>> {
        let key = self.key_of(number);
        let Some(bytes) = read(self.space.bucket.as_ref(), &key, LINE_LIMIT)? else { return Ok(None) };
        let entry: Entry = serde_json::from_slice(&bytes).map_err(|e| corrupt(&key, e.to_string()))?;
        let raw = unb64(&key, &entry.body)?;
        let body: Body = serde_json::from_slice(&raw).map_err(|e| corrupt(&key, e.to_string()))?;
        if body.v != 1
            || body.space != hex(self.space.id.as_bytes())
            || body.log != self.folder
            || body.number != number
        {
            return Err(corrupt(&key, "it is a line of another log"));
        }
        Ok(Some((entry, raw, body)))
    }

    /// The number of the last line. Numbers have no gaps, so it is found by halving.
    fn last(&self) -> Result<u64> {
        let there = |number: u64| match self.space.bucket.head(&self.key_of(number)) {
            Ok(_) => Ok(true),
            Err(azul_storage::DriveError::NotFound { .. }) => Ok(false),
            Err(e) => Err(e),
        };
        let mut high = 1u64;
        while there(high)? {
            high = high.saturating_mul(2);
        }
        // `low` is there (or 0), `high` is not.
        let mut low = high / 2;
        while high - low > 1 {
            let middle = low + (high - low) / 2;
            if there(middle)? {
                low = middle;
            } else {
                high = middle;
            }
        }
        Ok(low)
    }

    /// Adds a line and answers its number.
    ///
    /// # Errors
    ///
    /// `Denied` for a member that does not write here and for the audit, `InvalidConfig` for a line
    /// that is too long.
    pub fn append(&self, text: &str) -> Result<u64> {
        if self.name == AUDIT {
            return Err(denied("nobody writes the audit: it is read from what was done"));
        }
        if text.len() > LINE_MAX {
            return Err(invalid(format!("a line has at most {LINE_MAX} bytes, this one has {}", text.len())));
        }
        let keys = &self.space.svc.me.keys;
        let mut number = self.last()? + 1;
        for _ in 0..64 {
            let ready = self.space.ready_to_write("a viewer writes no log")?;
            let prev = match number {
                1 => Hash32::ZERO,
                n => match self.load(n - 1)? {
                    // Another device wrote under a newer key: a line under this one would not count.
                    Some((_, _, before)) if before.epoch > ready.epoch => continue,
                    Some((_, raw, _)) => hash32(LINE_HASH, &[&raw]),
                    None => return Err(corrupt("a log", "a line is gone")),
                },
            };
            let sealed = seal("a line of a log", &*line_key(&ready, ready.epoch)?, &self.context(number), text.as_bytes())?;
            let body = Body {
                v: 1,
                space: hex(self.space.id.as_bytes()),
                log: self.folder.clone(),
                number,
                prev: hex(prev.as_bytes()),
                at: now(),
                by: hex(keys.id.as_bytes()),
                epoch: ready.epoch,
                text: b64(&sealed),
            };
            let raw = serde_json::to_vec(&body).map_err(|e| corrupt("a line of a log", e.to_string()))?;
            let entry = Entry { body: b64(&raw), sig: b64(&keys.sign(LINE_DOMAIN, &raw)?) };
            let bytes = serde_json::to_vec(&entry).map_err(|e| corrupt("a line of a log", e.to_string()))?;
            if create(self.space.bucket.as_ref(), &self.key_of(number), &bytes)? {
                return Ok(number);
            }
            number += 1;
        }
        Err(conflict(format!("the log {} (too many devices write it)", self.name)))
    }

    /// The lines from the number `from` on (the first is 1), at most `count` of them.
    ///
    /// # Errors
    ///
    /// `Corrupt` for a line that was changed, `Denied` for a member that does not read.
    pub fn read(&self, from: u64, count: usize) -> Result<Vec<Line>> {
        let from = from.max(1);
        let count = count.min(PAGE_MAX);
        if self.name == AUDIT {
            return Ok(self.space.audit()?.into_iter().filter(|l| l.number >= from).take(count).collect());
        }
        let ready = self.space.ready()?;
        let (mut before, mut reached) = match from {
            1 => (Hash32::ZERO, 0),
            n => match self.load(n - 1)? {
                Some((_, raw, _)) => (hash32(LINE_HASH, &[&raw]), self.reached(n - 1, ready.epoch)?),
                None => return Ok(Vec::new()),
            },
        };
        let mut out = Vec::new();
        for number in from.. {
            if out.len() >= count {
                break;
            }
            let Some((entry, raw, body)) = self.load(number)? else { break };
            let key = self.key_of(number);
            if body.prev != hex(before.as_bytes()) {
                return Err(corrupt(&key, "it does not follow the line before it"));
            }
            before = hash32(LINE_HASH, &[&raw]);
            if body.epoch < reached {
                continue;
            }
            reached = body.epoch;
            let device = DeviceId::from_bytes(id16(&key, &body.by)?);
            let by = self.space.with_chain(|_, people| {
                // A device that is gone now wrote its lines while it was here.
                let known = people.devices.get(&device).ok_or_else(|| corrupt(&key, "an unknown device wrote it"))?;
                known.keys.verify(&key, LINE_DOMAIN, &raw, &unb64(&key, &entry.sig)?)?;
                self.space.svc.name_of(people, &known.member)
            })?;
            let text = unseal(&key, &*line_key(&ready, body.epoch)?, &self.context(number), &unb64(&key, &body.text)?)?;
            let text = String::from_utf8(text.to_vec()).map_err(|_| corrupt(&key, "it is no text"))?;
            out.push(Line { number, at: body.at, by, text });
            self.space.log_reached(&self.folder, (number, reached));
        }
        Ok(out)
    }

    /// The newest epoch among the lines 1 to `number`. Their signatures are checked when they are read;
    /// a line that names an epoch the space does not have yet is none.
    fn reached(&self, number: u64, newest: u32) -> Result<u32> {
        let (from, mut reached) = self.space.log_known(&self.folder).filter(|known| known.0 <= number).unwrap_or((0, 0));
        let mut looked = 0;
        for n in (from + 1..=number).rev() {
            if reached >= newest {
                break;
            }
            if looked == LOOK_BACK_MAX {
                // Not all of them: nothing to remember.
                return Ok(reached);
            }
            looked += 1;
            match self.load(n) {
                Ok(Some((_, _, body))) if body.epoch <= newest => reached = reached.max(body.epoch),
                Ok(_) | Err(azul_storage::DriveError::Corrupt { .. }) => {}
                Err(e) => return Err(e),
            }
        }
        self.space.log_reached(&self.folder, (number, reached));
        Ok(reached)
    }
}

#[cfg(test)]
#[path = "log_test.rs"]
pub(crate) mod log_test;
