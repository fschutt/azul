//! The folder of the watch on one server: what the servers of the network said, and how the owner signed that each is meant to be.
//!
//! ```text
//! baselines/ID.json     how the server ID is meant to be, signed by the owner; the newest one
//! expected/NUMBER.json  a change of this server that the owner announced, and when it was over
//! heard/ID.json         the last sign of life of the server ID, and when it came
//! alerts/NAME.json      an alert, signed by its server, and when it came
//! numbers/ID.json       which alerts of the server ID were here ([`crate::numbers`])
//! seen/NAME             a person has looked at this alert
//! own/                  what the watch of this server remembers ([`crate::watch`])
//! ```
//!
//! The listener of the program answers the other servers from here ([`Desk::answer`]), the watch is a process of its own; they share the folder only.

use std::{
    collections::BTreeMap,
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

use azlin_mesh::Id;
use azul_crypto::sig::VerifyKeys;
use serde::{de::DeserializeOwned, Deserialize, Serialize};

use crate::{
    alert::{Alert, Weight, What},
    numbers::{At, How, Line, More, Numbers, Order, Short, Turn},
    room::Room,
    signed::{Ask, Baseline, Beat, Expected, NotTaken, Over, Signed, MOST_AHEAD_MS},
};

/// The most bytes of a question or an answer between two servers.
pub const MOST_WORDS: usize = 1 << 20;
/// How long one waits for the other process that writes down an alert of the same server.
const LOCK_WAIT: Duration = Duration::from_secs(2);
/// The announced changes that are kept.
const MOST_EXPECTED: usize = 64;
/// An announcement still explains what the watch sees in this time after its end: the last file of an install lies there before the watch has looked at it,
/// and a watch that the install started again reads the whole server first.
pub(crate) const STILL_SEEN_MS: u64 = 20_000;

/// What a server asks another one.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "kebab-case")]
pub enum Question {
    Beat { signed: Signed },
    Alert { signed: Signed },
    /// Keep this: the owner signed it.
    Baseline { signed: Signed },
    Expected { signed: Signed },
    /// The change that the owner announced is done.
    Over { signed: Signed },
    /// How are you now? Only for the owner, who signs the question and then the state.
    State { signed: Signed },
    #[serde(other)]
    NotKnown,
}

/// How a server is now, as it says.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct State {
    pub at_ms: u64,
    /// Whether all folders were looked through since the start.
    pub is_whole: bool,
    pub items: crate::item::Items,
    /// What found no place among the items.
    pub left_out: Vec<crate::alert::LeftOut>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "kebab-case")]
pub enum Reply {
    Taken,
    State { state: State },
    /// No watch runs there.
    NoWatch,
    Refused { why: NotTaken },
    #[serde(other)]
    NotKnown,
}

/// Something that came, and when, by the clock of this server.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Came {
    came_ms: u64,
    order: Order,
    signed: Signed,
}

/// An alert that was taken: its name here and on every other server, and what became of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Took {
    pub name: String,
    pub how: How,
}

/// An alert that is here.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Kept {
    /// Its name here and on every other server.
    pub id: String,
    pub came_ms: u64,
    pub order: Order,
    pub alert: Alert,
    pub is_seen: bool,
    /// The alerts that this one stands for, when it is one of a line.
    pub line: Option<Line>,
}

/// An announcement as it is kept here. It stays until its time is over, also when it ended before: whoever gives it once more does not begin it again.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Announced {
    signed: Signed,
    /// When the owner said that the change is done, by the clock of this server.
    over_ms: Option<u64>,
}

/// What the numbers need of an alert.
fn short_of(alert: &Alert, came_ms: u64) -> Short {
    Short { at: At { boot: alert.boot, number: alert.number }, room: Room::of(&alert.what), weight: alert.weight(), came_ms, line: alert.line(), maker: alert.what.maker() }
}

/// Who is in the network now: the id of each server and its name.
pub type Members = Arc<dyn Fn() -> Result<BTreeMap<String, String>, String> + Send + Sync>;

/// The folder, for one server of one network.
#[derive(Clone)]
pub struct Desk {
    folder: PathBuf,
    network: String,
    own: String,
    owner: VerifyKeys,
    members: Members,
}

