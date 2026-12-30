//! What the servers of a site learn from visitors and must agree on: who signed out, and the passkeys. A file of lines beside the access
//! file, one fact on each; the facts of two servers are joined by taking them all ([`Journal::merge`]), in any order and as often as wanted,
//! so there is no leader and nothing to resolve.
//!
//! ```text
//! azproxy-visitors 1
//! out SESSION TIME UNTIL     this session has ended; it would have ended by itself at UNTIL
//! every TIME                 every session of everybody that began at TIME or before has ended: the owner signed everybody out
//! all PERSON TIME            every session of the person that began at TIME or before has ended
//! key CREDENTIAL PERSON KEY TIME INVITE NAME
//! gone CREDENTIAL PERSON TIME   the passkey was removed
//! used INVITE TIME           the invitation was used
//! ```
//!
//! No name, no address and no password is in it: a person is the id that the site gives them.
//!
//! Every list has a cap, and a visitor cannot fill one for the others: what a person may add is counted ([`super::throttle`]), an entry goes
//! when it says nothing any more, and the end of single sessions does not use the room for the end of all sessions of a person. The caps
//! together stay under [`MOST_BYTES`], so a file that was written can be read again (a test adds them up).

use std::{
    collections::{BTreeMap, HashMap},
    path::PathBuf,
};

use azdrive_cli::tools::{
    exit::{self, Failure},
    perm,
};
use azlin_sdt::text::{hex, plain_words, unhex_vec};

use super::access::MAX_SESSION_HOURS;
use crate::store::Store;

/// The first line of the file.
pub const HEADER: &str = "azproxy-visitors 1";
/// The most ends of single sessions that are kept at once.
pub const MOST_SESSIONS: usize = 40_000;
/// The most people whose sessions have all been ended.
pub const MOST_PEOPLE: usize = 20_000;
/// The most passkeys of a site.
pub const MOST_KEYS: usize = 20_000;
/// The most passkeys of one person.
pub const MOST_KEYS_EACH: usize = 10;
/// The most passkeys of one person with the ones that were removed in the last [`GONE_SECONDS`].
pub const MOST_KEYS_EVER: usize = 40;
/// The most removed passkeys and used invitations that are remembered, each.
pub const MOST_GONE: usize = 20_000;
/// How long a removed passkey is remembered (400 days): a server that was off for less learns of it before it is forgotten.
pub const GONE_SECONDS: u64 = 400 * 86_400;
/// The most bytes of the file, and of what a peer hands over.
pub const MOST_BYTES: u64 = 64 * 1024 * 1024;
/// The longest id of a credential, in bytes (WebAuthn allows 1023; authenticators make 16 to 128).
pub const MOST_CREDENTIAL: usize = 255;
/// The longest id of a person, a session or an invitation. The ones that are made here have 32 characters.
const MOST_WORD: usize = 64;
/// The longest name of a device, in bytes.
const MOST_NAME: usize = 60;

/// The longest public key that is kept: the SubjectPublicKeyInfo of an RSA key of 3072 bits has 422 bytes, the ones that are made have 91
/// (ES256) and 294 (RS256).
pub const MOST_KEY: usize = 430;

/// One passkey: the public key only.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Passkey {
    pub subject: String,
    /// The SubjectPublicKeyInfo of the key.
    pub public: Vec<u8>,
    pub made: u64,
    /// The invitation it was made with, or `-`.
    pub invite: String,
    /// What the visitor calls the device.
    pub name: String,
}

/// The facts.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Journal {
    /// The time up to which every session of everybody has ended, 0 for none.
    everybody: u64,
    /// Session: when it was ended, and when it would have ended.
    sessions: HashMap<String, (u64, u64)>,
    /// Person: the time up to which every session has ended.
    people: HashMap<String, u64>,
    keys: BTreeMap<Vec<u8>, Passkey>,
    /// Credential: the person, and when it was removed.
    gone: BTreeMap<Vec<u8>, (String, u64)>,
    used: BTreeMap<String, u64>,
}

