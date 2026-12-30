//! GitHub without GitHub: the calls of a workflow to the API of GitHub, answered from this machine (`door.rs`).
//!
//! The runs are the runs of azci, the artifacts are their folders, a release is a folder of the store, a comment is a line in a file. What a call
//! writes stays on this machine and is told in the report of the step. A call that is not known gets status 501 with its name, and the report
//! names it too: there is no answer that is made up.
//!
//! `github_runs.rs` has the runs and what they made, `github_releases.rs` the releases.

use std::{
    io::Read,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

use azul_crypto::{ct::ct_eq, hash::sha256_parts, vectors::encode_hex};
use serde_json::{json, Value};

use crate::{
    door::{Asked, Provided, Provider, Reply},
    door_http::Answer,
    git::Repository,
    github::Facts,
    github_releases,
    github_rights::{self, May, Rights, UNSAID},
    github_runs,
    job::Store,
    standing::KeptFor,
};

/// The most of a request that is read into memory: a question in JSON.
const LARGEST_QUESTION: u64 = 256 << 10;
/// A few bytes of JSON become a hundred times as many in memory: so many values one question has.
const MOST_VALUES: usize = 10_000;
/// The longest comment, as at GitHub, and the largest record of a repository. Both are far below what is read back.
pub const LONGEST_COMMENT: usize = 65_536;
pub const LARGEST_RECORD: usize = 32 << 20;
/// The most of a file that is given out in an answer.
const LARGEST_FILE: usize = 32 << 20;
/// All patches of a change together: more is left out.
const MOST_OF_PATCHES: usize = 4 << 20;
pub static NO_PATCHES: &str = "the patches of so large a change";
/// What git calls the tree without a file: the parent of the first commit.
static EMPTY_TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";
const MOST_COMMENTS: usize = 10_000;
/// Of so many issues the labels are kept, and so many labels has one, as at GitHub.
const MOST_LABELLED: usize = 2_000;
const MOST_LABELS: usize = 100;
/// So many commits of a branch are listed.
const MOST_COMMITS: usize = 250;
static COMMENTS: &str = "comments.json";
static LABELS: &str = "labels.json";
static STATUSES: &str = "statuses.json";
/// What a request without a page size gets, and the most.
const PAGE: usize = 30;
const LARGEST_PAGE: usize = 100;

/// What the report says when nobody knows here whether GitHub had allowed a call.
pub static ALLOWED: &str = "no word on the rights of the token, and the call was allowed";

/// The answers for one job.
pub struct Local {
    pub store: Store,
    /// The checkout on this machine.
    pub root: PathBuf,
    /// The folder where git is asked for its history: the checkout, or the folder of its repository.
    pub clone: PathBuf,
    /// `owner/name`
    pub repository: String,
    pub facts: Facts,
    /// The origin of the checkout, `github.com/owner/name`: the runs of this repository say the same.
    pub origin: Option<String>,
    /// What the workflow lets the token do.
    pub rights: Rights,
    /// The word that counts as the token of the job.
    pub token: String,
    /// The run is one of a pull request: it reads, and writes comments and labels.
    pub pull: bool,
    /// The checkout of the job keeps no login: a push without one is refused, as at GitHub.
    pub no_login: bool,
    /// The run that the job belongs to.
    pub run: Option<String>,
    /// Starts a run of a workflow file: the file, the ref, the inputs.
    /// Whose kept things the job sees without naming their run.
    pub kept_for: KeptFor,
    pub dispatch: Box<dyn Fn(&str, &str, &[(String, String)]) -> Result<String, String> + Send + Sync>,
}

/// An answer that a function gives: `Err` is an answer too.
pub type Said = Result<Provided, Answer>;

pub fn good(value: &Value) -> Said {
    Ok(Provided::whole(Answer::json(200, value)))
}

pub fn wrote(answer: Answer, what: String) -> Said {
    Ok(Provided { reply: Reply::Whole(answer), wrote: Some(what), unknown: None })
}

pub fn missing() -> Answer {
    Answer::error(404, "Not Found")
}

/// Something on this machine went wrong; the text is for a person.
pub fn broken(why: impl std::fmt::Display) -> Answer {
    Answer::error(500, &format!("azci: {why}"))
}

/// A number for something that has none here: the same for the same words, below 2^53 so that JavaScript reads it, above every code of a run.
pub fn number_of(words: &[&str]) -> u64 {
    let parts: Vec<&[u8]> = words.iter().flat_map(|word| [word.as_bytes(), &[0u8][..]]).collect();
    let digest = sha256_parts(&parts);
    let mut bytes = [0u8; 8];
    bytes.copy_from_slice(&digest[..8]);
    (1 << 51) | (u64::from_be_bytes(bytes) >> 13)
}

/// Makes room for one more record: the oldest go when there are `most` of them, or when they fill half of what a record may have.
pub fn make_room(list: &mut Vec<Value>, most: usize) {
    let sizes: Vec<usize> = list.iter().map(|one| one.to_string().len()).collect();
    let mut bytes: usize = sizes.iter().sum();
    let mut old = (list.len() + 1).saturating_sub(most);
    bytes -= sizes[..old].iter().sum::<usize>();
    while old < sizes.len() && bytes > LARGEST_RECORD / 2 {
        bytes -= sizes[old];
        old += 1;
    }
    list.drain(..old);
}

/// A changed file with its hunks, when there are any.
pub fn with_patch(mut one: Value, patches: Option<&std::collections::HashMap<String, String>>) -> Value {
    if let Some(patch) = one["filename"].as_str().and_then(|path| patches?.get(path)) {
        one["patch"] = json!(patch);
    }
    one
}

/// The page that a request asks for, with the links to the others.
pub fn paged(asked: &Asked<'_>, list: Vec<Value>, wrap: Option<&str>) -> Said {
    paged_as(asked, list, wrap, |one| one)
}

/// [`paged`], and only the records of the page become what is `shown`.
pub fn paged_as(asked: &Asked<'_>, list: Vec<Value>, wrap: Option<&str>, shown: impl Fn(Value) -> Value) -> Said {
    let number = |name: &str, other: usize| asked.asks(name).and_then(|text| text.parse::<usize>().ok()).unwrap_or(other);
    let size = number("per_page", PAGE).clamp(1, LARGEST_PAGE);
    let page = number("page", 1).max(1);
    let total = list.len();
    let last = total.div_ceil(size).max(1);
    let some: Vec<Value> = list.into_iter().skip((page - 1).saturating_mul(size)).take(size).map(shown).collect();
    let value = match wrap {
        Some(name) => json!({"total_count": total, name: some}),
        None => json!(some),
    };
    let mut answer = Answer::json(200, &value);
    let others: Vec<String> = asked.query.iter().filter(|(name, _)| name != "page").map(|(name, value)| format!("{}={}", encoded(name), encoded(value))).collect();
    let link = |page: usize, rel: &str| {
        let query = others.iter().cloned().chain([format!("page={page}")]).collect::<Vec<_>>().join("&");
        format!("<https://{}{}?{query}>; rel=\"{rel}\"", asked.host, asked.head.path())
    };
    let mut links = Vec::new();
    if page > 1 {
        links.extend([link(page - 1, "prev"), link(1, "first")]);
    }
    if page < last {
        links.extend([link(page + 1, "next"), link(last, "last")]);
    }
    if !links.is_empty() {
        answer = answer.with("Link", links.join(", "));
    }
    Ok(Provided::whole(answer))
}

/// The names in a list of labels: of texts, or of objects with a name.
pub fn label_names(list: Value) -> Vec<String> {
    list.as_array().into_iter().flatten().filter_map(|one| one.as_str().or_else(|| one["name"].as_str()).map(str::to_string)).collect()
}

/// A word of an address.
pub fn encoded(text: &str) -> String {
    text.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { char::from(b).to_string() } else { format!("%{b:02X}") }).collect()
}

