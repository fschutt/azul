//! What `azci run ci:push` remembers from run to run, and where a job goes because of it.
//!
//! A job that passed is recorded under its print: a digest of the text of its workflow file, the files of the checkout that it reads (the
//! other workflow files are left out; a job that takes no checkout reads none, and one with a `sparse-checkout` reads those paths), the digests of the tools it uses, the engine, the version of azci
//! and the prints of the jobs it needs. The same print on the same node later means that no file the job reads has changed, and the
//! run says "unchanged since run CODE" and does not start it again. A job that publishes or deploys has no print and is never
//! left out for this reason; `--no-cache` runs every job.
//!
//! Where a job goes: the node that holds a directory cache for it (an exact key before a restore key) is preferred, then the node
//! that ran it last, then any free node.

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    time::SystemTime,
};

use crate::{
    ci_ref::RunRef,
    ci_run::{slug, Done, Entry},
    dircache::{self, Hit, Shelf},
    end::Basis,
    fsio::field,
    git::{Repository, NOT_IN_SUBMODULES},
    job::Code,
    step_read::{self, Stands},
};

/// The most files of a checkout that are read for a print, and the most bytes of one changed file read: a longer one is known by its length and its time.
pub const MOST_FILES: usize = 500_000;
pub const MOST_FILE_BYTES: u64 = 64 << 20;
/// The most records of one node; the oldest go.
const MOST_RECORDS: usize = 5000;

// ---------------------------------------------------------------------------------------------------------------
// the print of a job

/// The files of a checkout as a print: for each file the id of its content and whether it may be run. A file that git has and that is not changed is known
/// by its blob and its mode; a changed or new file by the digest of its bytes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Tree {
    /// The digest of every file that is not a workflow file.
    common: String,
    /// The workflow files and what stands for each.
    workflows: BTreeMap<String, String>,
    /// Every file that is not a workflow file, for the jobs that read a part of the checkout.
    files: BTreeMap<String, String>,
    /// The id that git has for the whole tree of a commit: it stands for every file ([`Tree::of_commit`]).
    whole: Option<String>,
}

/// The files of the checkout that a job reads, as its steps say.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Reads {
    /// The whole checkout: a step takes it all, or runs a local action.
    #[default]
    Whole,
    /// No file: the job takes no checkout.
    NoFile,
    /// The paths of a `sparse-checkout`, and the files of the top folder.
    Paths(Vec<String>),
}

impl Reads {
    /// Whether a file of the checkout is one of those read.
    fn takes(&self, path: &str) -> bool {
        match self {
            Reads::Whole => true,
            Reads::NoFile => false,
            Reads::Paths(list) => {
                !path.contains('/')
                    || list.iter().any(|p| {
                        let p = p.trim_start_matches("./").trim_start_matches('/');
                        let folder = p.trim_end_matches('/');
                        path == folder || path.starts_with(&format!("{folder}/")) || crate::job_run::glob_match(p, path)
                    })
            }
        }
    }
}

impl Tree {
    /// The commit `sha`, whatever the folder and the index hold: for jobs that run in a checkout of it and can read every file. The id that git has
    /// for its whole tree stands for the content, the names and the modes, and the other workflow files are in it.
    pub fn of_commit(root: &Path, sha: &str) -> Result<Tree, String> {
        let id = crate::git::line_in(root, &["rev-parse", "--verify", &format!("{sha}^{{tree}}")])?;
        Ok(Tree { whole: Some(id), ..Tree::of(BTreeMap::new()) })
    }

    pub fn read(root: &Path) -> Result<Tree, String> {
        let repository = Repository::as_the_person_sees_it(root)?;
        // the person may have a link to the checkout itself
        let root = &root.canonicalize().map_err(|e| crate::fsio::io_error(root, &e))?;
        let mut files: BTreeMap<String, String> = BTreeMap::new();
        for record in repository.out(&["ls-files", "-s", "-z"])?.split(|b| *b == 0).filter(|r| !r.is_empty()) {
            // `100644 9d0c... 0`, a tab and the name
            let Some(at) = record.iter().position(|byte| *byte == b'\t') else { continue };
            let (head, path) = (String::from_utf8_lossy(&record[..at]), crate::git::file_name(&record[at + 1..])?);
            let mut words = head.split(' ');
            if let (Some(mode), Some(blob), Some("0")) = (words.next(), words.next(), words.next()) {
                files.insert(path.to_string(), format!("b:{mode}:{blob}"));
            }
        }
        for list in [repository.out(&["diff", "--name-only", "-z", NOT_IN_SUBMODULES])?, repository.out(&["ls-files", "--others", "--exclude-standard", "-z"])?] {
            for path in crate::git::file_names(&list)? {
                files.insert(path.to_string(), content_id(root, path)?);
            }
        }
        if files.len() > MOST_FILES {
            return Err(format!("{} files in the checkout: more than {MOST_FILES}, so no job is left out as unchanged", files.len()));
        }
        Ok(Tree::of(files))
    }

