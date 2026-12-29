//! The journal: one line per step of a message, written before the next step starts, and the index
//! the program rebuilds from it at every start.
//!
//! ```text
//! {"t":1765300000,"m":"ab12cd34","e":"<jmap id>","h":"<hash8>","s":"sealing","o":"<name>"}
//! ```
//!
//! The lines hold no subject and no address: a mailbox is the first 8 hexadecimal digits of the
//! SHA-256 of its address, a message the id Stalwart gave it and the first 8 digits of the hash of
//! its bytes. Each line is flushed to disk before the program goes on, so a crash between two steps
//! leaves a journal that says where the message was. Steps of a message (`seen`, `sealing`,
//! `sealed`, `verified`) and the end of it (`deleted`, `kept`, `skipped`, `failed`) never go back.
//! Lines of a mailbox (`account`, `baseline`, `cursor`, `bpos`, `bdone`) hold what Stalwart said last.
//!
//! The ids of messages belong to one account of Stalwart. A mailbox that was deleted and made again is a
//! new account whose ids start anew, so an `account` line with another account forgets everything the
//! journal knew of the mailbox: an old `verified` must never stand for a new message with the same id.

use std::{
    collections::{BTreeMap, HashMap, VecDeque},
    fs::{self, File, OpenOptions},
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

/// The name of the journal in the state folder.
pub static FILE_NAME: &str = "journal.jsonl";
/// When the journal is longer than this, the next start-up of a pass rotates it.
pub const DEFAULT_ROTATE_BYTES: u64 = 32 * 1024 * 1024;
/// The longest line that is read; a longer one is damaged.
pub const MAX_LINE_BYTES: usize = 8192;

/// What a line says.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Step {
    /// A new message was noticed.
    Seen,
    /// Its sealed file is being made under the name in `o`.
    Sealing,
    /// The sealed file is in the spool.
    Sealed,
    /// The drive has it and the read-back matched.
    Verified,
    /// Deleted from Stalwart.
    Deleted,
    /// Verified, and the rule says to keep it on the server.
    Kept,
    /// Left alone on purpose (too large); the code says why.
    Skipped,
    /// Given up (the code says why).
    Failed,
    /// A mailbox: what Stalwart's state was at the first look (`v`).
    Baseline,
    /// A mailbox: the state up to which new mail was noticed (`v`).
    Cursor,
    /// A mailbox: how far the old mail of the folder `v` was scanned (`n`).
    Bpos,
    /// A mailbox: the old mail was scanned to its end with nothing new.
    Bdone,
    /// A mailbox: the account of Stalwart its messages belong to (`v`).
    Account,
    /// A mailbox: the storage its copies go to (`v`).
    Drive,
}

impl Step {
    /// Whether nothing happens to the message after this.
    #[must_use]
    pub fn is_end(self) -> bool {
        matches!(
            self,
            Step::Deleted | Step::Kept | Step::Skipped | Step::Failed
        )
    }

    /// Whether the line is about a message (and not about a mailbox).
    #[must_use]
    pub fn is_message(self) -> bool {
        !matches!(
            self,
            Step::Baseline | Step::Cursor | Step::Bpos | Step::Bdone | Step::Account | Step::Drive
        )
    }
}

/// One line.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Event {
    pub t: u64,
    pub m: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub e: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub h: String,
    pub s: Step,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub o: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub c: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub v: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub n: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub b: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub k: Option<bool>,
}

impl Event {
    #[must_use]
    pub fn new(t: u64, mailbox: &str, step: Step) -> Event {
        Event {
            t,
            m: mailbox.to_string(),
            e: String::new(),
            h: String::new(),
            s: step,
            o: None,
            c: None,
            v: None,
            n: None,
            b: None,
            k: None,
        }
    }

    /// For the message with this Stalwart id.
    #[must_use]
    pub fn email(mut self, id: &str) -> Event {
        self.e = id.to_string();
        self
    }

    #[must_use]
    pub fn hash(mut self, hash8: &str) -> Event {
        self.h = hash8.to_string();
        self
    }

    #[must_use]
    pub fn object(mut self, name: &str) -> Event {
        self.o = Some(name.to_string());
        self
    }

    #[must_use]
    pub fn code(mut self, code: &str) -> Event {
        self.c = Some(code.to_string());
        self
    }

    #[must_use]
    pub fn value(mut self, value: &str) -> Event {
        self.v = Some(value.to_string());
        self
    }

    #[must_use]
    pub fn number(mut self, n: u64) -> Event {
        self.n = Some(n);
        self
    }

