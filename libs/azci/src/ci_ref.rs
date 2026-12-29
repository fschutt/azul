//! The ref that a run is for: `refs/heads/main`, `refs/tags/v1`, `refs/pull/7/merge`. A commit alone does not say it (the same commit can be on a
//! branch and on a tag), and a workflow that is meant for one branch must not start for another. So the ref is given in full, or found without a
//! doubt, or it is not known; and what is not known starts nothing that asks for it.

use std::{
    fs,
    path::{Path, PathBuf},
};

use crate::{
    ci_watch::ref_name_is_fine,
    expr::{Context, Value},
    git::Repository,
    git_read::Leads,
};

/// Of what kind a ref is, with its short name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind<'a> {
    Branch(&'a str),
    Tag(&'a str),
    /// A pull request.
    Pull,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunRef {
    full: String,
    /// The branch that a pull request goes into.
    base: Option<String>,
    /// The branch that it comes from.
    head: Option<String>,
    /// What happened to the pull request: one of [`ACTIONS`].
    action: Option<&'static str>,
}

/// What can happen to a pull request that brings a commit.
pub static ACTIONS: [&str; 3] = ["opened", "synchronize", "reopened"];
/// The variable that hands it to a job.
static ACTION: &str = "AZCI_CI_ACTION";
/// Every variable that says the ref.
pub static VARIABLES: [&str; 6] = ["GITHUB_REF", "GITHUB_REF_NAME", "GITHUB_REF_TYPE", "GITHUB_BASE_REF", "GITHUB_HEAD_REF", ACTION];

impl RunRef {
    /// Takes a full name only: `refs/heads/...`, `refs/tags/...` or the ref of a pull request.
    pub fn parse(full: &str) -> Result<RunRef, String> {
        let found = RunRef { full: full.to_string(), base: None, head: None, action: None };
        if !ref_name_is_fine(full) || found.kind().is_none() {
            return Err(format!("{full:?} is not the full name of a ref, like refs/heads/main, refs/tags/v1 or refs/pull/7/merge"));
        }
        Ok(found)
    }

    /// A pull request with the branches it goes into and comes from.
    pub fn between(mut self, base: Option<&str>, head: Option<&str>) -> Result<RunRef, String> {
        for (name, into) in [(base, &mut self.base), (head, &mut self.head)] {
            let Some(name) = name else { continue };
            if !ref_name_is_fine(&format!("refs/heads/{name}")) || name.starts_with('-') {
                return Err(format!("{name:?} is not the name of a branch"));
            }
            *into = Some(name.to_string());
        }
        Ok(self)
    }

    /// What happened to the pull request.
    pub fn doing(mut self, action: &str) -> Result<RunRef, String> {
        let known = ACTIONS.iter().find(|known| **known == action).filter(|_| self.what() == Kind::Pull);
        self.action = Some(known.ok_or_else(|| format!("{action:?} is not one of {} of a pull request", ACTIONS.join(", ")))?);
        Ok(self)
    }

    fn kind(&self) -> Option<Kind<'_>> {
        if let Some(name) = self.full.strip_prefix("refs/heads/").filter(|name| !name.is_empty()) {
            return Some(Kind::Branch(name));
        }
        if let Some(name) = self.full.strip_prefix("refs/tags/").filter(|name| !name.is_empty()) {
            return Some(Kind::Tag(name));
        }
        let number = self.full.strip_prefix("refs/pull/").or_else(|| self.full.strip_prefix("refs/merge-requests/"))?.split('/').next()?;
        (!number.is_empty() && number.bytes().all(|b| b.is_ascii_digit())).then_some(Kind::Pull)
    }

    /// Of what kind it is.
    pub fn what(&self) -> Kind<'_> {
        self.kind().unwrap_or(Kind::Pull)
    }

    pub fn full(&self) -> &str {
        &self.full
    }

    pub fn base(&self) -> Option<&str> {
        self.base.as_deref()
    }

    pub fn head(&self) -> Option<&str> {
        self.head.as_deref()
    }

    pub fn action(&self) -> Option<&'static str> {
        self.action
    }

    /// The variables that a job finds. The names of a pull request that are not known are left out.
    pub fn variables(&self) -> Vec<(&'static str, String)> {
        let short = crate::github::ref_name(&self.full);
        let mut out = vec![("GITHUB_REF", self.full.clone()), ("GITHUB_REF_NAME", short), ("GITHUB_REF_TYPE", if matches!(self.what(), Kind::Tag(_)) { "tag" } else { "branch" }.to_string())];
        out.extend(self.base.iter().map(|name| ("GITHUB_BASE_REF", name.clone())));
        out.extend(self.head.iter().map(|name| ("GITHUB_HEAD_REF", name.clone())));
        out.extend(self.action.iter().map(|word| (ACTION, (*word).to_string())));
        out
    }

    /// The names of the `github` context that say it, for the `if` of a job or a step, with the parts of the event that say the same.
    pub fn put(&self, facts: &mut Context) {
        for (variable, value) in self.variables() {
            if let Some(name) = variable.strip_prefix("GITHUB_") {
                facts.set(&format!("github.{}", name.to_ascii_lowercase()), Value::Text(value));
            }
        }
        if self.what() == Kind::Pull {
            for (name, value) in [("pull_request.base.ref", self.base()), ("pull_request.head.ref", self.head()), ("action", self.action)] {
                if let Some(value) = value {
                    facts.set(&format!("github.event.{name}"), Value::Text(value.to_string()));
                }
            }
            return;
        }
        for name in ["base_ref", "head_ref"] {
            facts.set(&format!("github.{name}"), Value::Text(String::new()));
        }
        facts.set("github.event.ref", Value::Text(self.full.clone()));
        facts.set("github.event.pull_request", Value::Null);
        facts.set_null_under("github.event.pull_request");
    }
}