/// The question of a request, an object.
pub fn question(body: &mut dyn Read) -> Result<Value, Answer> {
    let mut bytes = Vec::new();
    body.take(LARGEST_QUESTION + 1).read_to_end(&mut bytes).map_err(|_| Answer::error(400, "azci: the request was cut"))?;
    if bytes.len() as u64 > LARGEST_QUESTION {
        return Err(Answer::error(413, "azci: the request is too large"));
    }
    if bytes.is_empty() {
        return Ok(json!({}));
    }
    small_json(&bytes).filter(Value::is_object).ok_or_else(|| Answer::error(400, "Problems parsing JSON"))
}

/// JSON of a guest, when it is not made to fill the memory.
pub fn small_json(bytes: &[u8]) -> Option<Value> {
    if bytes.iter().filter(|byte| matches!(byte, b'{' | b'[' | b',')).count() > MOST_VALUES {
        return None;
    }
    serde_json::from_slice(bytes).ok()
}

/// A call that azci has no answer for.
pub fn unknown(what: &str) -> Provided {
    Provided { reply: Reply::Whole(Answer::error(501, &format!("azci does not answer {what}: nothing was done. GitHub was not asked"))), wrote: None, unknown: Some(format!("no answer for {what}")) }
}

/// An answer that is right for this machine and that GitHub may give in another way: the report says what is not known here.
pub fn but(said: Said, what: &str) -> Said {
    let mut provided = said.unwrap_or_else(Provided::whole);
    provided.unknown = Some(what.to_string());
    Ok(provided)
}

/// [`but`] for a question that found nothing here: a list without an entry, a name that is not there.
pub fn only_here(said: Said, what: &str) -> Said {
    let nothing = match &said {
        Err(answer) => answer.status == 404,
        Ok(Provided { reply: Reply::Whole(answer), .. }) => answer.status == 200 && (answer.body == b"[]" || answer.body.starts_with(b"{\"total_count\":0")),
        Ok(_) => false,
    };
    if nothing { but(said, what) } else { said }
}

/// Names a call without the names in it: `GET repos/{repo}/issues/{n}/events`.
fn shape(method: &str, parts: &[&str]) -> String {
    let shown: Vec<String> = parts.iter().map(|part| if part.bytes().all(|b| b.is_ascii_digit()) && !part.is_empty() { "{n}".to_string() } else { crate::textfmt::cut(part, 40) }).collect();
    format!("{method} {}", shown.join("/"))
}

impl Local {
    /// The folder of what this repository has here.
    pub fn folder(&self) -> PathBuf {
        let safe = |part: &str| part.to_ascii_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') { c } else { '_' }).collect::<String>();
        let (owner, name) = self.repository.split_once('/').unwrap_or(("", &self.repository));
        // two names that become one text by this have another end
        self.store.root.join("github").join(format!("{}-{}-{}", safe(owner), safe(name), &encode_hex(&sha256_parts(&[self.repository.to_ascii_lowercase().as_bytes()]))[..8]))
    }

    pub fn locked<T>(&self, work: impl FnOnce(&Path) -> Result<T, Answer>) -> Result<T, Answer> {
        let folder = self.folder();
        crate::private::make_folder(&folder).map_err(|e| broken(crate::fsio::io_error(&folder, &e)))?;
        let mut said = None;
        crate::fsio::locked(&folder.join("lock"), || {
            said = Some(work(&folder));
            Ok(())
        })
        .map_err(broken)?;
        said.unwrap_or_else(|| Err(broken("nothing was done")))
    }

    /// The address of something of the repository in the API.
    pub fn url(&self, rest: &str) -> String {
        format!("https://api.github.com/repos/{}{rest}", self.repository)
    }

    pub fn page(&self, rest: &str) -> String {
        format!("https://github.com/{}{rest}", self.repository)
    }

    /// A record of the store; the empty value `other` when there is none.
    pub fn record(&self, file: &Path, other: Value) -> Result<Value, Answer> {
        if !file.exists() {
            return Ok(other);
        }
        let text = crate::fsio::read_text_capped(file, 64 << 20).map_err(broken)?;
        serde_json::from_str(&text).map_err(|_| broken(format!("{} is no record", file.display())))
    }

    pub fn keep(&self, file: &Path, value: &Value) -> Result<(), Answer> {
        let text = value.to_string();
        if text.len() > LARGEST_RECORD {
            return Err(Answer::error(403, "azci: this machine keeps no more of these for the repository"));
        }
        crate::fsio::write_private(file, text).map_err(broken)
    }

    /// git in the clone, which reads what jobs have pushed here too.
    fn in_the_clone(&self, clone: &Repository) -> Command {
        let mut command = clone.command();
        if let Some(objects) = self.pushed_objects() {
            command.env("GIT_ALTERNATE_OBJECT_DIRECTORIES", objects);
        }
        let (name, most) = crate::github_git::LARGEST_IN_MEMORY;
        command.env(name, most);
        command
    }

    pub fn git(&self, args: &[&str]) -> Option<Vec<u8>> {
        crate::git::out(self.in_the_clone(&Repository::at(&self.clone).ok()?).args(args)).ok()
    }

    /// What git prints, when it is no more than `most` bytes.
    pub fn git_text(&self, args: &[&str], most: usize) -> Option<Vec<u8>> {
        let clone = Repository::at(&self.clone).ok()?;
        let mut child = self.in_the_clone(&clone).args(args).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
        let mut bytes = Vec::new();
        let read = child.stdout.take().map(|out| out.take(most as u64 + 1).read_to_end(&mut bytes));
        let whole = matches!(read, Some(Ok(_))) && bytes.len() <= most;
        if !whole {
            let _ = child.kill();
        }
        (child.wait().ok()?.success() && whole).then_some(bytes)
    }

    pub fn git_line(&self, args: &[&str]) -> Option<String> {
        self.git(args).map(|out| String::from_utf8_lossy(&out).trim().to_string())
    }

    /// The commit that a name means: a branch of the remote or of this clone, a tag, a commit.
    pub fn commit_of(&self, name: &str) -> Option<String> {
        if name.is_empty() || name.starts_with('-') || name.len() > 256 || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-/+@".contains(&b)) || name.contains("..") || name.contains("@{") {
            return None;
        }
        let found = self.commit_in_the_clone(name);
        // the name of a commit is that commit, whatever a job has called so
        if found.as_deref() == Some(name) {
            return found;
        }
        let bare = name.strip_prefix("refs/heads/").or_else(|| name.strip_prefix("heads/")).unwrap_or(name);
        let tag = name.strip_prefix("refs/tags/").or_else(|| name.strip_prefix("tags/")).unwrap_or(name);
        let here = self.refs_here();
        // where a job has put it, as long as the clone has it where it was then
        let moved = [format!("refs/heads/{bare}"), format!("refs/tags/{tag}")].iter().find_map(|full| here.get(full).filter(|one| one["was"].as_str() == self.real_ref(full).as_deref()).cloned());
        moved.map_or(found, |one| one["sha"].as_str().and_then(|id| self.commit_under(id)))
    }

