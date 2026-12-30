//! What a repository says about itself in its own files: the branch or commit that its checkout is at, its branches and remotes. The files are read as data.

use std::{collections::BTreeMap, path::Path, sync::Arc};

use crate::{
    place::{self, NoPlace, Place, LARGEST_NAME},
    read::{Fault, Folder, Is},
    settings::{Setting, Settings},
};

/// The most bytes of the file with the packed refs.
const LARGEST_REFS: u64 = 64 << 20;
/// The most refs, and the most folders of refs in each other.
const MOST_REFS: usize = 200_000;
const MOST_DEPTH: usize = 32;
/// How many refs lead to one another: `refs/remotes/origin/HEAD` to `refs/remotes/origin/main`.
const MOST_STEPS: usize = 8;
/// Where the branches are, and those of the remotes.
static BRANCHES: &str = "refs/heads/";
static OF_REMOTES: &str = "refs/remotes/";

/// What a checkout is at.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Head {
    /// On a branch (`main`), at this commit.
    Branch { name: String, commit: String },
    /// On a branch that has no commit yet.
    Unborn(String),
    /// At a commit and on no branch.
    Commit(String),
}

impl Head {
    /// The branch, if it is on one.
    pub fn branch(&self) -> Option<&str> {
        match self {
            Head::Branch { name, .. } | Head::Unborn(name) => Some(name),
            Head::Commit(_) => None,
        }
    }

    pub fn commit(&self) -> Option<&str> {
        match self {
            Head::Branch { commit, .. } | Head::Commit(commit) => Some(commit),
            Head::Unborn(_) => None,
        }
    }
}

/// A repository that this one knows by a name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Remote {
    pub name: String,
    /// As the settings write it. It can hold a password.
    pub address: String,
}

/// A repository, open for a look.
#[derive(Clone, Debug)]
pub struct Repository {
    pub place: Place,
    /// What the repository says, as data. A program that is named there is not started.
    pub settings: Settings,
    pub head: Head,
    /// The commit of each branch, and of each branch of a remote: `refs/heads/main`, `refs/remotes/origin/main`.
    refs: Arc<BTreeMap<String, String>>,
}