    pub fn of(files: BTreeMap<String, String>) -> Tree {
        let mut workflows = BTreeMap::new();
        let mut others = BTreeMap::new();
        for (path, id) in files {
            if crate::workflow::is_workflow_path(&path) {
                workflows.insert(path, id);
            } else {
                others.insert(path, id);
            }
        }
        Tree { common: Tree::digest_of(others.iter(), &Reads::Whole), workflows, files: others, whole: None }
    }

    fn digest_of<'a>(files: impl Iterator<Item = (&'a String, &'a String)>, reads: &Reads) -> String {
        let mut text = String::new();
        for (path, id) in files.filter(|(path, _)| reads.takes(path)) {
            text.push_str(path);
            text.push('\0');
            text.push_str(id);
            text.push('\n');
        }
        dircache::hex_of(text.as_bytes())
    }

    /// The digest of what a job of this workflow file reads: the files its steps take, and no other workflow file.
    pub fn digest_for(&self, workflow: &str, reads: &Reads) -> String {
        if let Some(id) = &self.whole {
            return dircache::hex_of(format!("tree {id}\n{workflow}").as_bytes());
        }
        let own = self.workflows.get(workflow).map_or("", String::as_str);
        let part = match reads {
            Reads::Whole => self.common.clone(),
            other => Tree::digest_of(self.files.iter(), other),
        };
        dircache::hex_of(format!("{part}\n{workflow}\n{own}").as_bytes())
    }
}

/// What stands for a changed or a new file. One that cannot be read is an error: a second change of it would look like the first.
fn content_id(root: &Path, path: &str) -> Result<String, String> {
    match step_read::below(root, path)? {
        Stands::Nothing => Ok("gone".to_string()),
        // a submodule at another commit, or a repository that git does not know: no job gets their files from here
        Stands::Folder(_) => Ok("dir".to_string()),
        Stands::Link(target) => Ok(format!("l:{}", dircache::hex_of(target.as_os_str().as_encoded_bytes()))),
        Stands::File(open) if open.size > MOST_FILE_BYTES => {
            let changed = open.modified.ok_or_else(|| format!("{path}: more than {MOST_FILE_BYTES} bytes, and its disk does not say when it was changed"))?;
            Ok(format!("big:{:o}:{}:{changed:?}", open.mode, open.size))
        }
        Stands::File(open) => Ok(format!("w:{}", open.id()?)),
        Stands::Other(shown) => Err(step_read::no_file(&shown)),
    }
}

/// The name of a workflow file as the tree has it: the path below the checkout.
pub fn workflow_name(file: &Path, root: &Path) -> String {
    let relative = file.strip_prefix(root).unwrap_or(file);
    relative.to_string_lossy().replace('\\', "/").trim_start_matches("./").to_string()
}

/// The words that say which engine, which shell and which azci run a job: a different one is a different print. The digests are in it, because
/// two builds of one version can judge a job differently: a pass of a shell that lost failures must not be remembered under the next one.
pub fn engine_mark() -> String {
    let choice = crate::engine::Choice::in_effect().name();
    let own = std::env::var_os("AZCI_WASMER").filter(|named| !named.is_empty()).map(|named| own_engine(Path::new(&named)));
    let base: Vec<&str> = crate::tool_use::BASE.iter().map(|base| base.digest).collect();
    // the pinned engines of every system: machines of two systems and one build of azci say the same, and a pass of any of them is forgotten
    // when its engine changes
    let pinned = || crate::cache::id_of(azul_crypto::hash::HashRole::Id, &[crate::runtime::pins().as_bytes()]);
    mark_of(Some(&own.unwrap_or_else(pinned)), &base, choice)
}

/// The Wasmer that `AZCI_WASMER` names: its place, length and time. One that cannot be looked at is another one each time, so nothing is remembered.
fn own_engine(file: &Path) -> String {
    let id = match fs::metadata(file) {
        Ok(meta) => format!("{} {:?}", meta.len(), meta.modified().ok()),
        Err(_) => format!("unseen {}", crate::clock::now_ns()),
    };
    crate::cache::id_of(azul_crypto::hash::HashRole::Id, &[file.as_os_str().as_encoded_bytes(), b"\0", id.as_bytes()])
}

