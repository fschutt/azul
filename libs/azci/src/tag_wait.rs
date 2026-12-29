//! Tags that wait for a person.
//!
//! When the state file of a watcher was damaged, the watcher cannot tell whether a tag is new or was built months ago. A build of a tag often
//! publishes a release, so building `v1.2` again could replace the release that people use. Such a tag waits: it stands in the state of the watcher,
//! `azci check` shows it first, and one of two commands settles it:
//!
//! - the command that is shown with it builds the tag (`git fetch origin refs/tags/v1.2 && azci run ci:push --ref COMMIT --as refs/tags/v1.2`),
//! - `azci cancel refs/tags/v1.2` leaves it as it is.
//!
//! The watcher is a service and keeps its state in memory, so a command does not write into the state file. It adds the tag and its commit to the
//! file `NAME.decided` beside it, and the watcher takes the tag off its list at its next look. A tag that is moved to another commit is new and is
//! built by itself.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    path::{Path, PathBuf},
    time::Duration,
};

use serde_json::{json, Value};

use crate::{ci_ref, ci_watch, job::Store, shell::quote};

/// The start of the full name of a tag.
pub const TAGS: &str = "refs/tags/";
/// The most bytes of a file with decisions, and of a state file that is only read here.
const MOST_BYTES: usize = 16 << 20;

/// A tag that waits, by its full name.
pub type Waiting = BTreeMap<String, Tag>;
/// Full names of tags, each with the commit that was decided about.
pub type Decided = BTreeSet<(String, String)>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tag {
    pub commit: String,
    /// The line for a shell that builds it, typed in the checkout.
    pub command: String,
}

impl Tag {
    /// `extra` are the words that the watcher gives to each of its runs, for example `--native`.
    pub fn new(remote: &str, word: &str, name: &str, commit: &str, extra: &[String]) -> Tag {
        let words = ["azci", "run", word, "--ref", commit, "--as", name].into_iter().chain(extra.iter().map(String::as_str)).map(plain_or_quoted).collect::<Vec<_>>();
        Tag { commit: commit.to_string(), command: format!("git fetch {} {} && {}", plain_or_quoted(remote), plain_or_quoted(name), words.join(" ")) }
    }

    pub fn line(&self, name: &str) -> String {
        format!(
            "{name} at commit {} waits for a decision: the state file of the watcher was damaged, so it may be new or a release from long ago. Build it: {}   Leave it: azci cancel {}",
            self.commit,
            self.command,
            plain_or_quoted(name)
        )
    }
}

/// The word as it is when a shell takes it so, else in quotes: the name of a tag may hold `;` or `$`.
fn plain_or_quoted(word: &str) -> String {
    if !word.is_empty() && word.chars().all(|c| c.is_ascii_alphanumeric() || "/:._-@,=".contains(c)) {
        word.to_string()
    } else {
        quote(word)
    }
}

/// The file with the decisions for the watcher of this state file.
fn decided_file(state: &Path) -> PathBuf {
    state.with_extension("decided")
}

/// The decisions that were made for the watcher of this state file.
pub fn decided(state: &Path) -> Result<Decided, String> {
    let file = decided_file(state);
    match fs::symlink_metadata(&file) {
        Ok(_) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Decided::new()),
        Err(e) => return Err(crate::fsio::io_error(&file, &e)),
    }
    let bytes = crate::fsio::read_capped(&file, MOST_BYTES)?;
    let wrong = || format!("{}: a line is not a tag and a commit", file.display());
    let text = String::from_utf8(bytes).map_err(|_| wrong())?;
    text.lines().map(|line| line.split_once('\t').map(|(name, commit)| (name.to_string(), commit.to_string())).ok_or_else(wrong)).collect()
}

/// Adds decisions. `in_state` are the tags that the state file shows, also the ones that a person has decided about since the last look of the
/// watcher: it has not read those decisions yet, so they stay. A decision about any other tag is dropped, and the file stays short.
fn decide(state: &Path, in_state: &Waiting, new: Decided) -> Result<(), String> {
    let file = decided_file(state);
    let _lock = crate::fsio::lock_file_for(&file.with_extension("decided-lock"), Duration::from_secs(5))?.ok_or_else(|| format!("{}: another command writes it now, try again", file.display()))?;
    let mut all = decided(state)?;
    all.retain(|(name, commit)| in_state.get(name).is_some_and(|tag| tag.commit == *commit));
    all.extend(new);
    crate::fsio::write_whole(&file, all.iter().map(|(name, commit)| format!("{name}\t{commit}\n")).collect::<String>())
}

