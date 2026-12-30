//! Asks the lists of advisories, every few minutes, about the programs of others that are used here. The list of these programs is a file in the folder
//! of the watch ([`Programs`]); one server of a network is enough. What the answers mean is in [`crate::holes`], how a page is fetched is the
//! program's ([`Fetch`]).
//!
//! GitHub allows 60 questions an hour to an address without a login, and one that is answered "not changed" counts too. So each list is asked once in
//! [`EVERY_MS`], one after the other, and a list that did not answer for [`LATE_MS`] is told: silence is not "no holes".

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};

use serde::{Deserialize, Serialize};

use crate::{
    alert::{What, MOST_LINES},
    desk::{read_json, Desk},
    holes::{self, Hole, Package, Touches},
    room::Room,
};

pub const EVERY_MS: u64 = 10 * 60_000;
const LATE_MS: u64 = 60 * 60_000;
/// Our own releases are asked for once in this time: every machine that has the watch does it.
const OWN_MS: u64 = 60 * 60_000;
static OWN: &str = "the releases of our programs";
/// The lists of GitHub that fit into its 60 questions an hour, with room for a person at the same address.
const MOST_LISTS: usize = 8;
/// The packages of one question to the shared database.
const MOST_ASKED: usize = 500;
/// The entries of the shared database that are read in one round, for all packages; the others come with the next.
const MOST_ENTRIES: usize = 17;
/// After so many entries that cannot be read, the question ends: the database is most likely gone, and each try can take a minute.
const MOST_FAILED: usize = 3;
/// More holes that one list has in one round are one alert.
pub(crate) const ONE_BY_ONE: usize = 5;
/// The lists that are read whole in one round: the ones of GitHub, the one of Node and our own releases.
const LISTS: usize = MOST_LISTS + 2;
static DATABASE: &str = "https://api.osv.dev/v1/";
/// The entries of the database. They are a source of their own: one that can never be read must not hide that the database itself is silent.
static ENTRIES: &str = "https://api.osv.dev/v1/vulns/";
/// An entry that was withdrawn is read again after this time.
const WITHDRAWN_MS: u64 = 24 * 60 * 60_000;
/// A hole is told once, so an alert that found no place would never come again. The first round can find so many in each list and in the database; the next
/// round reads the entries of the database that were left.
const _: () = assert!(Room::Hole.places() >= LISTS * ONE_BY_ONE + 2 * MOST_ENTRIES, "the holes of two rounds have places");

/// The list of the programs of others that are asked about, in the folder of the watch, and what the lookout remembers.
pub static PROGRAMS: &str = "programs.json";
pub(crate) static MEMORY: &str = "told-holes.json";

/// Takes the list in the file `from`; the watch reads it with its next round.
///
/// # Errors
///
/// What is wrong with it, or the disk.
pub fn take(desk: &Desk, from: &Path) -> Result<Vec<String>, String> {
    let text = fs::read_to_string(from).map_err(|error| format!("{}: {error}", from.display()))?;
    let list = Programs::parse(&text)?;
    crate::desk::write_json(&desk.own_folder().join(PROGRAMS), &list).map_err(|error| error.to_string())?;
    Ok(vec![format!("{} programs and {} packages are asked about", list.programs.len(), list.packages.len())])
}

/// What is asked about here, and when each source answered last.
#[must_use]
pub fn lines(desk: &Desk, now_ms: u64) -> Vec<String> {
    let Some(list) = read_json::<Programs>(&desk.own_folder().join(PROGRAMS)) else { return vec!["no list of programs here".to_string()] };
    let memory: Memory = read_json(&desk.own_folder().join(MEMORY)).unwrap_or_default();
    let mut out: Vec<String> = list.programs.iter().map(|used| format!("{} {}", used.program, used.version)).collect();
    out.push(format!("{} packages", list.packages.len()));
    if memory.answered.is_empty() {
        out.push("nothing was asked yet".to_string());
    }
    out.extend(memory.answered.iter().map(|(source, (at, _))| format!("{source} answered {} min ago", now_ms.saturating_sub(*at) / 60_000)));
    out.into_iter().map(|line| crate::prompt::plain(&line, 300)).collect()
}