    /// The commit that an object is, or that a tag with a message is on.
    fn commit_under(&self, id: &str) -> Option<String> {
        self.git_line(&["rev-parse", "--verify", "-q", "--end-of-options", &format!("{id}^{{commit}}")])
    }

    /// The same for many at once.
    fn commits_under(&self, ids: Vec<&str>) -> std::collections::HashMap<String, String> {
        if ids.is_empty() {
            return Default::default();
        }
        let asked: String = ids.iter().map(|id| format!("{id}^{{commit}}\n")).collect();
        let Ok(clone) = Repository::at(&self.clone) else { return Default::default() };
        let said = crate::git::fed(self.in_the_clone(&clone).args(["cat-file", "--batch-check=%(objectname)"]), asked.as_bytes()).unwrap_or_default();
        let said = String::from_utf8_lossy(&said);
        ids.into_iter().zip(said.lines()).filter(|(_, line)| !line.ends_with(" missing")).map(|(id, line)| (id.to_string(), line.to_string())).collect()
    }

    /// The commits of all branches and tags as the clone has them, by `refs/heads/NAME` and `refs/tags/NAME`: see [`Local::real_ref`].
    pub fn real_refs(&self) -> std::collections::HashMap<String, String> {
        let far = self.names_of_the_clone("refs/remotes/origin");
        let heads = if far.is_empty() { self.names_of_the_clone("refs/heads") } else { far };
        let named = |kind: &'static str| move |(name, commit): (String, String)| (format!("refs/{kind}/{name}"), commit);
        heads.into_iter().map(named("heads")).chain(self.tags_told().into_iter().map(named("tags"))).collect()
    }

    /// The commit of `refs/heads/NAME` or `refs/tags/NAME` as the clone has it: of the origin, else its own. A tag that is not told ([`Local::is_told`]) is
    /// not there.
    pub fn real_ref(&self, full: &str) -> Option<String> {
        let at = |full: &str| self.git_line(&["rev-parse", "--verify", "-q", "--end-of-options", &format!("{full}^{{commit}}")]);
        match full.strip_prefix("refs/heads/") {
            Some(bare) if self.git_line(&["for-each-ref", "--count=1", "refs/remotes/origin"]).is_some_and(|line| !line.is_empty()) => at(&format!("refs/remotes/origin/{bare}")),
            Some(_) => at(full),
            None => at(full).filter(|commit| self.is_told(commit)),
        }
    }

    pub fn commit_in_the_clone(&self, name: &str) -> Option<String> {
        let bare = name.strip_prefix("refs/heads/").or_else(|| name.strip_prefix("heads/")).unwrap_or(name);
        let tag = name.strip_prefix("refs/tags/").or_else(|| name.strip_prefix("tags/")).unwrap_or(name);
        // of its other names (`stash`, say) the clone tells nobody
        let itself = name.starts_with("origin/") || name.starts_with("refs/remotes/origin/") || (name.len() >= 4 && name.bytes().all(|b| b.is_ascii_hexdigit()));
        // where the run is: the clone can be the one of another checkout
        let here = || if name == "HEAD" { self.commit_under(self.facts.field("sha").unwrap_or(name)) } else { None };
        here()
            .or_else(|| self.commit_under(&format!("refs/remotes/origin/{bare}")))
            .or_else(|| self.commit_under(&format!("refs/heads/{bare}")).filter(|commit| self.is_told(commit)))
            .or_else(|| self.commit_under(&format!("refs/tags/{tag}")).filter(|commit| self.is_told(commit)))
            .or_else(|| if itself { self.commit_under(name).filter(|commit| self.is_told(commit)) } else { None })
    }

    /// Whether a job is told of a commit of the clone. It is told of what GitHub has too: the history of the branches of the origin, of the commit that the
    /// run is on, and of what a job has pushed here. The clone holds more: branches and tags that the person never published. git does not write down which
    /// tags the origin has, so a tag counts by its commit, and one beside all branches of the origin is not told. Without one branch of the origin nothing
    /// says what is published, and the branches and tags of the clone count, as in [`Local::real_refs`].
    pub fn is_told(&self, commit: &str) -> bool {
        let ids = self.ids_told();
        if ids.iter().any(|id| id == commit) {
            return true;
        }
        let published: &[&str] = if self.has_an_origin() { &["--remotes=origin"] } else { &["--branches", "--tags"] };
        let words: Vec<&str> = ["rev-list", "--ignore-missing", "--max-count=1", commit, "--not"].iter().chain(published).copied().chain(ids.iter().map(String::as_str)).collect();
        // nothing is left of its history without all that is told
        self.git_line(&words).is_some_and(|left| left.is_empty())
    }

    /// Whether the clone knows a branch of the origin.
    fn has_an_origin(&self) -> bool {
        !self.names_of_the_clone("refs/remotes/origin").is_empty()
    }

    /// The tags of the clone that a job is told of, with their commits: all of them asked at once. A tag on something that is no commit is not told.
    fn tags_told(&self) -> Vec<(String, String)> {
        let all = self.names_of_the_clone("refs/tags");
        if all.is_empty() || !self.has_an_origin() {
            return all;
        }
        let ids = self.ids_told();
        let words: Vec<&str> = ["rev-list", "--ignore-missing", "--tags", "--not", "--remotes=origin"].into_iter().chain(ids.iter().map(String::as_str)).collect();
        // without an answer none is told
        let Some(private) = self.git_line(&words) else { return Vec::new() };
        let private: std::collections::HashSet<&str> = private.lines().collect();
        let commits = self.commits_under(all.iter().map(|(_, id)| id.as_str()).collect());
        all.into_iter().filter(|(_, id)| commits.get(id) == Some(id) && !private.contains(id.as_str())).collect()
    }

    /// The commits that the run itself, its event and its jobs name.
    fn ids_told(&self) -> Vec<String> {
        let event = self.facts.event.as_ref();
        let of_event = ["/before", "/after", "/pull_request/base/sha", "/pull_request/head/sha"].iter().filter_map(|at| event?.pointer(at)?.as_str()).map(str::to_string);
        let of_jobs = self.refs_here().into_iter().filter_map(|(_, one)| one["sha"].as_str().map(str::to_string));
        self.facts.field("sha").map(str::to_string).into_iter().chain(of_event).chain(of_jobs).filter(|id| matches!(id.len(), 40 | 64) && id.bytes().all(|b| b.is_ascii_hexdigit())).collect()
    }

    /// The commit of a branch, and whether the origin has the branch. The one that this run is on is where the run is.
    pub fn branch(&self, name: &str) -> Option<(String, bool)> {
        self.commit_of(name)?;
        let bare = name.strip_prefix("refs/heads/").unwrap_or(name);
        let at = |full: String| self.git(&["show-ref", "--verify", "--quiet", &full]).and_then(|_| self.commit_of(&full));
        let far = at(format!("refs/remotes/origin/{bare}"));
        let own = (!self.pull && self.facts.field("ref") == Some(&format!("refs/heads/{bare}"))).then(|| self.facts.field("sha").and_then(|sha| self.commit_of(sha))).flatten();
        let full = format!("refs/heads/{bare}");
        let made = self.refs_here().get(&full).is_some_and(|one| one["sha"].is_string() && one["was"].as_str() == self.real_ref(&full).as_deref());
        if made {
            return self.commit_of(&full).map(|sha| (sha, true));
        }
        let known = far.is_some() || own.is_some() || self.names_of_the_clone("refs/remotes/origin").is_empty();
        own.or(far).or_else(|| at(format!("refs/heads/{bare}"))).map(|sha| (sha, known))
    }