/// A word of the file: an id that has no space in it.
fn word(text: &str) -> bool {
    !text.is_empty() && text.len() <= MOST_WORD && text.bytes().all(|b| b.is_ascii_graphic())
}

/// Puts `value` under `key` when it is there already or when there is room.
fn put<K: Ord, V>(map: &mut BTreeMap<K, V>, key: K, value: V, most: usize) -> bool {
    let room = map.len() < most || map.contains_key(&key);
    if room {
        map.insert(key, value);
    }
    room
}

impl Journal {
    /// Whether the session `session` of the person `subject`, which began at `began`, has been ended.
    #[must_use]
    pub fn is_out(&self, session: &str, subject: &str, began: u64) -> bool {
        self.sessions.contains_key(session) || (self.everybody > 0 && began <= self.everybody) || self.people.get(subject).is_some_and(|time| began <= *time)
    }

    /// Ends every session of everybody that began at `time` or before.
    pub fn end_everybody(&mut self, time: u64) {
        self.everybody = self.everybody.max(time);
    }

    /// Ends one session that would have ended at `until`. `false` when there is no room: it is not ended then.
    pub fn end_session(&mut self, session: &str, time: u64, until: u64, now: u64) -> bool {
        if !word(session) {
            return false;
        }
        if self.sessions.len() >= MOST_SESSIONS && !self.sessions.contains_key(session) {
            self.prune(now);
            if self.sessions.len() >= MOST_SESSIONS {
                return false;
            }
        }
        // No session is longer than the longest there may be, whatever a peer says.
        let until = until.min(now.saturating_add(MAX_SESSION_HOURS * 3_600));
        let held = self.sessions.entry(session.to_string()).or_insert((time, until));
        *held = (held.0.min(time), held.1.max(until));
        true
    }

    /// Ends every session of a person that began at `time` or before. `false` when there is no room: they are not ended then.
    pub fn end_person(&mut self, subject: &str, time: u64, now: u64) -> bool {
        if !word(subject) {
            return false;
        }
        if self.people.len() >= MOST_PEOPLE && !self.people.contains_key(subject) {
            self.prune(now);
            if self.people.len() >= MOST_PEOPLE {
                return false;
            }
        }
        let held = self.people.entry(subject.to_string()).or_insert(0);
        *held = (*held).max(time);
        true
    }

    /// Drops what says nothing any more: ends of sessions that have run out, and passkeys and invitations that are long gone.
    pub fn prune(&mut self, now: u64) {
        self.sessions.retain(|_, (_, until)| *until > now);
        self.people.retain(|_, time| time.saturating_add(MAX_SESSION_HOURS * 3_600) >= now);
        if self.everybody.saturating_add(MAX_SESSION_HOURS * 3_600) < now {
            self.everybody = 0;
        }
        self.gone.retain(|_, (_, time)| time.saturating_add(GONE_SECONDS) >= now);
        self.used.retain(|_, time| time.saturating_add(GONE_SECONDS) >= now);
    }

    #[must_use]
    pub fn passkey(&self, credential: &[u8]) -> Option<&Passkey> {
        self.keys.get(credential)
    }