/// The names of the `github` context that say the ref in one way or another. `github` and `github.event` as a whole hold them too
/// (`github['ref']`, `toJSON(github.event)`).
static SAYING: [&str; 15] = [
    "github.ref",
    "github.base_ref",
    "github.head_ref",
    "github.workflow_ref",
    "github.event.ref",
    "github.event.base_ref",
    "github.event.pull_request.base.ref",
    "github.event.pull_request.base.label",
    "github.event.pull_request.head.ref",
    "github.event.pull_request.head.label",
    "github.event.workflow_run.head_branch",
    "github.event.merge_group",
    "github.event.release",
    "github.event.master_branch",
    "github.event.repository.default_branch",
];

/// Whether a name in an expression is about the ref of the run.
pub fn about(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    name == "github" || name == "github.event" || SAYING.iter().any(|known| name.starts_with(known))
}

/// The ways to name the ref itself in a workflow, and those to name the branches of a pull request.
static REF_WORDS: [&str; 4] = ["github.ref", "github['ref", "github_ref", "github.event.ref"];
static PULL_WORDS: [&str; 6] = ["github.base_ref", "github.head_ref", "github_base_ref", "github_head_ref", "event.pull_request.base.ref", "event.pull_request.head.ref"];

fn holds(text: &str, words: &[&str]) -> bool {
    words.iter().any(|word| text.contains(word))
}

/// Whether a text of a workflow speaks of the ref.
pub fn speaks_of(text: &str) -> bool {
    let text = text.to_ascii_lowercase();
    holds(&text, &REF_WORDS) || holds(&text, &PULL_WORDS)
}

/// Whether a text names the ref itself.
pub fn names_it(text: &str) -> bool {
    holds(&text.to_ascii_lowercase(), &REF_WORDS)
}