    /// How many commits a branch has that its base has not.
    pub fn ahead(&self, base: &str, head: &str) -> Option<u64> {
        self.git_line(&["rev-list", "--count", "--end-of-options", &format!("{base}..{head}")])?.parse().ok()
    }

    /// A branch or a tag as a run may start on it, in full: a branch of the origin, the branch that this very run is on, a tag. A bare commit is none, and
    /// neither is a branch that only this clone has: the changes of a stranger lie there when somebody looked at a pull request.
    pub fn runs_on(&self, name: &str) -> Option<String> {
        self.commit_of(name)?;
        let has = |full: String| self.git(&["show-ref", "--verify", "--quiet", &full]).is_some().then_some(full);
        let tag = name.strip_prefix("refs/tags/");
        let branch = name.strip_prefix("refs/heads/").or_else(|| tag.is_none().then_some(name));
        if let Some(branch) = branch {
            let own = format!("refs/heads/{branch}");
            if !self.pull && self.facts.field("ref") == Some(&own) {
                return has(own);
            }
            let far = has(format!("refs/remotes/origin/{branch}"));
            if far.is_some() {
                return far;
            }
            if self.names_of_the_clone("refs/remotes/origin").is_empty() && has(own.clone()).is_some() {
                return Some(own);
            }
        }
        if name.starts_with("refs/heads/") { None } else { has(format!("refs/tags/{}", tag.unwrap_or(name))) }
    }

    /// A file of a commit as text.
    pub fn file_at(&self, commit: &str, path: &str) -> Option<String> {
        let object = format!("{commit}:{path}");
        let size = self.git_line(&["cat-file", "-s", &object])?.parse::<u64>().ok()?;
        (size <= LARGEST_QUESTION * 4).then(|| self.git(&["cat-file", "blob", &object]).and_then(|bytes| String::from_utf8(bytes).ok())).flatten()
    }

    fn commit(&self, name: &str) -> Said {
        let sha = self.commit_of(name).ok_or_else(missing)?;
        let mut one = self.commits_json(&["-n", "1", "--end-of-options", &sha]).and_then(|mut list| list.pop()).ok_or_else(missing)?;
        one["files"] = json!(self.changed(one["parents"][0]["sha"].as_str().unwrap_or(EMPTY_TREE), &sha).unwrap_or_default());
        good(&one)
    }

    /// The branches and tags below a folder of refs, with their commits, and what a job has made of them here.
    pub fn names(&self, folder: &str) -> Vec<(String, String)> {
        let mut list = if folder == "refs/tags" { self.tags_told() } else { self.names_of_the_clone(folder) };
        let kind = if folder == "refs/tags" { "refs/tags/" } else { "refs/heads/" };
        let here = self.refs_here();
        let commits = self.commits_under(here.values().filter_map(|one| one["sha"].as_str()).collect());
        for (full, one) in here {
            let Some(name) = full.strip_prefix(kind) else { continue };
            let at = list.iter().position(|(there, _)| there == name);
            if at.map(|at| list[at].1.as_str()) != one["was"].as_str() {
                continue;
            }
            match (at, one["sha"].as_str().and_then(|id| commits.get(id).cloned())) {
                (Some(at), Some(sha)) => list[at].1 = sha,
                (Some(at), None) => _ = list.remove(at),
                (None, Some(sha)) => list.push((name.to_string(), sha)),
                (None, None) => {}
            }
        }
        list
    }

    fn names_of_the_clone(&self, folder: &str) -> Vec<(String, String)> {
        let text = self.git_line(&["for-each-ref", "--format=%(refname)%00%(objectname)%00%(*objectname)", folder]).unwrap_or_default();
        text.lines()
            .filter_map(|line| {
                let mut parts = line.split('\0');
                let (name, own, inner) = (parts.next()?, parts.next()?, parts.next()?);
                Some((name.strip_prefix(folder)?.trim_start_matches('/').to_string(), if inner.is_empty() { own } else { inner }.to_string()))
            })
            .collect()
    }

    pub fn branches(&self) -> Vec<(String, String)> {
        let far = self.names_of_the_clone("refs/remotes/origin").iter().any(|(name, _)| name != "HEAD");
        self.names(if far { "refs/remotes/origin" } else { "refs/heads" }).into_iter().filter(|(name, _)| !far || name != "HEAD").collect()
    }

    pub fn main_branch(&self) -> String {
        let of_origin = self.git_line(&["symbolic-ref", "-q", "refs/remotes/origin/HEAD"]).and_then(|full| full.strip_prefix("refs/remotes/origin/").map(str::to_string));
        of_origin.unwrap_or_else(|| ["main", "master"].iter().find(|name| self.commit_of(name).is_some()).unwrap_or(&"main").to_string())
    }

    pub fn repository_json(&self) -> Value {
        let (owner, name) = self.repository.split_once('/').unwrap_or(("", &self.repository));
        json!({
            "id": number_of(&["repository", &self.repository]), "name": name, "full_name": self.repository, "owner": {"login": owner},
            "html_url": self.page(""), "url": self.url(""), "default_branch": self.main_branch(), "clone_url": self.page(".git"),
        })
    }

    /// A file of a commit, as `contents/PATH` gives it.
    fn contents(&self, asked: &Asked<'_>, path: &[&str]) -> Said {
        let sha = match asked.asks("ref") {
            Some(name) => self.commit_of(name),
            None => self.commit_of(&self.main_branch()),
        }
        .ok_or_else(missing)?;
        let path = path.join("/");
        if path.is_empty() {
            return self.folder_at(&sha, "");
        }
        if path.split('/').any(|part| matches!(part, "" | "." | "..")) || path.contains(['\0', '\n']) {
            return Err(missing());
        }
        let object = format!("{sha}:{path}");
        match self.git_line(&["cat-file", "-t", &object]).as_deref() {
            Some("blob") => {}
            Some("tree") => return self.folder_at(&sha, &path),
            Some(_) => return Ok(unknown("a submodule (contents)")),
            None => return Err(missing()),
        }
        let size = self.git_line(&["cat-file", "-s", &object]).and_then(|size| size.parse::<usize>().ok()).unwrap_or(usize::MAX);
        if size > LARGEST_FILE {
            return Err(Answer::error(403, "azci: the file is too large for this call"));
        }
        let bytes = self.git(&["cat-file", "blob", &object]).ok_or_else(missing)?;
        if asked.head.header("accept").is_some_and(|accept| accept.contains("raw")) {
            return Ok(Provided::whole(Answer { status: 200, headers: vec![("Content-Type".to_string(), "application/vnd.github.raw; charset=utf-8".to_string())], body: bytes }));
        }
        good(&json!({
            "type": "file", "encoding": "base64", "size": bytes.len(), "name": path.rsplit('/').next(), "path": path, "content": crate::cache_goprog::base64_encode(&bytes),
            "sha": self.git_line(&["rev-parse", &object]), "url": self.url(&format!("/contents/{path}?ref={sha}")),
        }))
    }