/// The tags that wait in the state of one watcher, as it was at its last look.
fn in_state(state: &Path) -> Result<Waiting, String> {
    let bytes = crate::fsio::read_capped(state, MOST_BYTES)?;
    ci_watch::waiting_tags(&String::from_utf8_lossy(&bytes)).map_err(|why| format!("{}: {why}. The watcher says at its next look which tags wait for a decision", state.display()))
}

/// The ones among them that nobody has decided about since then.
fn undecided(state: &Path, mut waiting: Waiting) -> Result<Waiting, String> {
    let done = decided(state)?;
    waiting.retain(|name, tag| !done.contains(&(name.clone(), tag.commit.clone())));
    Ok(waiting)
}

/// Writes down what `choose` takes from the waiting tags of each watcher, and gives the names. A watcher whose files cannot be read does not keep the
/// decision from the others; its fault is the answer after all of them.
fn settle(store: &Store, repo: &Path, choose: impl Fn(&Waiting) -> Decided) -> Result<BTreeSet<String>, String> {
    let (mut names, mut faults) = (BTreeSet::new(), Vec::new());
    for state in ci_watch::state_files(store, repo)? {
        let (shown, waiting) = match in_state(&state).and_then(|shown| Ok((shown.clone(), undecided(&state, shown)?))) {
            Ok(both) => both,
            Err(why) => {
                faults.push(why);
                continue;
            }
        };
        let these = choose(&waiting);
        if these.is_empty() {
            continue;
        }
        let settled: Vec<String> = these.iter().map(|(name, _)| name.clone()).collect();
        match decide(&state, &shown, these) {
            Ok(()) => names.extend(settled),
            Err(why) => faults.push(why),
        }
    }
    if faults.is_empty() { Ok(names) } else { Err(faults.join("; ")) }
}

/// `azci run ... --as refs/tags/v1.2` came to its end: that is a decision, with a red result too.
pub fn built_by_hand(store: &Store, repo: &Path, name: &str, commit: &str) -> Result<(), String> {
    let this = Decided::from([(name.to_string(), commit.to_string())]);
    settle(store, repo, |waiting| if waiting.get(name).is_some_and(|tag| tag.commit == commit) { this.clone() } else { Decided::new() }).map(|_| ())
}

/// `azci cancel refs/tags/v1.2 'refs/tags/v0.*'`: these tags are left as they are. The names of the tags that it settled.
pub fn leave(store: &Store, repo: &Path, asked: &[String]) -> Result<BTreeSet<String>, String> {
    if let Some(other) = asked.iter().find(|word| !word.starts_with(TAGS)) {
        return Err(format!("{other:?} does not start with {TAGS}: name tags or the code of one job, not both"));
    }
    let named = |name: &String| asked.iter().any(|word| word == name || ci_ref::passes(std::slice::from_ref(word), name));
    let left = settle(store, repo, |waiting| waiting.iter().filter(|(name, _)| named(name)).map(|(name, tag)| (name.clone(), tag.commit.clone())).collect())?;
    if left.is_empty() {
        return Err(format!("no tag that waits for a decision has the name {}; `azci check` lists the ones that wait", asked.join(" ")));
    }
    Ok(left)
}

/// What `azci check` shows of the watchers of a repository until somebody has decided.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Open {
    pub tags: Waiting,
    /// The state files that cannot be read, and why: tags may wait there too.
    pub faults: Vec<String>,
}

impl Open {
    pub fn of(store: &Store, repo: &Path) -> Open {
        let mut open = Open::default();
        match ci_watch::state_files(store, repo) {
            Ok(files) => {
                for state in files {
                    match in_state(&state).and_then(|shown| undecided(&state, shown)) {
                        Ok(tags) => open.tags.extend(tags),
                        Err(why) => open.faults.push(why),
                    }
                }
            }
            Err(why) => open.faults.push(why),
        }
        open
    }

    pub fn lines(&self) -> Vec<String> {
        self.tags.iter().map(|(name, tag)| tag.line(name)).chain(self.faults.iter().cloned()).map(|line| format!("open problem: {line}")).collect()
    }

    pub fn json(&self) -> Value {
        json!({
            "tags": self.tags.iter().map(|(name, tag)| json!({"tag": name, "commit": tag.commit, "build": tag.command, "leave": format!("azci cancel {}", plain_or_quoted(name))})).collect::<Vec<_>>(),
            "faults": self.faults,
        })
    }
}

#[cfg(test)]
#[path = "tag_wait_test.rs"]
mod tests;