/// Where the holes of a program are listed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "at", rename_all = "kebab-case")]
pub enum List {
    /// The advisories of the project `OWNER/NAME` on GitHub.
    Github { project: String },
    /// The releases of Node.
    Node,
}

/// A program of others that is used here.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Used {
    pub program: String,
    pub version: String,
    pub list: List,
}

/// The programs and packages that are asked about: `programs.json`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Programs {
    #[serde(default)]
    pub programs: Vec<Used>,
    #[serde(default)]
    pub packages: Vec<Package>,
    /// Advisories that a person looked at: they are not told.
    #[serde(default)]
    pub known: BTreeSet<String>,
}

impl Programs {
    /// # Errors
    ///
    /// What is wrong with the file.
    pub fn parse(text: &str) -> Result<Programs, String> {
        let list: Programs = serde_json::from_str(text).map_err(|error| format!("the list of the programs cannot be read: {error}"))?;
        let projects: BTreeSet<&str> = list.programs.iter().filter_map(|used| match &used.list { List::Github { project } => Some(project.as_str()), List::Node => None }).collect();
        if projects.len() > MOST_LISTS {
            return Err(format!("{} projects of GitHub: without a login {MOST_LISTS} can be asked", projects.len()));
        }
        let is_name = |part: &str| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"-_.".contains(&byte));
        match projects.iter().find(|project| project.split_once('/').is_none_or(|(owner, name)| !is_name(owner) || !is_name(name))) {
            Some(project) => Err(format!("{:?} is no OWNER/NAME", crate::prompt::plain(project, 80))),
            None => Ok(list),
        }
    }
}

/// What came of asking for a page again.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Page {
    /// It is still the one with this mark.
    Same,
    New { mark: Option<String>, text: String },
}

/// How a page is fetched: over HTTPS, with a size limit. The request contains only the address of the page and the names and versions that are asked about.
pub trait Fetch: Send {
    /// # Errors
    ///
    /// Why there is no page. Every status but 200 and 304 is an error.
    fn get(&self, address: &str, mark: Option<&str>) -> Result<Page, String>;

    /// # Errors
    ///
    /// The same.
    fn post(&self, address: &str, json: &str) -> Result<String, String>;

    /// The newest manifests of our own programs, each checked against the release key and its age.
    ///
    /// # Errors
    ///
    /// Why no trusted manifest is available, for example a bad signature.
    fn own(&self) -> Result<Vec<Own>, String>;
}

/// A program of ours on this server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Own {
    pub program: String,
    pub version: String,
    pub manifest: String,
}

/// What the lookout remembers between two rounds and two starts.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Memory {
    /// The digest of the list of programs that the marks belong to.
    list: String,
    marks: BTreeMap<String, String>,
    /// `PROGRAM VERSION ID`.
    told: BTreeSet<String>,
    /// When each source answered last, and whether its silence was told.
    answered: BTreeMap<String, (u64, bool)>,
    /// When our own releases were asked for last.
    #[serde(default)]
    own_ms: u64,
    /// The entries of the database that were withdrawn, and when that was read. They take no place in the next rounds.
    #[serde(default)]
    withdrawn: BTreeMap<String, u64>,
}

/// Something to tell, with the words of others that go with it.
pub type Said = (What, Vec<String>);