/// Whether a text is the name of a commit: 40 signs, or 64 with SHA-256.
pub fn is_commit(text: &str) -> bool {
    matches!(text.len(), 40 | 64) && text.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// Whether a name can be the one of a ref. git refuses the same ones.
pub(crate) fn is_ref(name: &str) -> bool {
    let is_part = |part: &str| !part.is_empty() && !part.starts_with('.') && !part.ends_with(".lock") && !part.contains("..");
    name.starts_with("refs/") && name.len() < 1_024 && name.split('/').all(is_part) && !name.contains(|sign: char| sign.is_control() || " ~^:?*[\\".contains(sign))
}

impl Repository {
    /// The one around a folder ([`place::around`]).
    pub fn around(folder: &Path) -> Result<Repository, NoPlace> {
        Repository::at(place::around(folder)?)
    }

    /// The one without files that is exactly this folder, because the person says so ([`place::named`]).
    pub fn named(folder: &Path) -> Result<Repository, NoPlace> {
        Repository::at(place::named(folder)?)
    }

    fn at(mut place: Place) -> Result<Repository, NoPlace> {
        let mut settings = place::settings_in(&place.shared, "config")?;
        // git knows more words for "on" than we do, so a value that is none of ours counts as on
        let has_more = !settings.all("extensions", None, "worktreeconfig").is_empty() && settings.is_on("extensions", None, "worktreeconfig") != Some(false);
        if has_more {
            settings.0.extend(place::settings_in(&place.own, "config.worktree")?.0);
        }
        // the files are in its worktrees, and what lies beside it is none of them
        if place.kind == place::Kind::Own && settings.is_on("core", None, "bare") == Some(true) {
            place.top = None;
        }
        let refs = refs_in(&place.shared)?;
        let head = head_in(&place.own, &refs)?;
        Ok(Repository { place, settings, head, refs: Arc::new(refs) })
    }

    /// The names of the branches with their commits.
    pub fn branches(&self) -> impl Iterator<Item = (&str, &str)> {
        self.refs.range(BRANCHES.to_string()..).map_while(|(name, commit)| Some((name.strip_prefix(BRANCHES)?, commit.as_str())))
    }

    /// The commit of a branch.
    pub fn branch(&self, name: &str) -> Option<&str> {
        self.refs.get(&format!("{BRANCHES}{name}")).map(String::as_str)
    }

    /// The remotes that have an address, in the order of the settings. Of several addresses the first one counts, as for a fetch.
    pub fn remotes(&self) -> Vec<Remote> {
        let first = |all: Vec<&Setting>| all.into_iter().filter(|one| one.name == "url").filter_map(|one| one.value.clone()).find(|address| !address.is_empty());
        self.settings.by_part("remote").into_iter().filter_map(|(name, all)| Some(Remote { name: name.to_string(), address: first(all)? })).collect()
    }

    /// The remote that a person means without a name: `origin`, else the first one.
    pub fn remote(&self) -> Option<Remote> {
        let all = self.remotes();
        all.iter().find(|remote| remote.name == "origin").or_else(|| all.first()).cloned()
    }

    /// The branch that this one follows, by its short name (`origin/main`), and its commit when it was fetched.
    pub fn upstream(&self) -> Option<(String, Option<&str>)> {
        let branch = self.head.branch()?;
        let remote = self.settings.last("branch", Some(branch), "remote")?;
        let merge = self.settings.last("branch", Some(branch), "merge")?;
        let full = if remote == "." {
            merge.to_string()
        } else {
            self.settings.all("remote", Some(remote), "fetch").into_iter().filter_map(|one| one.value.as_deref()).find_map(|rule| by_rule(rule, merge))?
        };
        let short = full.strip_prefix(OF_REMOTES).or_else(|| full.strip_prefix(BRANCHES))?.to_string();
        is_ref(&full).then(|| (short, self.refs.get(&full).map(String::as_str)))
    }
}

/// Where a rule of a fetch puts a ref: `+refs/heads/*:refs/remotes/origin/*` makes `refs/remotes/origin/main` of `refs/heads/main`.
fn by_rule(rule: &str, name: &str) -> Option<String> {
    let (from, to) = rule.strip_prefix('+').unwrap_or(rule).split_once(':')?;
    match from.split_once('*') {
        None => (from == name).then(|| to.to_string()),
        Some((before, behind)) => {
            let middle = name.strip_prefix(before)?.strip_suffix(behind)?;
            let (start, end) = to.split_once('*')?;
            Some(format!("{start}{middle}{end}"))
        }
    }
}

/// What a ref holds.
enum Holds {
    Commit(String),
    /// The name of another ref.
    To(String),
    Other,
}

impl Holds {
    fn of(text: &str) -> Holds {
        let text = text.trim_end();
        match text.strip_prefix("ref:") {
            Some(to) if is_ref(to.trim_start()) => Holds::To(to.trim_start().to_string()),
            None if is_commit(text) => Holds::Commit(text.to_string()),
            _ => Holds::Other,
        }
    }
}

fn head_in(folder: &Folder, refs: &BTreeMap<String, String>) -> Result<Head, NoPlace> {
    let broken = |why: &str| NoPlace::Broken { at: folder.path().join("HEAD"), why: why.to_string() };
    let text = folder.text("HEAD", LARGEST_NAME)?.ok_or_else(|| broken("it is not there"))?;
    match Holds::of(&text) {
        Holds::Commit(commit) => Ok(Head::Commit(commit)),
        Holds::To(name) => {
            // a branch has its short name, any other ref its whole one
            let short = name.strip_prefix(BRANCHES).unwrap_or(&name).to_string();
            let found = refs.get(&name).cloned();
            Ok(found.map_or_else(|| Head::Unborn(short.clone()), |commit| Head::Branch { name: short.clone(), commit }))
        }
        Holds::Other => Err(broken("it names neither a branch nor a commit")),
    }
}

/// The branches of a repository and those of its remotes: first the packed ones, then those with a file of their own, which are newer.
fn refs_in(common: &Folder) -> Result<BTreeMap<String, String>, NoPlace> {
    let is_wanted = |name: &str| name.starts_with(BRANCHES) || name.starts_with(OF_REMOTES);
    let mut found = BTreeMap::new();
    let too_many = || NoPlace::Fault(Fault::TooMany { at: common.path().join("refs"), most: MOST_REFS });
    for line in common.text("packed-refs", LARGEST_REFS)?.unwrap_or_default().lines() {
        let Some((commit, name)) = line.split_once(' ') else { continue };
        let name = name.trim_end();
        if is_commit(commit) && is_wanted(name) && is_ref(name) {
            found.insert(name.to_string(), commit.to_string());
            if found.len() > MOST_REFS {
                return Err(too_many());
            }
        }
    }
    let refs = common.folder("refs")?;
    let mut leads: Vec<(String, String)> = Vec::new();
    let mut open = Vec::new();
    for name in ["heads", "remotes"] {
        if refs.is(name)? == Some(Is::Folder) {
            open.push((refs.folder(name)?, format!("refs/{name}"), 0));
        }
    }
    let mut seen = 0;
    while let Some((folder, path, depth)) = open.pop() {
        for name in folder.names(MOST_REFS)? {
            seen += 1;
            if seen > MOST_REFS {
                return Err(too_many());
            }
            let Some(name) = name.to_str() else { continue };
            let full = format!("{path}/{name}");
            if !is_ref(&full) {
                continue;
            }
            match folder.is(name)? {
                Some(Is::Folder) if depth < MOST_DEPTH => open.push((folder.folder(name)?, full, depth + 1)),
                Some(Is::File { .. }) => match folder.text(name, LARGEST_NAME).map(|text| Holds::of(&text.unwrap_or_default())) {
                    Ok(Holds::Commit(commit)) => {
                        found.insert(full, commit);
                    }
                    Ok(Holds::To(to)) => leads.push((full, to)),
                    // drop: one that cannot be read is left out, and the others stay
                    Ok(Holds::Other) | Err(_) => {}
                },
                Some(Is::Folder | Is::Link | Is::Other) | None => {}
            }
        }
    }
    // the refs that lead to others: each round finds those one step further
    for _ in 0..MOST_STEPS {
        leads.retain(|(name, to)| match found.get(to).cloned() {
            Some(commit) => {
                found.insert(name.clone(), commit);
                false
            }
            None => true,
        });
        if leads.is_empty() {
            break;
        }
    }
    Ok(found)
}

#[cfg(test)]
#[path = "repository_test.rs"]
mod tests;