    fn files_of_pull(&self, asked: &Asked<'_>, pull: &Value) -> Said {
        let side = |name: &str| pull[name].as_str().and_then(|sha| self.commit_of(sha));
        let (Some(base), Some(head)) = (side("base_sha"), side("head_sha")) else { return Ok(unknown("the files of a pull request whose commits are not in this clone")) };
        let from = self.git_line(&["merge-base", &base, &head]).ok_or_else(|| broken("git merge-base"))?;
        let patches = self.patches(&from, &head);
        let left_out = patches.is_none();
        let said = paged_as(asked, self.changed(&from, &head).ok_or_else(|| broken("git diff"))?, None, |one| with_patch(one, patches.as_ref()));
        if left_out { but(said, NO_PATCHES) } else { said }
    }

    /// The hunks of every changed file by its path, from one run of git; `None`: it is too much for an answer.
    pub fn patches(&self, from: &str, to: &str) -> Option<std::collections::HashMap<String, String>> {
        // git: two commits are compared, and no files
        let text = self.git_text(&["-c", "core.quotePath=false", "diff", "--no-ext-diff", "--no-textconv", "--no-color", "--no-renames", "--src-prefix=a/", "--dst-prefix=b/", from, to], MOST_OF_PATCHES)?;
        let text = String::from_utf8_lossy(&text);
        // a line of a file has a sign in front, so only git begins one like this
        let part = |part: &str| {
            let at = part.find("\n@@ ")?;
            let named = |mark: &str| part[..at].lines().find_map(|line| line.strip_prefix(mark)).map(|path| path.trim_end_matches('\t').to_string());
            Some((named("+++ b/").or_else(|| named("--- a/"))?, part[at + 1..].trim_end_matches('\n').to_string()))
        };
        Some(format!("\n{text}").split("\ndiff --git ").filter_map(part).collect())
    }

    /// `contents/FOLDER`: what lies in it.
    fn folder_at(&self, sha: &str, path: &str) -> Said {
        let text = self.git(&["ls-tree", "-z", "--long", &format!("{sha}:{path}")]).ok_or_else(missing)?;
        let one = |line: &str| {
            let (head, name) = line.split_once('\t')?;
            let words: Vec<&str> = head.split_whitespace().collect();
            let [mode, kind, id, size] = words[..] else { return None };
            let what = match (mode, kind) {
                ("120000", _) => "symlink",
                (_, "tree") => "dir",
                (_, "commit") => "submodule",
                _ => "file",
            };
            let whole = if path.is_empty() { name.to_string() } else { format!("{path}/{name}") };
            Some(json!({"type": what, "name": name, "path": whole, "sha": id, "size": size.parse::<u64>().unwrap_or(0), "url": self.url(&format!("/contents/{whole}?ref={sha}")), "html_url": self.page(&format!("/blob/{sha}/{whole}"))}))
        };
        good(&json!(String::from_utf8_lossy(&text).split('\0').filter_map(one).collect::<Vec<_>>()))
    }

    /// The files that a branch has changed since it left its base.
    pub fn changed_by(&self, base: &str, head: &str) -> Option<Vec<Value>> {
        let (base, head) = (self.commit_of(base)?, self.commit_of(head)?);
        self.changed(&self.git_line(&["merge-base", &base, &head])?, &head)
    }

    /// What a branch has changed since it left its base, as a text: a diff, or a patch for each commit.
    pub fn text_of(&self, base: &str, head: &str, patch: bool) -> Said {
        let from = self.commit_of(base).zip(self.commit_of(head)).and_then(|(base, head)| Some((self.git_line(&["merge-base", &base, &head])?, head)));
        let Some((from, head)) = from else { return Ok(unknown("the diff of a pull request whose commits are not in this clone")) };
        // the settings of the person do not change what a client reads
        let form = ["--no-ext-diff", "--no-textconv", "--no-color", "--src-prefix=a/", "--dst-prefix=b/"];
        let span = format!("{from}..{head}");
        // git: two commits are compared, and no files
        let text = if patch { self.git_text(&[&["format-patch", "--stdout"][..], &form, &[&span]].concat(), LARGEST_FILE) } else { self.git_text(&[&["diff"][..], &form, &[&from, &head]].concat(), LARGEST_FILE) };
        let body = text.ok_or_else(|| Answer::error(406, "azci: the diff is too large for this call"))?;
        Ok(Provided::whole(Answer { status: 200, headers: vec![("Content-Type".to_string(), format!("application/vnd.github.v3.{}; charset=utf-8", if patch { "patch" } else { "diff" }))], body }))
    }

    /// The commits of a branch since its base, as GraphQL lists them, at most [`MOST_COMMITS`]; `None`: they are not in this clone.
    pub fn commits_between(&self, base: &str, head: &str) -> Option<Vec<Value>> {
        let (base, head) = (self.commit_of(base)?, self.commit_of(head)?);
        let text = self.git_line(&["log", "--reverse", "-n", &MOST_COMMITS.to_string(), "--format=%H%x00%s%x00%aI%x00%an%x00%ae", &format!("{base}..{head}")])?;
        let one = |line: &str| {
            let parts: Vec<&str> = line.split('\0').collect();
            let [oid, subject, at, name, mail] = parts[..] else { return None };
            Some(json!({"commit": {"oid": oid, "messageHeadline": subject, "messageBody": "", "committedDate": at, "authoredDate": at, "authors": {"nodes": [{"name": name, "email": mail, "user": {"id": "", "login": ""}}]}, "__typename": "Commit"}}))
        };
        Some(text.lines().filter_map(one).collect())
    }

    /// The files that changed between two commits.
    pub fn changed(&self, from: &str, to: &str) -> Option<Vec<Value>> {
        // git: two commits are compared, and no files
        let counted = self.git(&["diff", "--no-ext-diff", "--no-textconv", "--no-renames", "--numstat", "-z", from, to])?;
        // git: two commits are compared, and no files
        let stated = self.git(&["diff", "--no-ext-diff", "--no-textconv", "--no-renames", "--name-status", "-z", from, to])?;
        let stated = String::from_utf8_lossy(&stated).into_owned();
        let mut words = stated.split('\0');
        let mut states = std::collections::HashMap::new();
        while let (Some(state), Some(name)) = (words.next(), words.next()) {
            states.insert(name.to_string(), match state { "A" => "added", "D" => "removed", _ => "modified" });
        }
        Some(String::from_utf8_lossy(&counted)
            .split('\0')
            .filter_map(|line| {
                let mut parts = line.splitn(3, '\t');
                let (more, less, name) = (parts.next()?, parts.next()?, parts.next()?);
                let (more, less) = (more.parse::<u64>().unwrap_or(0), less.parse::<u64>().unwrap_or(0));
                Some(json!({"filename": name, "status": states.get(name).copied().unwrap_or("modified"), "additions": more, "deletions": less, "changes": more + less}))
            })
            .collect())
    }

    /// The comments that were written here, each with the number of its issue or its pull request.
    pub fn all_comments(&self) -> Result<Vec<Value>, Answer> {
        Ok(self.record(&self.folder().join(COMMENTS), json!([]))?.as_array().cloned().unwrap_or_default())
    }