    /// Marks a message as one that was on the server before the first look.
    #[must_use]
    pub fn old(mut self) -> Event {
        self.b = Some(true);
        self
    }

    /// Marks a message that stays on the server whatever the rule says: it is in a folder of its own
    /// (Sent, a folder the user made), not in the Inbox or the Junk folder, or it is bigger than what the
    /// server would take back.
    #[must_use]
    pub fn stays(mut self) -> Event {
        self.k = Some(true);
        self
    }
}

/// What the journal knows of one message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub step: Step,
    /// On the server before the first look (the backlog rule applies).
    pub backlog: bool,
    /// Copied and never deleted from the server ([`Event::stays`]).
    pub stays: bool,
    pub seen_at: u64,
    pub verified_at: Option<u64>,
    /// The first 8 digits of the hash of the message; empty after its end.
    pub hash: String,
    /// The spool name; `None` after its end.
    pub object: Option<String>,
    /// SHA-256 of the sealed file this program made for the name (`v` of the `sealing` line). The spool belongs
    /// to two programs, so the file that lies there is compared with this. `None`: not sealed yet under this name.
    pub digest: Option<String>,
    /// Why it ended, for `skipped` and `failed`.
    pub code: Option<String>,
}

/// What the journal knows of one mailbox.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MailboxState {
    /// The account of Stalwart the ids below belong to.
    pub account: Option<String>,
    /// The storage that has the copies of the messages below.
    pub drive: Option<String>,
    pub baseline_state: Option<String>,
    pub baseline_at: Option<u64>,
    pub cursor: Option<String>,
    /// Per folder id: how many messages of the old mail were passed.
    pub bpos: BTreeMap<String, u64>,
    pub bdone: bool,
}

/// Messages of a mailbox by where they are.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Counts {
    pub seen: u64,
    pub sealed: u64,
    pub verified: u64,
    pub deleted: u64,
    pub kept: u64,
    pub skipped: u64,
    pub failed: u64,
}

/// Everything the lines say, as of the last line.
#[derive(Debug, Default)]
pub struct Index {
    items: BTreeMap<(String, String), Item>,
    objects: HashMap<String, (String, String)>,
    mailboxes: HashMap<String, MailboxState>,
}

impl Index {
    /// Forgets every message of the mailbox and what was said about it. A sealed file that is on its way
    /// goes on: its ack is one that no message knows.
    fn forget(&mut self, mailbox: &str) {
        let gone: Vec<(String, String)> = self
            .items
            .range((mailbox.to_string(), String::new())..)
            .take_while(|((m, _), _)| m == mailbox)
            .map(|(key, _)| key.clone())
            .collect();
        for key in gone {
            self.items.remove(&key);
        }
        self.objects.retain(|_, (m, _)| m != mailbox);
        self.mailboxes.remove(mailbox);
    }

    fn apply(&mut self, ev: &Event) {
        if matches!(ev.s, Step::Account | Step::Drive) {
            let state = self.mailboxes.get(&ev.m);
            let known = state.and_then(|s| if ev.s == Step::Account { s.account.clone() } else { s.drive.clone() });
            if known.is_some() && known != ev.v {
                // what was copied to another storage is not copied to this one: all of it is old mail now
                let account = state.and_then(|s| s.account.clone()).filter(|_| ev.s == Step::Drive);
                self.forget(&ev.m);
                self.mailboxes.entry(ev.m.clone()).or_default().account = account;
            }
        }
        if !ev.s.is_message() {
            let state = self.mailboxes.entry(ev.m.clone()).or_default();
            match ev.s {
                Step::Account => state.account = ev.v.clone(),
                Step::Drive => state.drive = ev.v.clone(),
                Step::Baseline => {
                    state.baseline_state = ev.v.clone();
                    state.baseline_at = Some(ev.t);
                    state.cursor = ev.v.clone();
                }
                Step::Cursor => state.cursor = ev.v.clone(),
                Step::Bpos => {
                    state
                        .bpos
                        .insert(ev.v.clone().unwrap_or_default(), ev.n.unwrap_or(0));
                }
                _ => state.bdone = true,
            }
            return;
        }
        let key = (ev.m.clone(), ev.e.clone());
        let item = self.items.entry(key.clone()).or_insert_with(|| Item {
            step: Step::Seen,
            backlog: ev.b.unwrap_or(false),
            stays: ev.k.unwrap_or(false),
            seen_at: ev.t,
            verified_at: None,
            hash: String::new(),
            object: None,
            digest: None,
            code: None,
        });
        // a line may add a mark and never takes one away: with one of them the message stays longer
        item.backlog |= ev.b.unwrap_or(false);
        item.stays |= ev.k.unwrap_or(false);
        if item.step == Step::Failed && ev.s == Step::Seen {
            item.step = Step::Seen;
            item.code = None;
        }
        if item.step.is_end() {
            return;
        }
        match ev.s {
            Step::Seen => {}
            Step::Sealing => {
                item.step = Step::Sealing;
                item.hash = ev.h.clone();
                item.digest = ev.v.clone();
                if let Some(name) = &ev.o {
                    item.object = Some(name.clone());
                    self.objects.insert(name.clone(), key);
                }
            }
            Step::Sealed => {
                if item.step != Step::Verified {
                    item.step = Step::Sealed;
                }
            }
            Step::Verified => {
                item.step = Step::Verified;
                item.verified_at.get_or_insert(ev.t);
            }
            _ => {
                item.step = ev.s;
                item.code = ev.c.clone();
                if let Some(name) = item.object.take() {
                    self.objects.remove(&name);
                }
                item.hash.clear();
                item.digest = None;
            }
        }
    }
}