/// Whether a line of a script works something out from the ref: it compares it, keeps it in a variable or writes it down for the jobs after it.
/// A line that prints it, or that gives the branches of a pull request to git (`git diff origin/$GITHUB_BASE_REF`), does not.
pub fn works_out(line: &str) -> bool {
    let line = line.trim().to_ascii_lowercase();
    let own = holds(&line, &REF_WORDS);
    if !own && (!holds(&line, &PULL_WORDS) || line.contains("git ")) {
        return false;
    }
    static COMPARES: [&str; 9] = ["==", "!=", "=~", " = ", "startswith(", "endswith(", "contains(", "case ", "fromjson("];
    let keeps = line.strip_prefix("export ").unwrap_or(&line).split_once('=').is_some_and(|(name, _)| !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'));
    holds(&line, &COMPARES) || holds(&line, &["github_output", "::set-output"]) || (own && keeps)
}

/// The words after `azci run ci:EVENT` that say it.
pub fn words(at: &RunRef) -> Vec<String> {
    let mut out = vec!["--as".to_string(), at.full.clone()];
    out.extend(at.base.iter().flat_map(|name| ["--base".to_string(), name.clone()]));
    out.extend(at.head.iter().flat_map(|name| ["--head".to_string(), name.clone()]));
    out.extend(at.action.iter().flat_map(|word| ["--action".to_string(), (*word).to_string()]));
    out
}

/// The ref in the variables of a run that this process is part of.
pub fn given(variable: &dyn Fn(&str) -> Option<String>) -> Option<RunRef> {
    let of = |name: &str| variable(name).filter(|value| !value.is_empty());
    let at = RunRef::parse(&of("GITHUB_REF")?).ok()?.between(of("GITHUB_BASE_REF").as_deref(), of("GITHUB_HEAD_REF").as_deref()).ok()?;
    match of(ACTION) {
        Some(word) => at.doing(&word).ok(),
        None => Some(at),
    }
}

/// The branch that the remote `origin` of a clone calls its main one, as the clone was told when it was made.
pub fn main_of_origin(repo: &Path) -> Option<String> {
    let repository = Repository::at(repo).ok()?;
    match repository.reader().ok()?.leads("refs/remotes/origin/HEAD").ok()? {
        Leads::To(full) => full.strip_prefix("refs/remotes/origin/").map(str::to_string),
        Leads::At(_) | Leads::Absent => None,
    }
}

/// The ref that a name on the command line means. `None`: it names a commit, and a commit has no branch. A name that is a branch and a tag is
/// an error: the two may be two commits, and other workflows.
pub fn of_name(repo: &Path, name: &str) -> Result<Option<RunRef>, String> {
    if name.starts_with("refs/heads/") || name.starts_with("refs/tags/") || name.starts_with("refs/pull/") {
        return RunRef::parse(name).map(Some);
    }
    // git takes a whole id for the commit, also when a branch has that name
    if matches!(name.len(), 40 | 64) && name.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Ok(None);
    }
    let repository = Repository::at(repo).ok();
    let has = |full: &str| ref_name_is_fine(full) && repository.as_ref().is_some_and(|repository| repository.has_ref(full).unwrap_or(false));
    let (branch, tag) = (format!("refs/heads/{name}"), format!("refs/tags/{name}"));
    match (has(&branch), has(&tag)) {
        (true, true) => Err(format!("--ref {name}: there is a branch and a tag of this name: {branch} or {tag}")),
        (true, false) => RunRef::parse(&branch).map(Some),
        (false, true) => RunRef::parse(&tag).map(Some),
        // `origin/main` is the branch main of that remote
        (false, false) => {
            let Some(repository) = &repository else { return Ok(None) };
            let full = repository.reader().ok().and_then(|reader| reader.full_name(name).ok().flatten()).unwrap_or_default();
            Ok(branch_of(repository, &full).and_then(|branch| RunRef::parse(&format!("refs/heads/{branch}")).ok()))
        }
    }
}

/// The branch that `refs/remotes/REMOTE/...` follows. A remote may have a slash in its name, and it may keep other things there than
/// branches (`refs/pull/*/head:refs/remotes/origin/pr/*`): then it is not known.
fn branch_of(repository: &Repository, full: &str) -> Option<String> {
    let rest = full.strip_prefix("refs/remotes/")?;
    let remote = repository.remotes().into_iter().filter(|name| rest.strip_prefix(*name).is_some_and(|more| more.starts_with('/'))).max_by_key(|name| name.len());
    // a remote without a setting of its own: the first part of the name
    let Some(remote) = remote else { return rest.split_once('/').map(|(_, branch)| branch.to_string()) };
    let branch = rest.strip_prefix(remote)?.strip_prefix('/')?;
    let rules = repository.settings.all("remote", Some(remote), "fetch");
    let other = rules.into_iter().filter_map(|rule| rule.value.as_deref()).filter_map(|rule| rule.trim_start_matches('+').split_once(':')).any(|(from, to)| {
        let kept = to.strip_suffix('*').map_or(full == to, |start| full.starts_with(start));
        kept && !from.starts_with("refs/heads/")
    });
    (!other).then(|| branch.to_string())
}

/// The most bytes of the file that names the branch, and of the one that names the folder of a worktree.
const LARGEST_HEAD: u64 = 4 << 10;

/// Where the `.git` of a checkout leads.
pub enum GitFolder {
    Here(PathBuf),
    /// To another computer, or the file that names the folder cannot be read. A repository can name any computer, and Windows signs in there at the
    /// first look: so nothing looks, git neither.
    NotFollowed,
    /// There is no `.git`.
    None,
}

pub fn git_folder(root: &Path) -> GitFolder {
    let dot = root.join(".git");
    if dot.is_dir() {
        return GitFolder::Here(dot);
    }
    // a second worktree of a repository has a file there that names its folder
    let Ok(text) = crate::fsio::read_text_capped(&dot, LARGEST_HEAD) else {
        return if fs::symlink_metadata(&dot).is_ok() { GitFolder::NotFollowed } else { GitFolder::None };
    };
    match text.trim().strip_prefix("gitdir:").map(str::trim) {
        // Windows takes any two slashes at the start for the name of a computer
        Some(named) if named.chars().take_while(|c| matches!(c, '/' | '\\')).count() > 1 => GitFolder::NotFollowed,
        Some(named) => GitFolder::Here(root.join(named)),
        None => GitFolder::NotFollowed,
    }
}