    pub fn add_comment(&self, issue: u64, text: &str) -> Result<Value, Answer> {
        self.locked(|folder| {
            let file = folder.join(COMMENTS);
            let mut list = self.all_comments()?;
            let now = crate::clock::iso_time(crate::clock::now_ms());
            let id = number_of(&["comment", &issue.to_string(), &now, &list.last().map_or(0, |one| one["id"].as_u64().unwrap_or(0)).to_string()]);
            make_room(&mut list, MOST_COMMENTS);
            let one = json!({
                "id": id, "node_id": format!("IC_{id}"), "issue": issue, "body": text, "user": {"login": "github-actions[bot]", "type": "Bot"}, "created_at": now, "updated_at": now,
                "html_url": self.page(&format!("/issues/{issue}#issuecomment-{id}")), "url": self.url(&format!("/issues/comments/{id}")), "issue_url": self.url(&format!("/issues/{issue}")),
            });
            list.push(one.clone());
            self.keep(&file, &json!(list))?;
            Ok(one)
        })
    }

    /// Changes a comment that was written here; the empty value takes it out.
    pub fn change_comment(&self, id: u64, change: impl FnOnce(&mut Value)) -> Result<Value, Answer> {
        self.locked(|folder| {
            let mut list = self.all_comments()?;
            let one = list.iter_mut().find(|one| one["id"].as_u64() == Some(id)).ok_or_else(missing)?;
            change(one);
            let now = one.clone();
            list.retain(|one| !one.is_null());
            self.keep(&folder.join(COMMENTS), &json!(list))?;
            Ok(now)
        })
    }

    /// The labels of an issue or a pull request: those that its event brought, and what was changed here.
    pub fn labels_of(&self, issue: u64) -> Result<Vec<String>, Answer> {
        self.kept_labels().map(|all| self.labels_in(&all, issue))
    }

    /// The labels that were changed here: a list for each number.
    pub fn kept_labels(&self) -> Result<Value, Answer> {
        self.record(&self.folder().join(LABELS), json!({}))
    }

    /// [`Local::labels_of`] with what [`Local::kept_labels`] gave.
    pub fn labels_in(&self, all: &Value, issue: u64) -> Vec<String> {
        let one = &all[issue.to_string()];
        let of_event = || self.facts.event.as_ref().map(|event| [&event["pull_request"], &event["issue"]]).into_iter().flatten().find(|one| one["number"].as_u64() == Some(issue)).map(|one| one["labels"].clone()).unwrap_or_default();
        label_names(if self.has_own_labels(all, issue) { one["names"].clone() } else { of_event() })
    }

    /// Whether the labels of a number were changed here, and nothing has happened to it at GitHub since.
    pub fn has_own_labels(&self, all: &Value, issue: u64) -> bool {
        let one = &all[issue.to_string()];
        one["names"].is_array() && self.counts(issue, one)
    }

    /// Changes them, and says what they are then.
    pub fn set_labels(&self, issue: u64, change: impl FnOnce(&mut Vec<String>) -> Result<(), Answer>) -> Result<Vec<String>, Answer> {
        self.locked(|folder| {
            let file = folder.join(LABELS);
            let mut all = self.kept_labels()?;
            let mut list = self.labels_in(&all, issue);
            change(&mut list)?;
            list.sort();
            list.dedup();
            if list.len() > MOST_LABELS || list.iter().any(|name| name.is_empty() || name.chars().count() > MOST_LABELS) {
                return Err(Answer::error(422, "Validation Failed: too many labels, or one that is empty or too long"));
            }
            if let Some(kept) = all.as_object_mut() {
                while kept.len() >= MOST_LABELLED {
                    let Some(oldest) = kept.keys().filter_map(|key| key.parse::<u64>().ok()).filter(|number| *number != issue).min() else { break };
                    kept.remove(&oldest.to_string());
                }
            }
            all[issue.to_string()] = json!({"names": list, "at": self.event_at(issue)});
            self.keep(&file, &all)?;
            Ok(list)
        })
    }

    /// Every label that some issue has here.
    pub fn all_labels(&self) -> Result<Vec<String>, Answer> {
        let all = self.kept_labels()?;
        let of_event = self.facts.event.as_ref().map(|event| [event["pull_request"]["labels"].clone(), event["issue"]["labels"].clone()]).into_iter().flatten();
        let names: std::collections::BTreeSet<String> = all.as_object().into_iter().flatten().map(|(_, one)| one["names"].clone()).chain(of_event).flat_map(label_names).collect();
        Ok(names.into_iter().collect())
    }

    /// The comments that were written here. Each has the number of its issue.
    fn comments(&self, asked: &Asked<'_>, rest: &[&str], body: &mut dyn Read) -> Option<Said> {
        let file = self.folder().join(COMMENTS);
        let load = || self.all_comments();
        let text_of = |body: &mut dyn Read| question(body)?["body"].as_str().filter(|text| !text.is_empty() && text.len() <= LONGEST_COMMENT).map(str::to_string).ok_or_else(|| Answer::error(422, "Validation Failed: body is missing or too long"));
        let now = crate::clock::iso_time(crate::clock::now_ms());
        Some(match (asked.method, rest) {
            ("GET", ["issues", number, "comments"]) => but(
                load().and_then(|list| paged(asked, list.into_iter().filter(|one| one["issue"].as_u64().is_some_and(|there| there.to_string() == *number)).collect(), None)),
                "the comments that were written here and no others",
            ),
            ("POST", ["issues", number, "comments"]) => {
                let Ok(issue) = number.parse::<u64>() else { return Some(Err(missing())) };
                text_of(body).and_then(|text| self.add_comment(issue, &text)).and_then(|one| wrote(Answer::json(201, &one), format!("a comment on #{issue}, kept on this machine")))
            }
            (method, ["issues", "comments", id]) => {
                let at = |list: &[Value]| list.iter().position(|one| one["id"].as_u64().is_some_and(|there| there.to_string() == *id)).ok_or_else(missing);
                match method {
                    "GET" => load().and_then(|list| good(&list[at(&list)?])),
                    "PATCH" => text_of(body).and_then(|text| {
                        self.locked(|_| {
                            let mut list = load()?;
                            let at = at(&list)?;
                            (list[at]["body"], list[at]["updated_at"]) = (json!(text), json!(now));
                            self.keep(&file, &json!(list))?;
                            wrote(Answer::json(200, &list[at]), format!("the comment {id}, kept on this machine"))
                        })
                    }),
                    "DELETE" => self.locked(|_| {
                        let mut list = load()?;
                        list.remove(at(&list)?);
                        self.keep(&file, &json!(list))?;
                        wrote(Answer { status: 204, headers: Vec::new(), body: Vec::new() }, format!("the comment {id} is gone, on this machine"))
                    }),
                    _ => return None,
                }
            }
            _ => return None,
        })
    }