/// The journal file and its index.
#[derive(Debug)]
pub struct Journal {
    path: PathBuf,
    file: Option<File>,
    index: Index,
    bytes: u64,
    /// The size right after the last rotation: the file is not rotated again before it has doubled.
    floor: u64,
    /// Lines of the file that could not be read.
    pub damaged: u64,
    /// The last line of the file has no end (the power went while it was written).
    cut: bool,
}

fn text(e: &std::io::Error) -> String {
    e.to_string()
}

impl Journal {
    /// Opens the journal of the state folder (made if it is not there) and reads it.
    ///
    /// # Errors
    ///
    /// The reason the folder or the file cannot be used.
    pub fn open(state_dir: &Path) -> Result<Journal, String> {
        fs::create_dir_all(state_dir).map_err(|e| text(&e))?;
        let path = state_dir.join(FILE_NAME);
        let mut journal = Journal {
            path,
            file: None,
            index: Index::default(),
            bytes: 0,
            floor: 0,
            damaged: 0,
            cut: false,
        };
        journal.read_all()?;
        Ok(journal)
    }

    fn read_all(&mut self) -> Result<(), String> {
        self.index = Index::default();
        self.damaged = 0;
        self.bytes = 0;
        self.cut = false;
        let file = match File::open(&self.path) {
            Ok(file) => file,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(text(&e)),
        };
        let mut reader = BufReader::new(file);
        let mut line = Vec::new();
        loop {
            line.clear();
            let n = reader.read_until(b'\n', &mut line).map_err(|e| text(&e))?;
            if n == 0 {
                break;
            }
            self.bytes += n as u64;
            self.cut = line.last() != Some(&b'\n');
            if line.len() > MAX_LINE_BYTES {
                self.damaged += 1;
                continue;
            }
            match serde_json::from_slice::<Event>(&line) {
                Ok(ev) => self.index.apply(&ev),
                Err(_) => {
                    if !line.iter().all(u8::is_ascii_whitespace) {
                        self.damaged += 1;
                    }
                }
            }
        }
        Ok(())
    }