/// Asks every list once. `room` is how many alerts about holes can still be kept here. What finds no place is not written down as told, and comes with a
/// later round, when a person has looked at the others.
pub fn round(list: &Programs, memory: &mut Memory, fetch: &dyn Fetch, now_ms: u64, room: usize) -> Vec<Said> {
    let digest = crate::digest(&serde_json::to_vec(list).unwrap_or_default());
    if memory.list != digest {
        // another version of ours can be touched by a page that did not change
        memory.marks.clear();
        memory.list = digest;
    }
    memory.withdrawn.retain(|_, read_ms| now_ms.abs_diff(*read_ms) < WITHDRAWN_MS);
    let mut out: Vec<Said> = Vec::new();
    let has_room = |out: &Vec<Said>| out.len() + ONE_BY_ONE <= room;
    if now_ms.abs_diff(memory.own_ms) >= OWN_MS && has_room(&out) {
        memory.own_ms = now_ms;
        let done = fetch.own().map(|all| {
            let mut new = Vec::new();
            for own in all {
                let found = holes::of_manifest(&own.manifest, &own.version).into_iter().filter(|hole| !list.known.contains(&hole.id));
                new.extend(found.filter_map(|hole| memory.tell(&own.program, &own.version, hole)));
            }
            out.extend(together(new));
        });
        out.extend(memory.answer(OWN, done, now_ms));
    }
    let mut lists: BTreeMap<String, Vec<&Used>> = BTreeMap::new();
    for used in &list.programs {
        let address = match &used.list {
            List::Github { project } => format!("https://api.github.com/repos/{project}/security-advisories?per_page=100"),
            List::Node => "https://nodejs.org/dist/index.json".to_string(),
        };
        lists.entry(address).or_default().push(used);
    }
    for (address, used) in lists {
        let to = if has_room(&out) { Some(&mut out) } else { None };
        let done = ask_list(&address, &used, &list.known, memory, fetch, to);
        out.extend(memory.answer(&address, done, now_ms));
    }
    let mut places = MOST_ENTRIES.min(room.saturating_sub(out.len()));
    // one answer for all questions of the round: the good answer to one would hide that another one gets none
    let (mut done, mut not_read) = (Ok(()), Vec::new());
    for packages in list.packages.chunks(MOST_ASKED) {
        done = done.and(ask_database(packages, &list.known, memory, fetch, now_ms, &mut places, &mut out).map(|failed| not_read.extend(failed)));
    }
    if !list.packages.is_empty() {
        // without the answer to the questions nobody knows which entries there are
        let entries = done.is_ok().then(|| not_read.into_iter().next().map_or(Ok(()), Err));
        out.extend(memory.answer(DATABASE, done, now_ms));
        out.extend(entries.and_then(|entries| memory.answer(ENTRIES, entries, now_ms)));
    }
    out
}

/// Without `out` there is no room for a new hole: the list is asked, so that its silence is told, and read with a later round.
fn ask_list(address: &str, used: &[&Used], known: &BTreeSet<String>, memory: &mut Memory, fetch: &dyn Fetch, out: Option<&mut Vec<Said>>) -> Result<(), String> {
    let page = fetch.get(address, memory.marks.get(address).map(String::as_str))?;
    let Some(out) = out else { return Ok(()) };
    let (mark, text) = match page {
        Page::Same => return Ok(()),
        Page::New { mark, text } => (mark, text),
    };
    let mut found = Vec::new();
    for used in used {
        let holes = match used.list {
            List::Github { .. } => holes::of_project(&text, &used.version)?,
            List::Node => holes::of_node(&text, &used.version)?,
        };
        found.extend(holes.into_iter().filter(|hole| !known.contains(&hole.id)).map(|hole| (*used, hole)));
    }
    // the page was read for every version that is used here: what is told from now on is in the memory
    out.extend(together(found.into_iter().filter_map(|(used, hole)| memory.tell(&used.program, &used.version, hole)).collect()));
    // only a page that was read whole is not asked for again
    match mark {
        Some(mark) => memory.marks.insert(address.to_string(), mark),
        None => memory.marks.remove(address),
    };
    Ok(())
}