    /// The labels of an issue: those that its event brought, and what was changed here.
    fn labels(&self, asked: &Asked<'_>, number: &str, rest: &[&str], body: &mut dyn Read) -> Option<Said> {
        let issue = number.parse::<u64>().ok()?;
        let shown = |list: &[String]| list.iter().map(|name| json!({"id": number_of(&["label", name]), "name": name})).collect::<Vec<_>>();
        if asked.method == "GET" && rest.is_empty() {
            let said = self.labels_of(issue).and_then(|list| paged(asked, shown(&list), None));
            let known = self.facts.event.as_ref().is_some_and(|event| [&event["pull_request"], &event["issue"]].iter().any(|one| one["number"].as_u64() == Some(issue)));
            return Some(if known { said } else { but(said, "the labels that were set here and no others") });
        }
        let given = match (asked.method, rest) {
            ("POST" | "PUT", []) => match question(body) {
                // `{"labels": [...]}`; the octokit of today sends an object
                Ok(value) => label_names(value["labels"].clone()),
                Err(answer) => return Some(Err(answer)),
            },
            ("DELETE", _) => Vec::new(),
            _ => return None,
        };
        let changed = self.set_labels(issue, |list| {
            match (asked.method, rest) {
                ("POST", _) => list.extend(given),
                ("PUT", _) => *list = given,
                (_, [name]) => {
                    let before = list.len();
                    list.retain(|there| !there.eq_ignore_ascii_case(name));
                    if list.len() == before {
                        return Err(missing());
                    }
                }
                _ => list.clear(),
            }
            Ok(())
        });
        Some(changed.and_then(|list| wrote(Answer::json(200, &json!(shown(&list))), format!("the labels of #{issue}: {}, kept on this machine", if list.is_empty() { "none".to_string() } else { list.join(", ") }))))
    }

    /// The statuses that were set here for a commit, the newest first.
    pub fn statuses_of(&self, sha: &str) -> Result<Vec<Value>, Answer> {
        Ok(self.record(&self.folder().join(STATUSES), json!({}))?[sha].as_array().cloned().unwrap_or_default())
    }

    fn statuses(&self, asked: &Asked<'_>, rest: &[&str], body: &mut dyn Read) -> Option<Said> {
        let file = self.folder().join(STATUSES);
        match (asked.method, rest) {
            ("GET", ["commits", name, "statuses"]) => Some(self.commit_of(name).ok_or_else(missing).and_then(|sha| self.statuses_of(&sha)).and_then(|list| paged(asked, list, None))).map(|said| but(said, "the statuses that were set here and no others")),
            ("POST", ["statuses", sha]) => Some(question(body).and_then(|value| {
                let sha = self.commit_of(sha).ok_or_else(missing)?;
                let state = value["state"].as_str().filter(|state| ["error", "failure", "pending", "success"].contains(state)).ok_or_else(|| Answer::error(422, "Validation Failed: state"))?;
                let context = value["context"].as_str().unwrap_or("default");
                self.locked(|_| {
                    let mut all = self.record(&file, json!({}))?;
                    let mut list = all[&sha].as_array().cloned().unwrap_or_default();
                    let now = crate::clock::iso_time(crate::clock::now_ms());
                    let one = json!({"id": number_of(&["status", &sha, context, &now, &list.len().to_string()]), "state": state, "context": context, "description": value["description"], "target_url": value["target_url"], "created_at": now});
                    list.insert(0, one.clone());
                    list.truncate(1000);
                    all[&sha] = json!(list);
                    self.keep(&file, &all)?;
                    wrote(Answer::json(201, &one), format!("the status {context}: {state}, kept on this machine"))
                })
            })),
            _ => None,
        }
    }

    /// A call about the repository of the job; `rest` is what follows `repos/OWNER/NAME`.
    fn about_the_repository(&self, asked: &Asked<'_>, rest: &[&str], body: &mut dyn Read) -> Said {
        // `gh pr diff` asks for another form of the same address: JSON would look to it like a change without a file
        let form = asked.head.header("accept").and_then(|accept| ["diff", "patch", "sha"].into_iter().find(|form| ["", "v3."].iter().any(|version| accept.contains(&format!("application/vnd.github.{version}{form}")))));
        if let (Some(form), "GET") = (form, asked.method) {
            return match (form, rest) {
                ("diff" | "patch", ["pulls", number]) => self.pull_as_text(number, form == "patch"),
                ("diff" | "patch", ["compare", span @ ..]) => self.comparison_as_text(&span.join("/"), form == "patch"),
                ("sha", ["commits", name @ ..]) => {
                    let sha = self.commit_of(&name.join("/")).ok_or_else(missing)?;
                    Ok(Provided::whole(Answer { status: 200, headers: vec![("Content-Type".to_string(), "application/vnd.github.sha; charset=utf-8".to_string())], body: sha.into_bytes() }))
                }
                _ => Ok(unknown(&format!("{} as a {form}", shape("GET", rest)))),
            };
        }
        if let Some(said) = self.more(asked, rest, body) {
            return said;
        }
        if let Some(said) = github_releases::answer(self, asked, rest, body) {
            return said;
        }
        if let Some(said) = github_runs::answer(self, asked, rest, body) {
            return said;
        }
        if let Some(said) = self.comments(asked, rest, body).or_else(|| self.statuses(asked, rest, body)).or_else(|| self.tracked(asked, rest, body)) {
            return said;
        }
        match (asked.method, rest) {
            (_, ["issues", number, "labels", more @ ..]) => {
                if let Some(said) = self.labels(asked, number, more, body) {
                    return said;
                }
            }
            ("GET", []) => return but(good(&self.repository_json()), "no word on who may read the repository"),
            ("GET", ["pulls", number, "files"]) => {
                let pull = number.parse().map_err(|_| missing()).and_then(|number| self.item(number)).and_then(|one| if one["pull"] == true { Ok(one) } else { Err(missing()) });
                return pull.and_then(|one| self.files_of_pull(asked, &one)).or_else(|answer| but(Err(answer), &format!("no word of the pull request {number} on this machine; GitHub was not asked")));
            }
            ("GET", ["commits", name @ ..]) if !name.is_empty() && !matches!(name.last(), Some(&("status" | "check-runs" | "check-suites" | "pulls" | "comments"))) => return self.commit(&name.join("/")),
            // what a job of azci says in its log stays there
            ("GET", ["check-runs", _, "annotations"]) => return but(good(&json!([])), "no annotations of a job: they are in its log"),
            ("GET", ["branches"]) => return paged(asked, self.branches().into_iter().map(|(name, sha)| json!({"name": name, "commit": {"sha": sha}})).collect(), None),
            ("GET", ["branches", name @ ..]) => {
                let name = name.join("/");
                let (_, sha) = self.branches().into_iter().find(|(there, _)| *there == name).ok_or_else(missing)?;
                return good(&json!({"name": name, "commit": {"sha": sha}}));
            }
            ("GET", ["tags"]) => return paged(asked, self.names("refs/tags").into_iter().rev().map(|(name, sha)| json!({"name": name, "commit": {"sha": sha}})).collect(), None),
            ("GET", ["contents", path @ ..]) => return self.contents(asked, if matches!(path, [""]) { &[] } else { path }),
            _ => {}
        }
        let mut whole = vec!["repos", "{repo}"];
        whole.extend(rest);
        Ok(unknown(&shape(asked.method, &whole)))
    }

    /// `Some(true)`: the token of the job, or a secret that the door has known. `Some(false)`: another one. `None`: no token.
    pub fn token(&self, asked: &Asked<'_>) -> Option<bool> {
        if asked.person {
            return Some(true);
        }
        let value = asked.head.header("authorization")?;
        let (kind, word) = value.split_once(' ')?;
        let word = if kind.eq_ignore_ascii_case("basic") {
            let text = crate::cache_goprog::base64_decode(word.trim()).and_then(|bytes| String::from_utf8(bytes).ok()).unwrap_or_default();
            text.split_once(':').map_or(String::new(), |(name, word)| if word.is_empty() || word == "x-oauth-basic" { name.to_string() } else { word.to_string() })
        } else {
            word.trim().to_string()
        };
        Some(ct_eq(word.as_bytes(), self.token.as_bytes()))
    }