fn mark_of(engine: Option<&str>, base: &[&str], choice: &str) -> String {
    let short = |digest: &str| crate::textfmt::head(digest.split_once([':', '-']).map_or(digest, |(_, hex)| hex), 16).to_string();
    let base: Vec<String> = base.iter().map(|digest| short(digest)).collect();
    format!(
        "azci {} wasmer {} {choice} {} base {}",
        env!("CARGO_PKG_VERSION"),
        crate::runtime::WASMER_VERSION,
        engine.map_or_else(|| "none".to_string(), short),
        base.join(" ")
    )
}

/// The words that say what a run is for: the event and the ref with its branches.
pub fn about(event: Option<&str>, at: Option<&RunRef>) -> String {
    let reference = at.map_or_else(|| "a ref that is not known".to_string(), |at| crate::ci_ref::words(at).join(" "));
    format!("{} {reference}", event.unwrap_or("no event"))
}

/// The digests of bash and coreutils, which every job runs from. A pass that was judged by another bash is no pass of this one: a build of
/// it lost the exit code of a pipeline.
fn base_mark() -> String {
    crate::tool_use::BASE.iter().map(|base| base.digest).collect::<Vec<_>>().join(" ")
}

/// The print of every job that has one, in the order of `entries`. A job has none when it is not cacheable, when it does not run,
/// or when a job it needs has none.
///
/// `about` says the event and the ref: a job reads both (`if: github.ref == ...` of a step, `GITHUB_REF_NAME` in a script that is not seen here),
/// so a job that passed for a branch is another job for a tag. It says the hosts of the job too, so a job that lost one is run again.
pub fn prints(entries: &[Entry], tree: &Tree, root: &Path, engine: &str, about: &dyn Fn(&Entry) -> String) -> Vec<Option<String>> {
    let mut out: Vec<Option<String>> = vec![None; entries.len()];
    let fates = crate::ci_run::effective(entries);
    // a job is printed after the jobs it needs; as many passes as there are jobs settle any order
    for _ in 0..entries.len().max(1) {
        let mut moved = false;
        for (at, entry) in entries.iter().enumerate() {
            if out[at].is_some() || !entry.cacheable || fates[at] != crate::ci_run::Fate::Run {
                continue;
            }
            let mut needs = String::new();
            let mut ready = true;
            for need in &entry.needs {
                match entries.iter().position(|e| e.id == *need) {
                    Some(i) => match &out[i] {
                        Some(print) => needs.push_str(&format!("{need}={print};")),
                        None => ready = false,
                    },
                    None => ready = false,
                }
            }
            if !ready {
                continue;
            }
            let workflow = workflow_name(&entry.file, root);
            let text = format!(
                "azci-ci-print 4\nengine {engine}\nabout {}\nbase {}\ntree {}\nworkflow {workflow}\nkey {}\nid {}\ntools {}\nneeds {needs}",
                about(entry),
                base_mark(),
                tree.digest_for(&workflow, &entry.reads),
                entry.key,
                entry.id,
                entry.tool_marks.join(";"),
            );
            out[at] = Some(dircache::hex_of(text.as_bytes()));
            moved = true;
        }
        if !moved {
            break;
        }
    }
    out
}

// ---------------------------------------------------------------------------------------------------------------
// the memory

/// What an earlier run knew of a job with the same print.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Recalled {
    pub run: Code,
    pub job: Option<Code>,
    /// The folder of what the job uploaded, when it uploaded anything.
    pub art: Option<PathBuf>,
    pub seconds: u64,
    /// What its pass rested on.
    pub basis: Basis,
}

/// What the run asks of its memory.
pub trait Memory {
    /// An earlier job on this node with the print of this entry that passed.
    fn recall(&self, node: &str, entry: &Entry) -> Option<Recalled>;
    /// The job is taken over: what it uploaded is where the jobs that need it look.
    fn adopt(&self, entry: &Entry, recalled: &Recalled) -> Result<(), String>;
    /// A job that passed on this node.
    fn remember(&self, node: &str, entry: &Entry, done: &Done);
    /// The node that ran the job last.
    fn last_node(&self, entry: &Entry) -> Option<String>;
    /// What each directory cache of the entry would find on this node, as the key and the hit. Empty for a node that is not asked.
    fn dir_hits(&self, node: &str, entry: &Entry) -> Vec<(String, Hit)>;
}