/// `places` is how many entries may still be read in this round. The entries that cannot be read, each with the reason; the ones behind them are read all
/// the same.
fn ask_database(packages: &[Package], known: &BTreeSet<String>, memory: &mut Memory, fetch: &dyn Fetch, now_ms: u64, places: &mut usize, out: &mut Vec<Said>) -> Result<Vec<String>, String> {
    let found = holes::of_database(&fetch.post(&format!("{DATABASE}querybatch"), &holes::question(packages))?, packages.len())?;
    let mut failed = Vec::new();
    for (package, ids) in packages.iter().zip(found) {
        let mut new: Vec<Said> = Vec::new();
        for id in ids {
            let is_name = id.len() <= 64 && id.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'-');
            if !is_name || known.contains(&id) || memory.withdrawn.contains_key(&id) || memory.told.contains(&key(&package.name, &package.version, &id)) {
                continue;
            }
            let Some(left) = places.checked_sub(1).filter(|_| failed.len() < MOST_FAILED) else { break };
            *places = left;
            let page = fetch.get(&format!("{ENTRIES}{id}"), None).and_then(|page| match page {
                Page::New { text, .. } => holes::of_entry(&text),
                Page::Same => Err("an entry of the database did not come".to_string()),
            });
            let (hole, others) = match page {
                Ok(Some(entry)) => entry,
                Ok(None) => {
                    memory.withdrawn.insert(id, now_ms);
                    continue;
                }
                Err(why) => {
                    failed.push(format!("{id}: {why}"));
                    continue;
                }
            };
            // one hole has an entry in each of several lists
            let is_told = others.iter().any(|other| known.contains(other) || memory.told.contains(&key(&package.name, &package.version, other)));
            let said = memory.tell(&package.name, &package.version, hole);
            memory.told.extend(others.iter().map(|other| key(&package.name, &package.version, other)));
            new.extend(said.filter(|_| !is_told));
        }
        out.extend(together(new));
    }
    Ok(failed)
}

/// Many holes at once are one alert, for example those of a program that is far behind, or of three versions of it. The words name each of them, one line for
/// each, so an alert has at most as many holes as it has lines.
fn together(mut all: Vec<Said>) -> Vec<Said> {
    if all.len() <= ONE_BY_ONE {
        return all;
    }
    let mut out = Vec::new();
    while !all.is_empty() {
        let rest = all.split_off(all.len().min(MOST_LINES));
        out.extend(as_one(std::mem::replace(&mut all, rest)));
    }
    out
}

fn as_one(all: Vec<Said>) -> Option<Said> {
    let more = all.len().checked_sub(1)?;
    let words = all.iter().map(|(what, words)| format!("{}; {}", what.sentence(), words.iter().take(2).cloned().collect::<Vec<_>>().join("; "))).collect();
    let is_any_sure = all.iter().any(|(what, _)| matches!(what, What::Hole { is_sure: true, .. }));
    let first = all.into_iter().next().map(|(what, _)| what);
    let Some(What::Hole { program, version, id, .. }) = first else { return None };
    let id = if more == 0 { id } else { format!("{id} and {more} more") };
    Some((What::Hole { program, version, id, is_sure: is_any_sure, fixed: None }, words))
}

fn key(program: &str, version: &str, id: &str) -> String {
    format!("{program} {version} {id}")
}

impl Memory {
    fn tell(&mut self, program: &str, version: &str, hole: Hole) -> Option<Said> {
        let Hole { id, touches, fixed, words } = hole;
        self.told.insert(key(program, version, &id)).then(|| (What::Hole { program: program.to_string(), version: version.to_string(), id, is_sure: touches == Touches::Yes, fixed }, words))
    }

    /// Notes that a source answered, or tells once that it has not for too long.
    fn answer(&mut self, source: &str, done: Result<(), String>, now_ms: u64) -> Option<Said> {
        let held = self.answered.entry(source.to_string()).or_insert((now_ms, false));
        match done {
            Ok(()) => {
                *held = (now_ms, false);
                None
            }
            Err(why) if !held.1 && now_ms.saturating_sub(held.0) >= LATE_MS => {
                held.1 = true;
                Some((What::NotLooked { source: source.to_string(), since_ms: held.0 }, vec![why]))
            }
            Err(_) => None,
        }
    }
}

#[cfg(test)]
#[path = "lookout_test.rs"]
mod tests;