/// The branch that a checkout is on, read from its files. `None` for a head that is on no branch.
pub fn of_checkout(root: &Path) -> Option<RunRef> {
    let folder = match git_folder(root) {
        GitFolder::Here(folder) => folder,
        GitFolder::NotFollowed | GitFolder::None => return None,
    };
    let head = crate::fsio::read_text_capped(&folder.join("HEAD"), LARGEST_HEAD).ok()?;
    RunRef::parse(head.trim().strip_prefix("ref: ")?).ok()
}

/// What a person means who runs the workflows of a pull request by hand: the branch `from`, into the main branch of the remote it was cloned
/// from. `None` for the base when the clone does not know that branch.
pub fn as_pull_request(root: &Path, from: Option<&RunRef>) -> Option<RunRef> {
    let head = from.and_then(|at| match at.what() {
        Kind::Branch(name) => Some(name.to_string()),
        _ => None,
    });
    let base = main_of_origin(root);
    // no pull request has the number 0
    RunRef::parse("refs/pull/0/merge").ok()?.between(base.as_deref(), head.as_deref()).ok()
}

/// One place of a pattern, and how often it stands there.
enum Atom {
    One(char),
    Set(Vec<(char, char)>),
    /// `*`: any text without a `/`.
    Part,
    /// `**`: any text.
    Any,
}

struct Piece {
    atom: Atom,
    /// `?` after it: it may be missing. `+` after it: once or more.
    optional: bool,
    repeated: bool,
}

/// The longest pattern that is read; a longer one fits nothing.
const LONGEST_PATTERN: usize = 512;

fn pieces(pattern: &str) -> Option<Vec<Piece>> {
    let chars: Vec<char> = pattern.chars().collect();
    if chars.len() > LONGEST_PATTERN {
        return None;
    }
    let mut out: Vec<Piece> = Vec::new();
    let mut at = 0;
    while at < chars.len() {
        let atom = match chars[at] {
            '\\' => {
                at += 1;
                Atom::One(*chars.get(at)?)
            }
            '*' if chars.get(at + 1) == Some(&'*') => {
                at += 1;
                Atom::Any
            }
            '*' => Atom::Part,
            '[' => {
                let end = chars[at..].iter().position(|c| *c == ']')? + at;
                let inside = &chars[at + 1..end];
                let mut set = Vec::new();
                let mut i = 0;
                while i < inside.len() {
                    if inside.get(i + 1) == Some(&'-') && i + 2 < inside.len() {
                        set.push((inside[i], inside[i + 2]));
                        i += 3;
                    } else {
                        set.push((inside[i], inside[i]));
                        i += 1;
                    }
                }
                at = end;
                Atom::Set(set)
            }
            '?' | '+' if !out.is_empty() => {
                let last = out.last_mut()?;
                if chars[at] == '?' {
                    last.optional = true;
                } else {
                    last.repeated = true;
                }
                at += 1;
                continue;
            }
            other => Atom::One(other),
        };
        out.push(Piece { atom, optional: false, repeated: false });
        at += 1;
    }
    Some(out)
}

/// Whether a name fits a filter of `on:`, as GitHub reads one: `*`, `**`, `?`, `+`, `[...]`. A pattern that is not understood fits nothing.
pub fn fits(pattern: &str, name: &str) -> bool {
    let Some(pieces) = pieces(pattern) else { return false };
    let name: Vec<char> = name.chars().collect();
    // `ends[j]`: the pieces from `i` on fit the letters from `j` on; filled from the last piece to the first
    let mut ends = vec![false; name.len() + 1];
    ends[name.len()] = true;
    for piece in pieces.iter().rev() {
        let one = |c: char| match &piece.atom {
            Atom::One(want) => *want == c,
            Atom::Set(set) => set.iter().any(|(from, to)| (*from..=*to).contains(&c)),
            Atom::Part => c != '/',
            Atom::Any => true,
        };
        let many = piece.repeated || matches!(piece.atom, Atom::Part | Atom::Any);
        let none = piece.optional || matches!(piece.atom, Atom::Part | Atom::Any);
        let mut here = vec![false; name.len() + 1];
        for j in (0..=name.len()).rev() {
            let takes = name.get(j).is_some_and(|c| one(*c));
            // once, and for a repeated piece again from the next letter
            here[j] = (none && ends[j]) || (takes && (ends[j + 1] || (many && here[j + 1])));
        }
        ends = here;
    }
    ends[0]
}

/// Whether a name passes a list of filters: the last one that fits decides, and one with a `!` takes the name out again.
pub fn passes(patterns: &[String], name: &str) -> bool {
    patterns.iter().fold(false, |inside, pattern| match pattern.strip_prefix('!') {
        Some(out) => inside && !fits(out, name),
        None => inside || fits(pattern, name),
    })
}

#[cfg(test)]
#[path = "ci_ref_test.rs"]
mod tests;