/// How well a node knows a job, for the scheduler (`plan::NodeReport::knows`): a directory cache of an exact key counts more than one of a restore key,
/// and that more than the last run of the job.
pub fn knows(memory: &dyn Memory, entry: &Entry, node: &str) -> u8 {
    let hits = memory.dir_hits(node, entry);
    let cached = if hits.iter().any(|(_, hit)| *hit == Hit::Exact) {
        4
    } else if hits.iter().any(|(_, hit)| *hit != Hit::Miss) {
        2
    } else {
        0
    };
    cached + u8::from(memory.last_node(entry).as_deref() == Some(node))
}

/// The words for what the directory caches of a job would find: `dir cache hit`, `dir cache: restore key`, `dir cache miss`.
pub fn hits_word(hits: &[(String, Hit)]) -> String {
    let mut words: Vec<&str> = Vec::new();
    for (_, hit) in hits {
        let word = match hit {
            Hit::Exact => "dir cache hit",
            Hit::Prefix(_) => "dir cache: restore key",
            Hit::Miss => "dir cache miss",
        };
        if !words.contains(&word) {
            words.push(word);
        }
    }
    words.join(", ")
}

/// The records on disk: `<dir>/<node>/print-<print>` for a job that passed, and `<dir>/<node>/last-<id>` for the one that ran last.
pub struct Files {
    pub dir: PathBuf,
    /// The code of this run; none for a plan that is only shown.
    pub run: Option<Code>,
    /// The folder of the run: what an unchanged job uploaded is linked into its `art`.
    pub run_dir: PathBuf,
    /// The directory caches of this machine that the run reaches.
    pub dircache: Shelf,
    /// The node that is this machine.
    pub here: String,
    /// The checkout and its files when the prints were made. A job copies them when it starts: a pass is remembered only when they are
    /// still the same at its end. `None` for a checkout that belongs to the run alone.
    pub at_start: Option<(PathBuf, Tree)>,
}

impl Files {
    fn of_node(&self, node: &str) -> PathBuf {
        self.dir.join(slug(node))
    }

    fn print_file(&self, node: &str, print: &str) -> PathBuf {
        self.of_node(node).join(format!("print-{}", slug(print)))
    }

    fn last_file(&self, node: &str, entry: &Entry) -> PathBuf {
        self.of_node(node).join(format!("last-{}", &dircache::hex_of(format!("{}\n{}", entry.file.display(), entry.id).as_bytes())[..24]))
    }

    fn trim(&self, node: &str) {
        let mut files: Vec<(SystemTime, PathBuf)> = fs::read_dir(self.of_node(node))
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with("print-"))
            .map(|e| (e.metadata().and_then(|m| m.modified()).unwrap_or(SystemTime::UNIX_EPOCH), e.path()))
            .collect();
        if files.len() <= MOST_RECORDS {
            return;
        }
        files.sort();
        let extra = files.len() - MOST_RECORDS;
        for (_, path) in files.into_iter().take(extra) {
            let _ = fs::remove_file(path);
        }
    }
}

impl Memory for Files {
    fn recall(&self, node: &str, entry: &Entry) -> Option<Recalled> {
        let print = entry.print.as_deref()?;
        let text = fs::read_to_string(self.print_file(node, print)).ok()?;
        let run = Code::parse(field(&text, "run")?)?;
        let art = field(&text, "art").filter(|a| !a.is_empty()).map(PathBuf::from);
        // what the job uploaded must still be there for the jobs that need it
        if art.as_ref().is_some_and(|a| !a.is_dir()) {
            return None;
        }
        // and its log, which this run gives in its place: the folder of an old run is cleaned up some day
        if !crate::ci_outputs::log_file(&self.dir.with_file_name(run.to_string()), &entry.id).is_file() {
            return None;
        }
        let is = |name: &str| field(&text, name)?.parse::<bool>().ok();
        // a job that asked GitHub or a host is not remembered
        let basis = Basis { assumed: is("assumed")?, approximated: is("approximated")?, asked: false };
        Some(Recalled { run, job: field(&text, "job").and_then(Code::parse), art, seconds: field(&text, "seconds").and_then(|s| s.parse().ok()).unwrap_or(0), basis })
    }