/// Writes a file whole or not at all, for this account only.
pub(crate) fn write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)?;
    }
    let half = path.with_extension(format!("{}.half", std::process::id()));
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(&half).and_then(|mut file| file.write_all(bytes)).and_then(|()| fs::rename(&half, path)).inspect_err(|_| {
        // drop: the error of the write is the one that counts, and the next write uses the same name again
        let _ = fs::remove_file(&half);
    })
}

pub(crate) fn write_json<T: Serialize>(path: &Path, value: &T) -> std::io::Result<()> {
    write(path, &serde_json::to_vec(value)?)
}

pub(crate) fn read_json<T: DeserializeOwned>(path: &Path) -> Option<T> {
    let mut bytes = Vec::new();
    fs::File::open(path).ok()?.take(4 << 20).read_to_end(&mut bytes).ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// The names of the files `NAME.json` in a folder, in their order.
fn names(folder: &Path) -> Vec<String> {
    let mut out: Vec<String> = fs::read_dir(folder).into_iter().flatten().flatten().filter_map(|entry| entry.file_name().to_str()?.strip_suffix(".json").map(str::to_string)).collect();
    out.sort();
    out
}

/// Whether `id` can be the name of a file here: it came from a person or from another server.
fn is_name(id: &str) -> bool {
    !id.is_empty() && id.len() <= 128 && id.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
}

impl Desk {
    #[must_use]
    pub fn new(folder: &Path, network: &str, own: &Id, owner: VerifyKeys, members: Members) -> Desk {
        Desk { folder: folder.to_path_buf(), network: network.to_string(), own: own.to_string(), owner, members }
    }

    #[must_use]
    pub fn own(&self) -> &str {
        &self.own
    }

    #[must_use]
    pub fn network(&self) -> &str {
        &self.network
    }

    /// The folder of what the watch remembers.
    #[must_use]
    pub fn own_folder(&self) -> PathBuf {
        self.folder.join("own")
    }

    /// The servers of the network, by id.
    ///
    /// # Errors
    ///
    /// Why the list cannot be read.
    pub fn members(&self) -> Result<BTreeMap<String, String>, String> {
        (self.members)()
    }

    fn check(&self, server: &str, network: &str) -> Result<(), NotTaken> {
        if network != self.network {
            return Err(NotTaken::OtherNetwork);
        }
        if !self.members().is_ok_and(|members| members.contains_key(server)) {
            return Err(NotTaken::NotAMember);
        }
        Ok(())
    }

    /// The answer to a question of another server. `from` is who the link proved it to be.
    #[must_use]
    pub fn answer(&self, from: &Id, words: &[u8], now_ms: u64) -> Vec<u8> {
        let reply = match serde_json::from_slice(words) {
            Err(_) => Reply::Refused { why: NotTaken::Malformed },
            Ok(question) => self.reply(&from.to_string(), &question, now_ms),
        };
        serde_json::to_vec(&reply).unwrap_or_default()
    }

    /// The answer to a question that was asked on this server itself.
    #[must_use]
    pub fn answer_here(&self, words: &[u8], now_ms: u64) -> Vec<u8> {
        let reply = serde_json::from_slice(words).map_or(Reply::Refused { why: NotTaken::Malformed }, |question| self.reply(&self.own, &question, now_ms));
        serde_json::to_vec(&reply).unwrap_or_default()
    }

    fn check_ask(&self, signed: &Signed, now_ms: u64) -> Result<(), NotTaken> {
        let ask: Ask = signed.by_owner(&self.owner)?;
        if ask.server != self.own {
            return Err(NotTaken::OtherServer);
        }
        if ask.network != self.network {
            return Err(NotTaken::OtherNetwork);
        }
        if ask.at_ms.abs_diff(now_ms) > 300_000 {
            return Err(NotTaken::Time);
        }
        Ok(())
    }

    fn reply(&self, from: &str, question: &Question, now_ms: u64) -> Reply {
        let taken = match question {
            Question::Beat { signed } => self.take_beat(from, signed, now_ms),
            Question::Alert { signed } => self.take_alert(signed, now_ms).map(|_| ()),
            Question::Baseline { signed } => self.take_baseline(signed).map(|_| ()),
            Question::Expected { signed } => self.take_expected(signed, now_ms),
            Question::Over { signed } => self.take_over(signed, now_ms),
            Question::State { signed } => match self.check_ask(signed, now_ms) {
                Ok(()) => return self.state().map_or(Reply::NoWatch, |state| Reply::State { state }),
                Err(why) => Err(why),
            },
            Question::NotKnown => return Reply::NotKnown,
        };
        match taken {
            Ok(()) => Reply::Taken,
            Err(why) => Reply::Refused { why },
        }
    }

    // ---------------------------------------------------------------------------------------------------------------
    // signs of life

    /// A heartbeat is accepted only from the server itself, over its own connection: a forwarded one could be old.
    fn take_beat(&self, from: &str, signed: &Signed, now_ms: u64) -> Result<(), NotTaken> {
        let (id, beat) = signed.by_server::<Beat>()?;
        let id = id.to_string();
        if id != from || beat.server != id {
            return Err(NotTaken::OtherServer);
        }
        self.check(&id, &beat.network)?;
        // an old one again, while the watch of the server is stopped
        if self.last_beat(&id).is_some_and(|(_, last)| last.boot == beat.boot && beat.number <= last.number || beat.at_ms < last.at_ms) {
            return Err(NotTaken::Old);
        }
        write_json(&self.folder.join("heard").join(format!("{id}.json")), &Came { came_ms: now_ms, order: Order::InTurn, signed: signed.clone() }).map_err(|_| NotTaken::Disk)
    }

    /// The last sign of life of a server, and when it came.
    #[must_use]
    pub fn last_beat(&self, server: &str) -> Option<(u64, Beat)> {
        let came: Came = is_name(server).then(|| read_json(&self.folder.join("heard").join(format!("{server}.json"))))??;
        Some((came.came_ms, came.signed.read()?))
    }

    // ---------------------------------------------------------------------------------------------------------------
    // how a server is meant to be

    /// Keeps a baseline of any server of the network when the owner signed it and it is newer.
    ///
    /// # Errors
    ///
    /// Why it is not taken.
    pub fn take_baseline(&self, signed: &Signed) -> Result<Baseline, NotTaken> {
        let baseline: Baseline = signed.by_owner(&self.owner)?;
        self.check(&baseline.server, &baseline.network)?;
        if self.baseline(&baseline.server).is_some_and(|held| held.serial >= baseline.serial && held != baseline) {
            return Err(NotTaken::Old);
        }
        write_json(&self.folder.join("baselines").join(format!("{}.json", baseline.server)), signed).map_err(|_| NotTaken::Disk)?;
        Ok(baseline)
    }

    /// How the server is meant to be. The signature is checked each time: the folder is open to whoever broke in.
    #[must_use]
    pub fn baseline(&self, server: &str) -> Option<Baseline> {
        let signed: Signed = is_name(server).then(|| read_json(&self.baseline_file(server)))??;
        signed.by_owner::<Baseline>(&self.owner).ok().filter(|baseline| baseline.server == server && baseline.network == self.network)
    }

    #[must_use]
    pub fn baseline_file(&self, server: &str) -> PathBuf {
        self.folder.join("baselines").join(format!("{server}.json"))
    }

    fn take_expected(&self, signed: &Signed, now_ms: u64) -> Result<(), NotTaken> {
        let expected = self.open_expected(signed, now_ms)?;
        let folder = self.folder.join("expected");
        for name in names(&folder) {
            let path = folder.join(format!("{name}.json"));
            if read_json::<Announced>(&path).is_none_or(|held| self.open_expected(&held.signed, now_ms).is_err()) {
                // drop: one that stays is over all the same
                let _ = fs::remove_file(path);
            }
        }
        let path = folder.join(format!("{}.json", expected.number));
        if let Some(held) = read_json::<Announced>(&path) {
            // the same one again does not begin again, and another one needs a number of its own
            return if held.signed == *signed { Ok(()) } else { Err(NotTaken::Old) };
        }
        if names(&folder).len() >= MOST_EXPECTED {
            return Err(NotTaken::TooLong);
        }
        write_json(&path, &Announced { signed: signed.clone(), over_ms: None }).map_err(|_| NotTaken::Disk)
    }

    /// The owner's computer says so when the install or the update has ended: what changes later is no part of it.
    fn take_over(&self, signed: &Signed, now_ms: u64) -> Result<(), NotTaken> {
        let over: Over = signed.by_owner(&self.owner)?;
        if over.server != self.own {
            return Err(NotTaken::OtherServer);
        }
        if over.network != self.network {
            return Err(NotTaken::OtherNetwork);
        }
        let path = self.folder.join("expected").join(format!("{}.json", over.number));
        match read_json::<Announced>(&path) {
            Some(Announced { signed, over_ms: None }) => write_json(&path, &Announced { signed, over_ms: Some(now_ms) }).map_err(|_| NotTaken::Disk),
            // it ended before, or its time is over
            Some(Announced { over_ms: Some(_), .. }) | None => Ok(()),
        }
    }

    fn open_expected(&self, signed: &Signed, now_ms: u64) -> Result<Expected, NotTaken> {
        let expected: Expected = signed.by_owner(&self.owner)?;
        if expected.server != self.own {
            return Err(NotTaken::OtherServer);
        }
        if expected.network != self.network {
            return Err(NotTaken::OtherNetwork);
        }
        let is_short = expected.until_ms.checked_sub(expected.from_ms).is_some_and(|time| time <= MOST_AHEAD_MS);
        // the clocks of two computers differ
        if !is_short || expected.until_ms < now_ms || expected.from_ms > now_ms + 60_000 {
            return Err(NotTaken::Time);
        }
        Ok(expected)
    }

    /// The changes that the owner announced and that are not over: neither their time, nor what they were announced for.
    #[must_use]
    pub fn expected(&self, now_ms: u64) -> Vec<Expected> {
        let folder = self.folder.join("expected");
        let held = names(&folder).into_iter().filter_map(|name| read_json::<Announced>(&folder.join(format!("{name}.json"))));
        held.filter(|held| held.over_ms.is_none_or(|over| now_ms <= over.saturating_add(STILL_SEEN_MS))).filter_map(|held| self.open_expected(&held.signed, now_ms).ok()).collect()
    }

    /// How this server is now; `None` when its watch does not run.
    #[must_use]
    pub fn state(&self) -> Option<State> {
        read_json(&self.own_folder().join("state.json"))
    }

    // ---------------------------------------------------------------------------------------------------------------
    // alerts

    /// Takes an alert that a server of the network signed, whoever brings it. One that was here before is known by its number, also when it has gone since.
    ///
    /// # Errors
    ///
    /// Why it is not taken.
    pub fn take_alert(&self, signed: &Signed, now_ms: u64) -> Result<Took, NotTaken> {
        let (id, alert) = signed.by_server::<Alert>()?;
        let id = id.to_string();
        if alert.server != id {
            return Err(NotTaken::OtherServer);
        }
        self.check(&id, &alert.network)?;
        let (name, at) = (name_of(&alert), At { boot: alert.boot, number: alert.number });
        let _lock = self.lock_numbers(&id).map_err(|_| NotTaken::Disk)?;
        let mut numbers = self.numbers(&id);
        let order = match numbers.turn(at) {
            Turn::New => Order::InTurn,
            Turn::Late => Order::Late,
            Turn::Before => return Ok(Took { name, how: How::Before }),
            Turn::Forgotten => {
                numbers.count_unknown();
                write_json(&self.numbers_file(&id), &numbers).map_err(|_| NotTaken::Disk)?;
                return Err(NotTaken::Old);
            }
        };
        let (how, out) = numbers.take(short_of(&alert, now_ms), &|at| self.is_seen(&name_at(&id, at)));
        // the number is written last: a program that ends in between takes the alert once more, and loses none
        if how == How::Kept {
            write_json(&self.alert_file(&name), &Came { came_ms: now_ms, order, signed: signed.clone() }).map_err(|_| NotTaken::Disk)?;
        }
        for name in out.into_iter().map(|at| name_at(&id, at)) {
            for file in [self.alert_file(&name), self.folder.join("seen").join(&name)] {
                match fs::remove_file(file) {
                    Ok(()) => {}
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                    Err(_) => return Err(NotTaken::Disk),
                }
            }
        }
        write_json(&self.numbers_file(&id), &numbers).map_err(|_| NotTaken::Disk)?;
        Ok(Took { name, how })
    }

    /// How many alerts of this server that nobody has seen yet still find a place in this room.
    #[must_use]
    pub fn free(&self, room: Room, now_ms: u64) -> usize {
        self.free_of(self.own(), room, now_ms)
    }

    /// The same for the alerts of another server.
    #[must_use]
    pub fn free_of(&self, server: &str, room: Room, now_ms: u64) -> usize {
        self.numbers(server).free(room, now_ms, &|at| self.is_seen(&name_at(server, at)))
    }

    fn alert_file(&self, name: &str) -> PathBuf {
        self.folder.join("alerts").join(format!("{name}.json"))
    }

    fn numbers_file(&self, server: &str) -> PathBuf {
        self.folder.join("numbers").join(format!("{server}.json"))
    }

    fn is_seen(&self, name: &str) -> bool {
        self.folder.join("seen").join(name).is_file()
    }

    /// The listener and the watch both write here. The lock ends with the returned file.
    fn lock_numbers(&self, server: &str) -> std::io::Result<fs::File> {
        fs::create_dir_all(self.folder.join("numbers"))?;
        let file = fs::OpenOptions::new().create(true).truncate(false).write(true).open(self.numbers_file(server).with_extension("lock"))?;
        let until = Instant::now() + LOCK_WAIT;
        loop {
            match file.try_lock() {
                Ok(()) => return Ok(file),
                Err(fs::TryLockError::WouldBlock) if Instant::now() < until => std::thread::sleep(Duration::from_millis(5)),
                Err(fs::TryLockError::WouldBlock) => return Err(std::io::ErrorKind::WouldBlock.into()),
                Err(fs::TryLockError::Error(error)) => return Err(error),
            }
        }
    }

    /// What is written down about the alerts of a server. Without a file that can be read it is made from the alerts that are here.
    fn numbers(&self, server: &str) -> Numbers {
        read_json(&self.numbers_file(server)).unwrap_or_else(|| {
            let mut here: Vec<Kept> = self.alerts_with(&BTreeMap::new()).into_iter().filter(|kept| kept.alert.server == server).collect();
            here.reverse();
            let mut numbers = Numbers::default();
            for kept in here {
                let at = At { boot: kept.alert.boot, number: kept.alert.number };
                if matches!(numbers.turn(at), Turn::New | Turn::Late) {
                    // drop: there are never more files than there is room for
                    let _ = numbers.take(short_of(&kept.alert, kept.came_ms), &|_| false);
                }
            }
            numbers
        })
    }

    /// How many alerts of a server came from a start of its watch that is no longer known here.
    #[must_use]
    pub fn of_unknown_start(&self, server: &str) -> u64 {
        self.numbers(server).unknown()
    }

    /// The alerts that were only counted, by the id of their server.
    #[must_use]
    pub fn more(&self) -> Vec<(String, More)> {
        names(&self.folder.join("numbers")).into_iter().flat_map(|server| self.numbers(&server).more().iter().map(|more| (server.clone(), *more)).collect::<Vec<_>>()).collect()
    }

    /// The lines of these servers, by the name of the alert that stands for each.
    fn lines(&self, servers: &[String]) -> BTreeMap<String, Line> {
        let mut out = BTreeMap::new();
        for server in servers {
            let numbers: Numbers = read_json(&self.numbers_file(server)).unwrap_or_default();
            out.extend(numbers.lines().map(|(at, line)| (name_at(server, at), line.clone())));
        }
        out
    }

    /// An alert by its name.
    #[must_use]
    pub fn alert(&self, id: &str) -> Option<Kept> {
        let kept = self.alert_with(id, &BTreeMap::new())?;
        let held = kept.line.is_some().then(|| self.lines(std::slice::from_ref(&kept.alert.server)).remove(id)).flatten();
        Some(Kept { line: held.or(kept.line), ..kept })
    }

    fn alert_with(&self, id: &str, lines: &BTreeMap<String, Line>) -> Option<Kept> {
        let came: Came = is_name(id).then(|| read_json(&self.alert_file(id)))??;
        let alert: Alert = came.signed.read()?;
        let line = lines.get(id).cloned().or_else(|| alert.line());
        Some(Kept { id: id.to_string(), came_ms: came.came_ms, order: came.order, alert, is_seen: self.is_seen(id), line })
    }

    /// An alert as its server signed it, to hand it on.
    #[must_use]
    pub fn signed_alert(&self, id: &str) -> Option<Signed> {
        let came: Came = is_name(id).then(|| read_json(&self.alert_file(id)))??;
        Some(came.signed)
    }

    /// The alert whose name begins so, when there is one only.
    #[must_use]
    pub fn alert_named(&self, begin: &str) -> Option<Kept> {
        let mut fitting = names(&self.folder.join("alerts")).into_iter().filter(|name| name.starts_with(begin));
        match (fitting.next(), fitting.next()) {
            (Some(one), None) => self.alert(&one),
            (Some(one), Some(_)) if one == begin => self.alert(&one),
            _ => None,
        }
    }

    /// The names of all alerts that are here.
    #[must_use]
    pub fn alert_ids(&self) -> Vec<String> {
        names(&self.folder.join("alerts"))
    }

    /// All alerts that are here, the newest first.
    #[must_use]
    pub fn alerts(&self) -> Vec<Kept> {
        self.alerts_with(&self.lines(&names(&self.folder.join("numbers"))))
    }

    fn alerts_with(&self, lines: &BTreeMap<String, Line>) -> Vec<Kept> {
        let mut out: Vec<Kept> = names(&self.folder.join("alerts")).iter().filter_map(|name| self.alert_with(name, lines)).collect();
        out.sort_by(|one, other| (other.came_ms, &other.id).cmp(&(one.came_ms, &one.id)));
        out
    }

    /// A person has looked at it. With the last one of a server, the count of the ones that were not kept goes too ([`Numbers::see_more`]).
    ///
    /// # Errors
    ///
    /// The disk.
    pub fn see(&self, kept: &Kept) -> std::io::Result<()> {
        write(&self.folder.join("seen").join(&kept.id), b"")?;
        let server = &kept.alert.server;
        self.see_more(server, &|at| self.is_seen(&name_at(server, at)))
    }

    /// A person has looked at all of them. How many were open, and how many had only been counted.
    ///
    /// # Errors
    ///
    /// The disk.
    pub fn see_all(&self) -> std::io::Result<(usize, u64)> {
        let more = self.more();
        let open: Vec<Kept> = self.alerts().into_iter().filter(|kept| !kept.is_seen).collect();
        open.iter().try_for_each(|kept| write(&self.folder.join("seen").join(&kept.id), b""))?;
        more.iter().try_for_each(|(server, _)| self.see_more(server, &|_| true))?;
        Ok((open.len(), more.iter().map(|(_, more)| more.count).fold(0, u64::saturating_add)))
    }

    fn see_more(&self, server: &str, is_seen: &dyn Fn(At) -> bool) -> std::io::Result<()> {
        let _lock = self.lock_numbers(server)?;
        let mut numbers = self.numbers(server);
        if numbers.see_more(is_seen) {
            write_json(&self.numbers_file(server), &numbers)?;
        }
        Ok(())
    }

    /// The alerts 1 to `count` of a start of a server that never came here.
    #[must_use]
    pub fn missing(&self, server: &str, boot: u64, count: u64) -> u64 {
        count.saturating_sub(self.numbers(server).were_here(boot, count))
    }
}

/// The name of an alert: the start of the id of its server, the start of its watch, its number.
#[must_use]
pub fn name_of(alert: &Alert) -> String {
    name_at(&alert.server, At { boot: alert.boot, number: alert.number })
}

fn name_at(server: &str, at: At) -> String {
    format!("{}-{:x}-{}", crate::cut(server, 12), at.boot, at.number)
}

/// Whether a person should look at it now.
#[must_use]
pub fn rings(kept: &Kept) -> bool {
    !kept.is_seen && kept.alert.weight() > Weight::Note && !matches!(kept.alert.what, What::NotKnown)
}

#[cfg(test)]
#[path = "desk_test.rs"]
mod tests;