    /// The passkeys of a person.
    pub fn passkeys_of<'a>(&'a self, subject: &'a str) -> impl Iterator<Item = (&'a [u8], &'a Passkey)> {
        self.keys.iter().filter(move |(_, key)| key.subject == subject).map(|(id, key)| (id.as_slice(), key))
    }

    /// Every passkey of the site.
    pub fn passkeys(&self) -> impl Iterator<Item = (&[u8], &Passkey)> {
        self.keys.iter().map(|(id, key)| (id.as_slice(), key))
    }

    /// Whether an invitation has been used.
    #[must_use]
    pub fn invite_used(&self, invite: &str) -> bool {
        self.used.contains_key(invite)
    }

    /// Adds a passkey, and notes the invitation that it was made with as used.
    ///
    /// # Errors
    ///
    /// A code: `passkey-known` for a credential that is or was there (its key is never replaced), `passkey-limit` over a cap, `passkey-form`,
    /// `invite-old` for an invitation that was used.
    pub fn add_passkey(&mut self, credential: &[u8], mut key: Passkey, now: u64) -> Result<(), &'static str> {
        if credential.is_empty() || credential.len() > MOST_CREDENTIAL || key.public.is_empty() || key.public.len() > MOST_KEY || !word(&key.subject) || !word(&key.invite) {
            return Err("passkey-form");
        }
        if key.invite != "-" && self.invite_used(&key.invite) {
            return Err("invite-old");
        }
        if self.keys.contains_key(credential) || self.gone.contains_key(credential) {
            return Err("passkey-known");
        }
        self.prune(now);
        let live = self.passkeys_of(&key.subject).count();
        let ever = live + self.gone.values().filter(|(subject, _)| *subject == key.subject).count();
        if self.keys.len() >= MOST_KEYS || (key.invite != "-" && self.used.len() >= MOST_GONE) || live >= MOST_KEYS_EACH || ever >= MOST_KEYS_EVER {
            return Err("passkey-limit");
        }
        key.name = plain_words(&key.name, MOST_NAME);
        if key.invite != "-" {
            self.used.insert(key.invite.clone(), now);
        }
        self.keys.insert(credential.to_vec(), key);
        Ok(())
    }

    /// Removes a passkey of a person, never the last one.
    ///
    /// # Errors
    ///
    /// A code: `passkey-unknown`, `passkey-last`, `passkey-limit` when no more removals can be remembered.
    pub fn remove_passkey(&mut self, credential: &[u8], subject: &str, now: u64) -> Result<(), &'static str> {
        if self.passkey(credential).is_none_or(|key| key.subject != subject) {
            return Err("passkey-unknown");
        }
        if self.passkeys_of(subject).count() < 2 {
            return Err("passkey-last");
        }
        self.prune(now);
        // A removal that is not remembered would come back from a peer.
        if !put(&mut self.gone, credential.to_vec(), (subject.to_string(), now), MOST_GONE) {
            return Err("passkey-limit");
        }
        self.keys.remove(credential);
        Ok(())
    }

    /// Removes every passkey of a person and ends each of their sessions: for the owner of the site, when a device is lost or somebody has left. Returns how
    /// many passkeys went. None is no refusal: another server of the site may have told this one a moment ago.
    ///
    /// # Errors
    ///
    /// `passkey-limit` when no more can be remembered.
    pub fn remove_person(&mut self, subject: &str, now: u64) -> Result<usize, &'static str> {
        let theirs: Vec<Vec<u8>> = self.passkeys_of(subject).map(|(id, _)| id.to_vec()).collect();
        self.prune(now);
        if self.gone.len() + theirs.len() > MOST_GONE || !self.end_person(subject, now, now) {
            return Err("passkey-limit");
        }
        for id in &theirs {
            self.keys.remove(id);
            self.gone.insert(id.clone(), (subject.to_string(), now));
        }
        Ok(theirs.len())
    }

    /// Takes every fact of `other`. Returns whether anything was new. A credential that both know keeps the key that was made first (and,
    /// for the same time, the smaller one), so every server ends with the same.
    pub fn merge(&mut self, other: &Journal, now: u64) -> bool {
        let before = self.clone();
        for (session, (time, until)) in &other.sessions {
            if *until > now {
                self.end_session(session, *time, *until, now);
            }
        }
        // A time in the future would end sessions that have not begun: a clock that is wrong does not get to do that.
        self.end_everybody(other.everybody.min(now));
        for (subject, time) in &other.people {
            self.end_person(subject, (*time).min(now), now);
        }
        for (id, (subject, time)) in &other.gone {
            let time = self.gone.get(id).map_or(*time, |(_, held)| (*held).min(*time));
            put(&mut self.gone, id.clone(), (subject.clone(), time), MOST_GONE);
        }
        for (invite, time) in &other.used {
            let time = self.used.get(invite).map_or(*time, |held| (*held).min(*time));
            put(&mut self.used, invite.clone(), time, MOST_GONE);
        }
        for (id, key) in &other.keys {
            if self.keys.get(id).is_none_or(|held| (key.made, &key.public) < (held.made, &held.public)) {
                put(&mut self.keys, id.clone(), key.clone(), MOST_KEYS);
            }
        }
        let gone = &self.gone;
        self.keys.retain(|id, _| !gone.contains_key(id));
        self.settle_invitations(now);
        self.prune(now);
        *self != before
    }

    /// An invitation that was used on two servers before they heard of each other made two passkeys: the first one stays, by the rule for one
    /// credential, and the other one goes with its sessions. So every server ends with the same one.
    fn settle_invitations(&mut self, now: u64) {
        let mut first: BTreeMap<&str, (u64, &Vec<u8>, &Vec<u8>)> = BTreeMap::new();
        for (id, key) in self.keys.iter().filter(|(_, key)| key.invite != "-") {
            let rank = (key.made, &key.public, id);
            let held = first.entry(&key.invite).or_insert(rank);
            *held = (*held).min(rank);
        }
        let late: Vec<(Vec<u8>, String)> = self.keys.iter().filter(|(id, key)| first.get(key.invite.as_str()).is_some_and(|(_, _, held)| held != id)).map(|(id, key)| (id.clone(), key.subject.clone())).collect();
        for (id, subject) in late {
            self.keys.remove(&id);
            put(&mut self.gone, id, (subject.clone(), now), MOST_GONE);
            if self.passkeys_of(&subject).next().is_none() {
                self.end_person(&subject, now, now);
            }
        }
    }

    /// The text of the file.
    #[must_use]
    pub fn to_text(&self) -> String {
        let mut text = format!("{HEADER}\n");
        if self.everybody > 0 {
            text.push_str(&format!("every {}\n", self.everybody));
        }
        let mut sessions: Vec<_> = self.sessions.iter().collect();
        sessions.sort_unstable();
        for (session, (time, until)) in sessions {
            text.push_str(&format!("out {session} {time} {until}\n"));
        }
        let mut people: Vec<_> = self.people.iter().collect();
        people.sort_unstable();
        for (subject, time) in people {
            text.push_str(&format!("all {subject} {time}\n"));
        }
        for (id, key) in &self.keys {
            text.push_str(&format!("key {} {} {} {} {} {}\n", hex(id), key.subject, hex(&key.public), key.made, key.invite, key.name));
        }
        for (id, (subject, time)) in &self.gone {
            text.push_str(&format!("gone {} {subject} {time}\n", hex(id)));
        }
        for (invite, time) in &self.used {
            text.push_str(&format!("used {invite} {time}\n"));
        }
        text
    }

    /// Reads the text of a file.
    ///
    /// # Errors
    ///
    /// The number of the first line that is not readable.
    pub fn parse(text: &str) -> Result<Journal, String> {
        let mut lines = text.lines();
        if lines.next() != Some(HEADER) {
            return Err("the first line is not the one of a list of visitors".to_string());
        }
        let mut journal = Journal::default();
        for (at, line) in lines.enumerate() {
            journal.read(line).ok_or_else(|| format!("line {} is not readable", at + 2))?;
        }
        Ok(journal)
    }

    fn read(&mut self, line: &str) -> Option<()> {
        let (kind, rest) = line.split_once(' ')?;
        let id_of = |text: &str| unhex_vec(text).filter(|id| !id.is_empty() && id.len() <= MOST_CREDENTIAL);
        let room = match kind {
            "key" => {
                let mut parts = rest.splitn(6, ' ');
                let mut next = || parts.next();
                let (id, subject, public, made, invite) = (id_of(next()?)?, next()?, unhex_vec(next()?).filter(|key| !key.is_empty() && key.len() <= MOST_KEY)?, next()?.parse().ok()?, next()?);
                let name = plain_words(next().unwrap_or(""), MOST_NAME);
                if !word(subject) || !word(invite) {
                    return None;
                }
                put(&mut self.keys, id, Passkey { subject: subject.to_string(), public, made, invite: invite.to_string(), name }, MOST_KEYS)
            }
            _ => match (kind, rest.split(' ').collect::<Vec<_>>().as_slice()) {
                ("out", [session, time, until]) if word(session) => {
                    let value = (time.parse().ok()?, until.parse().ok()?);
                    self.sessions.len() < MOST_SESSIONS && self.sessions.insert((*session).to_string(), value).is_none()
                }
                ("every", [time]) => {
                    let twice = self.everybody > 0;
                    self.everybody = time.parse().ok()?;
                    !twice
                }
                ("all", [subject, time]) if word(subject) => {
                    let time = time.parse().ok()?;
                    self.people.len() < MOST_PEOPLE && self.people.insert((*subject).to_string(), time).is_none()
                }
                ("gone", [id, subject, time]) if word(subject) => put(&mut self.gone, id_of(id)?, ((*subject).to_string(), time.parse().ok()?), MOST_GONE),
                ("used", [invite, time]) if word(invite) => put(&mut self.used, (*invite).to_string(), time.parse().ok()?, MOST_GONE),
                _ => return None,
            },
        };
        // More lines than there may be, or one twice: this program did not write the file.
        room.then_some(())
    }
}