    fn adopt(&self, entry: &Entry, recalled: &Recalled) -> Result<(), String> {
        // the log at once: the old run can be cleaned up while this one goes on
        crate::ci_outputs::take_old_log(&self.run_dir, &recalled.run.to_string(), &entry.id)?;
        if !crate::ci_outputs::log_file(&self.run_dir, &entry.id).is_file() {
            return Err(format!("the log of {} in run {} is gone", entry.id, recalled.run));
        }
        let Some(from) = &recalled.art else { return Ok(()) };
        let to = self.run_dir.join("art").join(slug(&entry.id));
        if let Some(parent) = to.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        if to.exists() {
            return Ok(());
        }
        #[cfg(unix)]
        let linked = std::os::unix::fs::symlink(from, &to).map_err(|e| format!("{}: {e}", to.display()));
        #[cfg(not(unix))]
        let linked = crate::speculate::copy_tree(from, &to);
        linked
    }

    fn remember(&self, node: &str, entry: &Entry, done: &Done) {
        if !done.end.may_be_remembered() {
            return;
        }
        let Some(print) = entry.print.as_deref() else { return };
        let Some(run) = self.run else { return };
        // the files were edited while the run went on: what passed may not be what the print says
        if self.at_start.as_ref().is_some_and(|(root, tree)| Tree::read(root).ok().as_ref() != Some(tree)) {
            return;
        }
        let _ = fs::create_dir_all(self.of_node(node));
        let art = done.art.as_ref().map_or(String::new(), |a| a.display().to_string());
        let text = format!(
            "run={run}\njob={}\nid={}\nseconds={}\nassumed={}\napproximated={}\nart={art}\n",
            done.job.map_or(String::new(), |j| j.to_string()),
            entry.id.replace('\n', " "),
            done.seconds,
            done.basis.assumed,
            done.basis.approximated,
        );
        let _ = fs::write(self.print_file(node, print), text);
        let _ = fs::write(self.last_file(node, entry), format!("run={run}\n"));
        self.trim(node);
    }

    fn last_node(&self, entry: &Entry) -> Option<String> {
        let mut found: Option<(SystemTime, String)> = None;
        for node in fs::read_dir(&self.dir).into_iter().flatten().flatten() {
            let file = node.path().join(format!("last-{}", &dircache::hex_of(format!("{}\n{}", entry.file.display(), entry.id).as_bytes())[..24]));
            let Ok(when) = fs::metadata(&file).and_then(|m| m.modified()) else { continue };
            if found.as_ref().is_none_or(|(best, _)| when > *best) {
                found = Some((when, node.file_name().to_string_lossy().into_owned()));
            }
        }
        found.map(|(_, name)| name)
    }

    fn dir_hits(&self, node: &str, entry: &Entry) -> Vec<(String, Hit)> {
        if node != self.here {
            return Vec::new();
        }
        entry.caches.iter().map(|c| (c.key.clone(), self.dircache.lookup(&c.key, &c.restore_keys, &c.paths).0)).collect()
    }
}

// ---------------------------------------------------------------------------------------------------------------
// what a job line says of the caches

const TOOLS_USED: &str = "tools: this run uses ";
const TOOLS_COPIED: &str = "tools: copied ";
const MODULE_CACHED: &str = "the cache of Wasmer has it";
const MODULE_FROM_STORE: &str = "is in the cache of Wasmer";
const MODULE_COMPILED: &str = crate::compiled::COMPILED;

/// The lines of a job's log that [`cache_note`] counts.
pub static LOG_NEEDLES: [&str; 5] = [TOOLS_USED, TOOLS_COPIED, MODULE_CACHED, MODULE_FROM_STORE, MODULE_COMPILED];

/// The caches of a job in one phrase: the tools of the store and the compiled modules from the log of the job, and the directory
/// caches from its report.
pub fn cache_note(log: &str, report: &serde_json::Value) -> String {
    let mut parts: Vec<String> = Vec::new();
    let count = |needle: &str| log.lines().filter(|l| l.contains(needle)).count();
    let tools = count(TOOLS_USED);
    let fetched = count(TOOLS_COPIED);
    if tools > 0 || fetched > 0 {
        parts.push(format!("tools {tools}, {fetched} fetched"));
    }
    let (hit, from_store, compiled) = (count(MODULE_CACHED), count(MODULE_FROM_STORE), count(MODULE_COMPILED));
    if hit + from_store + compiled > 0 {
        parts.push(format!("modules {hit} cached, {from_store} from the store, {compiled} compiled"));
    }
    for cache in report["caches"].as_array().into_iter().flatten() {
        let key = cache["key"].as_str().unwrap_or("");
        let key = dircache::short_key(key);
        let what = cache["what"].as_str().unwrap_or("");
        parts.push(format!("dir cache {key}: {what}"));
    }
    parts.join("; ")
}

#[cfg(test)]
#[path = "ci_cache_test.rs"]
mod tests;