    fn handle(&mut self) -> Result<&mut File, String> {
        if self.file.is_none() {
            let mut options = OpenOptions::new();
            options.create(true).append(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            self.file = Some(options.open(&self.path).map_err(|e| text(&e))?);
        }
        self.file.as_mut().ok_or_else(|| "journal".to_string())
    }

    /// Writes the line, flushes it to disk and then changes the index. A line about a message repeats the two
    /// marks that keep it on the server, so that no single lost line makes old mail into new mail.
    ///
    /// # Errors
    ///
    /// The reason the line could not be written; the index is not changed then, and the caller
    /// must not go on to the next step.
    pub fn append(&mut self, ev: &Event) -> Result<(), String> {
        let mut ev = ev.clone();
        if let Some(item) = self.item(&ev.m, &ev.e).filter(|_| ev.s.is_message()) {
            let (old, stays) = (item.backlog, item.stays);
            ev.b = ev.b.or(old.then_some(true));
            ev.k = ev.k.or(stays.then_some(true));
        }
        let mut line = serde_json::to_string(&ev).map_err(|e| e.to_string())?;
        line.push('\n');
        let (cut, bytes) = (self.cut, self.bytes);
        let file = self.handle()?;
        let len = file.metadata().map_or(bytes, |m| m.len());
        if cut || len != bytes {
            // The rest of a cut line would swallow this one: the power went, or a write failed half way because the
            // disk was full.
            line.insert(0, '\n');
        }
        file.write_all(line.as_bytes()).map_err(|e| text(&e))?;
        file.sync_data().map_err(|e| text(&e))?;
        self.cut = false;
        self.bytes = len + line.len() as u64;
        self.index.apply(&ev);
        Ok(())
    }

    /// The bytes of the file now.
    #[must_use]
    pub fn size(&self) -> u64 {
        self.bytes
    }

    /// The message of this mailbox with this id.
    #[must_use]
    pub fn item(&self, mailbox: &str, email: &str) -> Option<&Item> {
        self.index
            .items
            .get(&(mailbox.to_string(), email.to_string()))
    }

    /// The mailbox and message a spool name was given to, while the message is not at its end.
    #[must_use]
    pub fn by_object(&self, name: &str) -> Option<(&str, &str)> {
        self.index
            .objects
            .get(name)
            .map(|(m, e)| (m.as_str(), e.as_str()))
    }

    /// What the journal knows of a mailbox.
    #[must_use]
    pub fn mailbox(&self, mailbox: &str) -> MailboxState {
        self.index
            .mailboxes
            .get(mailbox)
            .cloned()
            .unwrap_or_default()
    }

    /// Up to `limit` messages of the mailbox that are at one of `steps`, oldest id first.
    #[must_use]
    pub fn items_at(&self, mailbox: &str, steps: &[Step], limit: usize) -> Vec<(String, Item)> {
        self.items_where(mailbox, steps, limit, |_| true)
    }

    /// Up to `limit` messages of the mailbox that are at one of `steps` and that `keep` accepts,
    /// oldest id first.
    #[must_use]
    pub fn items_where(
        &self,
        mailbox: &str,
        steps: &[Step],
        limit: usize,
        keep: impl Fn(&Item) -> bool,
    ) -> Vec<(String, Item)> {
        self.index
            .items
            .range((mailbox.to_string(), String::new())..)
            .take_while(|((m, _), _)| m == mailbox)
            .filter(|(_, item)| steps.contains(&item.step) && keep(item))
            .take(limit)
            .map(|((_, e), item)| (e.clone(), item.clone()))
            .collect()
    }

    /// How many messages of the mailbox are where.
    #[must_use]
    pub fn counts(&self, mailbox: &str) -> Counts {
        let mut counts = Counts::default();
        for (_, item) in self
            .index
            .items
            .range((mailbox.to_string(), String::new())..)
            .take_while(|((m, _), _)| m == mailbox)
        {
            match item.step {
                Step::Seen => counts.seen += 1,
                Step::Sealing | Step::Sealed => counts.sealed += 1,
                Step::Verified => counts.verified += 1,
                Step::Deleted => counts.deleted += 1,
                Step::Kept => counts.kept += 1,
                Step::Skipped => counts.skipped += 1,
                _ => counts.failed += 1,
            }
        }
        counts
    }

    /// Of the messages of the mailbox that are `verified` and may be deleted by the rule: how many
    /// arrived after the first look and how many were on the server before it.
    #[must_use]
    pub fn verified_split(&self, mailbox: &str) -> (u64, u64) {
        let mut fresh = 0;
        let mut old = 0;
        for (_, item) in self
            .index
            .items
            .range((mailbox.to_string(), String::new())..)
            .take_while(|((m, _), _)| m == mailbox)
        {
            if item.step == Step::Verified && !item.stays {
                if item.backlog {
                    old += 1;
                } else {
                    fresh += 1;
                }
            }
        }
        (fresh, old)
    }

    /// The oldest `verified_at` among the messages of the mailbox that are `verified`, and the
    /// oldest `seen_at` among those not yet verified.
    #[must_use]
    pub fn oldest(&self, mailbox: &str) -> (Option<u64>, Option<u64>) {
        let mut verified: Option<u64> = None;
        let mut unverified: Option<u64> = None;
        for (_, item) in self
            .index
            .items
            .range((mailbox.to_string(), String::new())..)
            .take_while(|((m, _), _)| m == mailbox)
        {
            match item.step {
                Step::Verified if item.stays => {}
                Step::Verified => {
                    if let Some(at) = item.verified_at {
                        verified = Some(verified.map_or(at, |v| v.min(at)));
                    }
                }
                Step::Seen | Step::Sealing | Step::Sealed => {
                    unverified = Some(unverified.map_or(item.seen_at, |v| v.min(item.seen_at)))
                }
                _ => {}
            }
        }
        (verified, unverified)
    }

    /// When the drive last confirmed a message of the mailbox.
    #[must_use]
    pub fn last_verified(&self, mailbox: &str) -> Option<u64> {
        self.index
            .items
            .range((mailbox.to_string(), String::new())..)
            .take_while(|((m, _), _)| m == mailbox)
            .filter_map(|(_, item)| item.verified_at)
            .max()
    }

    /// The last `count` lines of the file, oldest first.
    ///
    /// # Errors
    ///
    /// The reason the file cannot be read.
    pub fn tail(&self, count: usize) -> Result<Vec<String>, String> {
        let file = match File::open(&self.path) {
            Ok(file) => file,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(text(&e)),
        };
        let mut ring = VecDeque::with_capacity(count.min(1024));
        for line in BufReader::new(file).lines() {
            let line = line.map_err(|e| text(&e))?;
            if ring.len() == count {
                ring.pop_front();
            }
            if count > 0 {
                ring.push_back(line);
            }
        }
        Ok(ring.into_iter().collect())
    }

    /// Starts a new file with what is still needed when the file is over `max_bytes`: the state of
    /// each mailbox and every message that is not deleted. The old file stays as
    /// `journal-<unix>.jsonl` (the log of what happened). A message that is deleted is not on the
    /// server any more, so nothing needs to know it.
    ///
    /// # Errors
    ///
    /// The reason the new file cannot be made; the old one is then still the journal.
    pub fn rotate_if_over(&mut self, max_bytes: u64, now: u64) -> Result<bool, String> {
        if self.bytes <= max_bytes.max(self.floor.saturating_mul(2)) {
            return Ok(false);
        }
        let dir = self
            .path
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_default();
        let fresh = dir.join(format!("{FILE_NAME}.new"));
        let mut lines = Vec::new();
        let mut mailbox_ids: Vec<&String> = self.index.mailboxes.keys().collect();
        mailbox_ids.sort();
        for id in mailbox_ids {
            let state = self.index.mailboxes.get(id).cloned().unwrap_or_default();
            if let Some(v) = &state.account {
                lines.push(Event::new(now, id, Step::Account).value(v));
            }
            if let Some(v) = &state.drive {
                lines.push(Event::new(now, id, Step::Drive).value(v));
            }
            if let Some(v) = &state.baseline_state {
                let mut ev =
                    Event::new(state.baseline_at.unwrap_or(now), id, Step::Baseline).value(v);
                ev.t = state.baseline_at.unwrap_or(now);
                lines.push(ev);
            }
            if let Some(v) = &state.cursor {
                lines.push(Event::new(now, id, Step::Cursor).value(v));
            }
            for (folder, n) in &state.bpos {
                if *n > 0 {
                    lines.push(Event::new(now, id, Step::Bpos).value(folder).number(*n));
                }
            }
            if state.bdone {
                lines.push(Event::new(now, id, Step::Bdone));
            }
        }
        for ((m, e), item) in &self.index.items {
            if item.step == Step::Deleted {
                continue;
            }
            let mut seen = Event::new(item.seen_at, m, Step::Seen).email(e);
            if item.backlog {
                seen = seen.old();
            }
            if item.stays {
                seen = seen.stays();
            }
            lines.push(seen);
            if matches!(item.step, Step::Sealing | Step::Sealed | Step::Verified) {
                let mut ev = Event::new(item.seen_at, m, Step::Sealing)
                    .email(e)
                    .hash(&item.hash);
                if let Some(name) = &item.object {
                    ev = ev.object(name);
                }
                if let Some(digest) = &item.digest {
                    ev = ev.value(digest);
                }
                lines.push(ev);
            }
            if item.step != Step::Seen && item.step != Step::Sealing {
                let at = if item.step == Step::Verified {
                    item.verified_at.unwrap_or(now)
                } else {
                    item.seen_at
                };
                let mut ev = Event::new(at, m, item.step).email(e);
                if item.step.is_end() {
                    if let Some(code) = &item.code {
                        ev = ev.code(code);
                    }
                }
                lines.push(ev);
            }
        }
        {
            let mut options = OpenOptions::new();
            options.create(true).write(true).truncate(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            let mut out = options.open(&fresh).map_err(|e| text(&e))?;
            for ev in &lines {
                let mut line = serde_json::to_string(ev).map_err(|e| e.to_string())?;
                line.push('\n');
                out.write_all(line.as_bytes()).map_err(|e| text(&e))?;
            }
            out.sync_all().map_err(|e| text(&e))?;
        }
        self.file = None;
        let old = dir.join(format!("journal-{now}.jsonl"));
        fs::rename(&self.path, &old).map_err(|e| text(&e))?;
        fs::rename(&fresh, &self.path).map_err(|e| text(&e))?;
        self.read_all()?;
        self.floor = self.bytes;
        Ok(true)
    }
}
