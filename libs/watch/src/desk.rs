//! The folder of the watch on one server: what the servers of the network said, and how the owner signed that each is meant to be.
//!
//! ```text
//! baselines/ID.json     how the server ID is meant to be, signed by the owner; the newest one
//! expected/NUMBER.json  a change of this server that the owner announced
//! heard/ID.json         the last sign of life of the server ID, and when it came
//! alerts/NAME.json      an alert, signed by its server, and when it came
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
};

use azlin_mesh::Id;
use azul_crypto::sig::VerifyKeys;
use serde::{de::DeserializeOwned, Deserialize, Serialize};

use crate::{
    alert::{Alert, Weight, What},
    signed::{Ask, Baseline, Beat, Expected, NotTaken, Signed, MOST_AHEAD_MS},
};

/// The most bytes of a question or an answer between two servers.
pub const MOST_WORDS: usize = 1 << 20;
/// The alerts that are kept of one server, and how many of them may be critical or warnings: a server that was broken into cannot push out what the
/// others said.
const MOST_ALERTS: usize = 500;
/// The notes that go at once when there is no room.
const NOTES_AT_ONCE: usize = 100;
/// The announced changes that are kept.
const MOST_EXPECTED: usize = 64;

/// What a server asks another one.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "kebab-case")]
pub enum Question {
    Beat { signed: Signed },
    Alert { signed: Signed },
    /// Keep this: the owner signed it.
    Baseline { signed: Signed },
    Expected { signed: Signed },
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
    signed: Signed,
}

/// An alert that is here.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Kept {
    /// Its name here and on every other server.
    pub id: String,
    pub came_ms: u64,
    pub alert: Alert,
    pub is_seen: bool,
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
        write_json(&self.folder.join("heard").join(format!("{id}.json")), &Came { came_ms: now_ms, signed: signed.clone() }).map_err(|_| NotTaken::Disk)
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
            if read_json::<Signed>(&path).is_none_or(|signed| self.open_expected(&signed, now_ms).is_err()) {
                // drop: one that stays is over all the same
                let _ = fs::remove_file(path);
            }
        }
        if names(&folder).len() >= MOST_EXPECTED {
            return Err(NotTaken::TooLong);
        }
        write_json(&folder.join(format!("{}.json", expected.number)), signed).map_err(|_| NotTaken::Disk)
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

    /// The changes that the owner announced and whose time is not over.
    #[must_use]
    pub fn expected(&self, now_ms: u64) -> Vec<Expected> {
        let folder = self.folder.join("expected");
        names(&folder).iter().filter_map(|name| self.open_expected(&read_json(&folder.join(format!("{name}.json")))?, now_ms).ok()).collect()
    }

    /// How this server is now; `None` when its watch does not run.
    #[must_use]
    pub fn state(&self) -> Option<State> {
        read_json(&self.own_folder().join("state.json"))
    }

    // ---------------------------------------------------------------------------------------------------------------
    // alerts

    /// Keeps an alert that a server of the network signed; whoever brings it. Its name.
    ///
    /// # Errors
    ///
    /// Why it is not taken.
    pub fn take_alert(&self, signed: &Signed, now_ms: u64) -> Result<String, NotTaken> {
        let (id, alert) = signed.by_server::<Alert>()?;
        let id = id.to_string();
        if alert.server != id {
            return Err(NotTaken::OtherServer);
        }
        self.check(&id, &alert.network)?;
        let name = name_of(&alert);
        let path = self.folder.join("alerts").join(format!("{name}.json"));
        if path.is_file() {
            return Ok(name);
        }
        self.make_room(&id)?;
        write_json(&path, &Came { came_ms: now_ms, signed: signed.clone() }).map_err(|_| NotTaken::Disk)?;
        Ok(name)
    }

    /// Takes out the lightest and oldest alerts of a server that has too many. To find them all of its alerts are read, so several go at once.
    fn make_room(&self, server: &str) -> Result<(), NotTaken> {
        let begin = &server[..12];
        let of_it: Vec<String> = names(&self.folder.join("alerts")).into_iter().filter(|name| name.starts_with(begin)).collect();
        if of_it.len() < MOST_ALERTS {
            return Ok(());
        }
        let mut all: Vec<Kept> = of_it.iter().filter_map(|name| self.alert(name)).collect();
        all.sort_by_key(|kept| (kept.alert.weight(), kept.came_ms));
        let lightest = all.first().ok_or(NotTaken::Disk)?.alert.weight();
        let count = if lightest == Weight::Note { NOTES_AT_ONCE } else { 10 };
        let out = all.iter().take_while(|kept| kept.alert.weight() == lightest).take(count);
        out.map(|kept| self.folder.join("alerts").join(format!("{}.json", kept.id))).try_for_each(|file| fs::remove_file(file).map_err(|_| NotTaken::Disk))
    }

    /// An alert by its name.
    #[must_use]
    pub fn alert(&self, id: &str) -> Option<Kept> {
        let came: Came = is_name(id).then(|| read_json(&self.folder.join("alerts").join(format!("{id}.json"))))??;
        Some(Kept { id: id.to_string(), came_ms: came.came_ms, alert: came.signed.read()?, is_seen: self.folder.join("seen").join(id).is_file() })
    }

    /// An alert as its server signed it, to hand it on.
    #[must_use]
    pub fn signed_alert(&self, id: &str) -> Option<Signed> {
        let came: Came = is_name(id).then(|| read_json(&self.folder.join("alerts").join(format!("{id}.json"))))??;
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
        let mut out: Vec<Kept> = names(&self.folder.join("alerts")).iter().filter_map(|name| self.alert(name)).collect();
        out.sort_by(|one, other| (other.came_ms, &other.id).cmp(&(one.came_ms, &one.id)));
        out
    }

    /// A person has looked at it.
    ///
    /// # Errors
    ///
    /// The disk.
    pub fn see(&self, id: &str) -> std::io::Result<()> {
        write(&self.folder.join("seen").join(id), b"")
    }

    /// The alerts of a server since it was started that are missing here, when it says that there are `count` of them.
    #[must_use]
    pub fn missing(&self, server: &str, boot: u64, count: u64) -> u64 {
        let begin = format!("{}-{boot:x}-", crate::cut(server, 12));
        let here = names(&self.folder.join("alerts")).iter().filter(|name| name.starts_with(&begin)).count() as u64;
        // with more alerts than are kept, the count would always be too low
        if count > MOST_ALERTS as u64 / 2 { 0 } else { count.saturating_sub(here) }
    }
}

/// The name of an alert: the start of the id of its server, the start of its watch, its number.
#[must_use]
pub fn name_of(alert: &Alert) -> String {
    format!("{}-{:x}-{}", crate::cut(&alert.server, 12), alert.boot, alert.number)
}

/// Whether a person should look at it now.
#[must_use]
pub fn rings(kept: &Kept) -> bool {
    !kept.is_seen && kept.alert.weight() > Weight::Note && !matches!(kept.alert.what, What::NotKnown)
}

#[cfg(test)]
#[path = "desk_test.rs"]
mod tests;