/// The file of the site whose folder is `site`.
#[must_use]
pub fn file(site: &Store) -> PathBuf {
    site.root().join("visitor").join("visitors.txt")
}

/// The facts on the disk; none when there is no file.
///
/// # Errors
///
/// A failure for a file that cannot be read or is damaged: sign-outs are never forgotten silently.
pub fn load(site: &Store) -> Result<Journal, Failure> {
    let path = file(site);
    match std::fs::symlink_metadata(&path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Journal::default()),
        Err(error) => return Err(Failure::io(&path.display().to_string(), &error)),
        Ok(_) => {}
    }
    let bytes = perm::read_capped(&path, MOST_BYTES)?;
    let text = String::from_utf8(bytes).map_err(|_| Failure::config("visitors", format!("{} is no text", path.display())))?;
    Journal::parse(&text).map_err(|why| Failure::config("visitors", format!("{}: {why}", path.display())))
}

/// Changes the facts on the disk under a lock: they are read, `change` is made, and they are written when something is new. The proxy and
/// the round with the peers both write here, so neither ever writes over a fact of the other.
///
/// # Errors
///
/// A failure of the disk or of a damaged file. The refusal of `change` is the inner error, and nothing is written then.
pub fn update<T>(site: &Store, change: impl FnOnce(&mut Journal) -> Result<T, &'static str>) -> Result<(Result<T, &'static str>, Journal), Failure> {
    let path = file(site);
    if let Some(folder) = path.parent() {
        perm::make_private_dir(folder)?;
    }
    let _lock = azlin_sdt::filelock::hold(&azlin_sdt::filelock::beside(&path)).map_err(|error| Failure::new(exit::IO, "io", error.detail.clone()))?;
    let before = load(site)?;
    let mut after = before.clone();
    let done = change(&mut after);
    if done.is_err() {
        return Ok((done, before));
    }
    if after != before {
        let text = after.to_text();
        if text.len() as u64 > MOST_BYTES {
            return Err(Failure::new(exit::REFUSED, "visitors-limit", format!("the list of sign-outs and passkeys would be over {MOST_BYTES} bytes and is left as it was")));
        }
        perm::write_file(&path, text.as_bytes(), 0o600, true)?;
    }
    Ok((done, after))
}

/// Joins the facts of a peer into the ones on the disk. Returns whether something was new.
///
/// # Errors
///
/// As [`update`].
pub fn join(site: &Store, theirs: &Journal, now: u64) -> Result<bool, Failure> {
    update(site, |journal| Ok(journal.merge(theirs, now))).map(|(new, _)| new.unwrap_or(false))
}

/// Notes that the owner signed everybody out at `time`, by the clock of the owner's computer.
///
/// # Errors
///
/// As [`update`].
pub fn end_everybody(site: &Store, time: u64, now: u64) -> Result<(), Failure> {
    update(site, |journal| {
        journal.end_everybody(time.min(now));
        Ok(())
    })
    .map(|(_, _)| ())
}

#[cfg(test)]
#[path = "journal_test.rs"]
mod tests;