    /// What GitHub says without a repository: its top, and the one account that every workflow writes with.
    fn beside(&self, parts: &[&str]) -> Said {
        match parts {
            [""] => good(&json!({"current_user_url": "https://api.github.com/user", "repository_url": "https://api.github.com/repos/{owner}/{repo}"})),
            _ => good(&json!({"login": "github-actions[bot]", "id": 41_898_282, "type": "Bot", "html_url": "https://github.com/apps/github-actions"})),
        }
    }

    fn api(&self, asked: &Asked<'_>, body: &mut dyn Read) -> Option<Provided> {
        let parts: Vec<&str> = asked.parts.iter().map(String::as_str).collect();
        let reads = asked.method == "GET";
        if !self.takes(asked) {
            return None;
        }
        let own = matches!(parts[..], ["repos", owner, name, ..] if format!("{owner}/{name}").eq_ignore_ascii_case(&self.repository));
        let token = self.token(asked);
        let said = match (token, &parts[..]) {
            (_, [""] | ["users", _]) if reads && token != Some(false) => self.beside(&parts),
            (Some(false), _) => Err(Answer::error(401, "Bad credentials")),
            (None, _) if !reads => Err(Answer::error(401, "Requires authentication")),
            (_, ["repos", _, _, rest @ ..]) if own => {
                let of_a_pull = matches!(rest, ["issues", "comments", _] | ["issues", "comments", _, "reactions", ..] | ["issues", _, "comments" | "labels" | "reactions", ..] | ["statuses", ..]);
                let refused = || Err(Answer::error(403, "Resource not accessible by integration"));
                // what a token of a person may do is known at GitHub only, and whether it is one still
                let may = if asked.person { May::OfAPerson } else if reads { May::Yes } else { self.rights.may_write(github_rights::scopes(rest)) };
                if self.pull && !reads && !of_a_pull {
                    // GitHub refuses it too when the pull request comes from somebody else
                    but(refused(), &format!("no right for {} in the run of a pull request", shape(asked.method, &parts)))
                } else {
                    match may {
                        May::No => refused(),
                        May::Unsaid => but(refused(), UNSAID),
                        May::Yes => self.about_the_repository(asked, rest, body),
                        May::OfAPerson => {
                            let said = self.about_the_repository(asked, rest, body);
                            if matches!(&said, Ok(Provided { unknown: None, .. })) { but(said, ALLOWED) } else { said }
                        }
                    }
                }
            }
            (_, ["graphql"]) if asked.method == "POST" => self.graphql(body, asked.person),
            (_, ["search", "issues"]) if reads => self.search_issues(asked),
            (_, ["rate_limit"]) => good(&json!({"resources": {"core": {"limit": 5000, "remaining": 5000, "reset": reset(), "used": 0}}, "rate": {"limit": 5000, "remaining": 5000, "reset": reset(), "used": 0}})),
            // as the token of a workflow gets it
            (_, ["user"]) => Err(Answer::error(403, "Resource not accessible by integration")),
            _ => Ok(unknown(&shape(asked.method, &parts))),
        };
        Some(finished(asked, said.unwrap_or_else(Provided::whole)))
    }
}

fn reset() -> u64 {
    crate::clock::now_s() / 3600 * 3600 + 3600
}

/// What the clients of GitHub look for in every answer: how many calls are left, and a mark by which they ask again.
fn finished(asked: &Asked<'_>, provided: Provided) -> Provided {
    let Reply::Whole(mut answer) = provided.reply else { return provided };
    if answer.status == 200 && asked.method == "GET" {
        let mark = format!("\"{}\"", &encode_hex(&sha256_parts(&[&answer.body]))[..32]);
        if asked.head.header("if-none-match").is_some_and(|marks| marks.split(',').any(|there| there.trim().trim_start_matches("W/") == mark)) {
            answer = Answer { status: 304, headers: Vec::new(), body: Vec::new() };
        }
        answer = answer.with("ETag", mark);
    }
    answer = answer.with("X-RateLimit-Limit", "5000").with("X-RateLimit-Remaining", "5000").with("X-RateLimit-Used", "0").with("X-RateLimit-Reset", reset().to_string()).with("X-GitHub-Media-Type", "github.v3; format=json");
    Provided { reply: Reply::Whole(answer), ..provided }
}

impl Provider for Local {
    fn takes(&self, asked: &Asked<'_>) -> bool {
        let parts: Vec<&str> = asked.parts.iter().map(String::as_str).collect();
        let own = |owner: &str, name: &str| format!("{owner}/{name}").eq_ignore_ascii_case(&self.repository);
        match (asked.host, &parts[..]) {
            // another repository is read from GitHub, when azci.json opens that
            ("api.github.com" | "uploads.github.com", ["repos", owner, name, ..]) => own(owner, name) || asked.method != "GET",
            // and so is what it says of an account
            ("api.github.com", ["users", name]) if asked.method == "GET" => *name == "github-actions[bot]",
            ("api.github.com", ["users" | "orgs", ..]) => asked.method != "GET",
            ("api.github.com" | "uploads.github.com", _) => true,
            ("github.com", [owner, name, ..]) => own(owner, name.trim_end_matches(".git")),
            _ => false,
        }
    }

    fn answer(&self, asked: &Asked<'_>, body: &mut dyn Read) -> Option<Provided> {
        match asked.host {
            // where the answers of the API lead to
            "api.github.com" if asked.method == "GET" && asked.parts.first().is_some_and(|first| first == "azci") => {
                let parts: Vec<&str> = asked.parts[1..].iter().map(String::as_str).collect();
                let said = github_runs::file(self, &parts).or_else(|| github_releases::file(self, &parts)).unwrap_or_else(|| Err(missing()));
                Some(said.unwrap_or_else(Provided::whole))
            }
            "api.github.com" | "uploads.github.com" => self.api(asked, body),
            "github.com" => {
                let parts: Vec<&str> = asked.parts.iter().map(String::as_str).collect();
                let [owner, name, rest @ ..] = &parts[..] else { return None };
                if !format!("{owner}/{}", name.trim_end_matches(".git")).eq_ignore_ascii_case(&self.repository) {
                    return None;
                }
                Some(match (asked.method, rest) {
                    ("GET", ["releases", "latest", "download", file]) => github_releases::found(self, None, file),
                    ("GET", ["releases", "download", tag @ .., file]) if !tag.is_empty() => github_releases::found(self, Some(&tag.join("/")), file),
                    ("GET", ["info", "refs"]) | ("POST", ["git-upload-pack"] | ["git-receive-pack"]) => self.git_over_https(asked, rest, body).unwrap_or_else(Provided::whole),
                    _ => unknown(&format!("{} github.com/{{repo}}/{}", asked.method, crate::textfmt::cut(&rest.join("/"), 60))),
                })
            }
            _ => None,
        }
    }
}

#[cfg(test)]
#[path = "github_api_test.rs"]
pub(crate) mod tests;

#[cfg(test)]
#[path = "github_lines_test.rs"]
mod lines;
