//! The directory cache of `actions/cache`: the folders a job names are kept under a key and put back by the next job that asks for
//! the same key, or for a key that starts like one of its restore keys. It is kept on this machine: the jobs of one run find what an earlier
//! job of the run saved, and the next run finds what this one saved. Each repository has folders of its own, one for the main branch and one for
//! each other ref ([`Shelf`]): a run reads its own and the one of the main branch, and writes its own only.
//!
//! An entry is a folder named by the SHA-256 of the key, with the key, the list of paths and a copy of each path. Only a key that has
//! no entry yet is saved, as on GitHub, and an entry is made whole before it gets its name.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::SystemTime,
};

use azul_crypto::hash::{HashAlg, Hasher};

use crate::{cache_step, expr, file_worker::{Tell, Worker}, job_scripts::Scripts, standing::KeptFor, step_look::Room, step_read::{self, Stands}};

/// The most bytes of one entry, and of all caches of this machine together: the oldest entries go when they are larger.
pub const MOST_ENTRY_BYTES: u64 = 4 << 30;
const MOST_TOTAL_BYTES: u64 = 20 << 30;
/// So the name of an entry begins that is being removed. No search looks at a name with a dot in front.
static GONE: &str = ".gone-";
/// The most letters of a cache key on a job line.
const SHOWN_KEY: usize = 24;
/// The most files read to work out a `hashFiles`, and the most in one entry.
const MOST_FILES: usize = 200_000;
/// The most bytes of all patterns of one `hashFiles`. GitHub takes no longer expression than this one.
const MOST_PATTERN_BYTES: usize = 21_000;
/// The most letters of the patterns in front of the reason why a `hashFiles` has no answer. The summary of a run shows 1,000 letters of a reason.
const SHOWN_PATTERNS: usize = 200;
/// Folders a `hashFiles` does not read: what git keeps, build output, installed packages and the files azci puts beside a job are not part
/// of a checkout.
static SKIPPED_FOLDERS: [&str; 4] = [".git", "target", "node_modules", ".azci-job"];

/// A key as a job line shows it: the first letters, and `...` when there are more.
pub fn short_key(key: &str) -> String {
    if key.chars().count() > SHOWN_KEY {
        format!("{}...", key.chars().take(SHOWN_KEY).collect::<String>())
    } else {
        key.to_string()
    }
}

pub fn hex_of(bytes: &[u8]) -> String {
    let mut hasher = Hasher::new(HashAlg::Sha256);
    hasher.update(bytes);
    azul_crypto::vectors::encode_hex(&hasher.finalize().bytes)
}

/// The patterns as they are held against each file: each one once, and a run of wildcards as one of them.
///
/// Example: a stranger writes `hashFiles('****...')` with a million stars in a workflow, and his project has 200,000 files. Each star was a step for each file.
fn plain_patterns(patterns: &[String]) -> Result<BTreeSet<String>, String> {
    // an empty pattern counts too
    let bytes: usize = patterns.iter().map(|pattern| pattern.len() + 1).sum();
    if bytes > MOST_PATTERN_BYTES {
        return Err(format!("the patterns have {bytes} bytes, and hashFiles takes at most {MOST_PATTERN_BYTES}"));
    }
    Ok(patterns.iter().map(|pattern| shortened(pattern)).collect())
}

/// The pattern with one wildcard in the place of several that stand for the same: `a/****` is `a/*`, and `**/**/b` is `**/b`.
fn shortened(pattern: &str) -> String {
    let mut out = String::with_capacity(pattern.len());
    let mut rest = pattern;
    while let Some(letter) = rest.chars().next() {
        let begins_a_part = out.is_empty() || out.ends_with('/');
        rest = match rest.strip_prefix("**/") {
            Some(behind) if begins_a_part => {
                if !out.ends_with("**/") {
                    out.push_str("**/");
                }
                behind
            }
            Some(_) | None => {
                out.push(letter);
                if letter == '*' { rest.trim_start_matches('*') } else { &rest[letter.len_utf8()..] }
            }
        };
    }
    out
}

/// The files below `root` that match one of the patterns, in the order of their names, without the folders that no checkout has. A link is no file.
///
/// A folder that cannot be listed is an error when a pattern can name something in it: the digest would leave a file out and nobody would know. What went
/// away since its folder was listed is not there.
fn files_below(root: &Path, patterns: &[String], tell: &mut dyn FnMut(Tell)) -> Result<Vec<String>, String> {
    let patterns = plain_patterns(patterns)?;
    let is_gone = |e: &std::io::Error| e.kind() == std::io::ErrorKind::NotFound;
    let (mut out, mut seen) = (Vec::new(), 0);
    let mut stack = vec![PathBuf::new()];
    while let Some(folder) = stack.pop() {
        tell(Tell::Entry);
        let at = root.join(&folder);
        let failed = |e: std::io::Error| crate::fsio::io_error(&at, &e);
        let read = match fs::read_dir(&at) {
            Ok(read) => read,
            Err(e) if is_gone(&e) && !folder.as_os_str().is_empty() => continue,
            Err(e) => return Err(failed(e)),
        };
        for entry in read {
            let entry = entry.map_err(failed)?;
            let name = entry.file_name();
            if SKIPPED_FOLDERS.iter().any(|s| name == **s) {
                continue;
            }
            seen += 1;
            if seen > MOST_FILES {
                return Err(format!("more than {MOST_FILES} files and folders below the checkout"));
            }
            let relative = folder.join(&name);
            let shown = shown(&relative);
            match entry.file_type() {
                Ok(kind) if kind.is_dir() => {
                    if patterns.iter().any(|pattern| reaches(pattern, &shown)) {
                        stack.push(relative);
                    }
                }
                Ok(kind) if kind.is_file() && patterns.iter().any(|pattern| matches_pattern(pattern, &shown)) => {
                    if relative.to_str().is_none() {
                        return Err(format!("{shown}: the name has bytes outside UTF-8"));
                    }
                    // `a\b.lock` is one name here and two on Windows, so no digest of it is the same on both
                    if shown.contains('\\') {
                        return Err(format!("{shown}: the name has a backslash"));
                    }
                    out.push(shown);
                }
                Ok(_) => {}
                Err(e) if is_gone(&e) => {}
                Err(e) => return Err(failed(e)),
            }
        }
    }
    out.sort();
    Ok(out)
}

/// The path as a pattern names it, with `/` between its parts.
fn shown(relative: &Path) -> String {
    let text = relative.to_string_lossy();
    if cfg!(windows) { text.replace('\\', "/") } else { text.into_owned() }
}

/// Whether the pattern can name something in the folder. Example: `web/*.lock` names files in `web` and none in `data`, so `data` stays closed.
fn reaches(pattern: &str, folder: &str) -> bool {
    let fixed = &pattern[..pattern.find('*').unwrap_or(pattern.len())];
    let folder = format!("{folder}/");
    folder.starts_with(fixed) || fixed.starts_with(&folder)
}

/// The patterns of an expression that is one `hashFiles('a', "b")`, quoted words and nothing else. Of `hashFiles('a', vars.X)` a part is not known: the digest
/// of the rest would be one key for all states of that file.
fn patterns_of(expression: &str) -> Option<Vec<String>> {
    let mut rest = expression.strip_prefix("hashFiles(")?.strip_suffix(')')?;
    let mut out = Vec::new();
    loop {
        rest = rest.trim_start();
        let quote = rest.chars().next().filter(|sign| matches!(sign, '\'' | '"'))?;
        let (word, after) = rest[1..].split_once(quote)?;
        out.push(word.to_string());
        rest = after.trim();
        if rest.is_empty() {
            return Some(out);
        }
        rest = rest.strip_prefix(',')?;
    }
}

/// Whether a pattern of `hashFiles` matches a name. `*` is any text, a slash too. `**/` is any number of folders, also none: `a/**/b` matches `a/b`.
fn matches_pattern(pattern: &str, name: &str) -> bool {
    let (pattern, name) = (pattern.as_bytes(), name.as_bytes());
    let (mut at, mut here) = (0, 0);
    // the last wildcard, and where the name goes on behind what it stands for: only that one is tried again, so a pattern of many stars ends too
    let mut last: Option<(Wild, usize, usize)> = None;
    while here < name.len() {
        let rest = pattern.get(at..).unwrap_or_default();
        if rest.starts_with(b"**/") && (at == 0 || pattern[at - 1] == b'/') {
            at += 3;
            last = Some((Wild::Folders, at, here));
        } else if rest.first() == Some(&b'*') {
            at += 1;
            last = Some((Wild::Text, at, here));
        } else if rest.first() == Some(&name[here]) {
            (at, here) = (at + 1, here + 1);
        } else {
            let Some((wild, behind, from)) = last else { return false };
            let next = match wild {
                Wild::Text => from + 1,
                Wild::Folders => match name[from..].iter().position(|letter| *letter == b'/') {
                    Some(slash) => from + slash + 1,
                    // an earlier wildcard would only go on later in the name
                    None => return false,
                },
            };
            last = Some((wild, behind, next));
            (at, here) = (behind, next);
        }
    }
    pattern[at..].iter().all(|letter| *letter == b'*')
}

/// What stands for a part of a name in a pattern.
#[derive(Clone, Copy)]
enum Wild {
    Text,
    Folders,
}

/// The digest of a file, read in pieces: a file of any size goes through a small buffer.
fn hex_of_file(mut file: impl std::io::Read) -> std::io::Result<String> {
    let mut hasher = Hasher::new(HashAlg::Sha256);
    let mut piece = vec![0; 64 << 10];
    loop {
        match std::io::Read::read(&mut file, &mut piece) {
            Ok(0) => return Ok(azul_crypto::vectors::encode_hex(&hasher.finalize().bytes)),
            Ok(read) => hasher.update(&piece[..read]),
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
}

/// The digest of the files below `root` that match one of the patterns: the names and the contents, in the order of the names. It is empty when there is no
/// such file, and one that cannot be read is an error. So are files of more than 16 GiB together. It runs in the process of [`crate::file_worker`].
pub(crate) fn digest_below(root: &Path, patterns: &[String], tell: &mut dyn FnMut(Tell)) -> Result<String, String> {
    let mut hasher = Hasher::new(HashAlg::Sha256);
    let mut any = false;
    let mut room = Room::of(cache_step::MOST_PLAIN_BYTES);
    for name in files_below(root, patterns, tell)? {
        tell(Tell::Entry);
        let Some(open) = step_read::file_if_there(root, &name)? else { continue };
        room.take(open.size).map_err(|why| format!("{name}: {why}"))?;
        let digest = hex_of_file(open.bytes()).map_err(|e| format!("{name}: {e}"))?;
        any = true;
        hasher.update(name.as_bytes());
        hasher.update(&[0]);
        hasher.update(digest.as_bytes());
    }
    Ok(if any { azul_crypto::vectors::encode_hex(&hasher.finalize().bytes) } else { String::new() })
}

/// Says why a `hashFiles` has no answer, where no step fails of it.
pub(crate) fn say_no_digest(what: &str, why: &str) {
    eprintln!("AzCI: {}", crate::terminal::plain(&format!("{what}: {why}")));
}

/// Who reads the files for `hashFiles`.
#[derive(Clone, Debug)]
enum Reader {
    /// The plan is only looked at, so its keys do not matter.
    NotAsked,
    /// There are no files.
    NoFiles,
    By(Worker),
    /// The key of a cache is not known then, and why.
    Nobody(String),
}

type Answers = BTreeMap<Vec<String>, Result<String, String>>;

/// What `hashFiles` says of one folder. Each expression is worked out once, also when it has no answer, and a clone knows what this one knows: a cache step
/// asks for its key four times, and a folder that cannot be read would cost the time of all four. The steps of a job change the files, so each gets a new one.
#[derive(Clone, Debug)]
pub struct Digests {
    root: PathBuf,
    reader: Reader,
    answers: Arc<Mutex<Answers>>,
}

impl Digests {
    fn with(root: &Path, reader: Reader) -> Digests {
        Digests { root: root.to_path_buf(), reader, answers: Arc::default() }
    }

    /// The process of `worker` opens the files. Without one there is no answer, and the reason is that of `worker`.
    pub fn of(root: &Path, worker: &Result<Worker, String>) -> Digests {
        Digests::with(root, worker.as_ref().map_or_else(|why| Reader::Nobody(why.clone()), |worker| Reader::By(*worker)))
    }

    fn answers(&self) -> MutexGuard<'_, Answers> {
        self.answers.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The digest of the files that match the patterns ([`digest_below`]). It is empty when no file does. The error names the patterns and the reason.
    pub fn hash(&self, patterns: &[String]) -> Result<String, String> {
        if let Some(known) = self.known(patterns) {
            return known;
        }
        let digest = match &self.reader {
            Reader::NotAsked => return Err("this plan reads no files for hashFiles".to_string()),
            Reader::NoFiles => Ok(String::new()),
            Reader::By(worker) => worker.hash_files(&self.root, patterns),
            Reader::Nobody(why) => Err(why.clone()),
        }
        .map_err(|why| format!("hashFiles({}) has no answer: {why}", crate::textfmt::cut(&patterns.join(", "), SHOWN_PATTERNS)));
        self.answers().insert(patterns.to_vec(), digest.clone());
        digest
    }

    /// The answer that was worked out before. No file is read.
    pub fn known(&self, patterns: &[String]) -> Option<Result<String, String>> {
        self.answers().get(patterns).cloned()
    }
}

/// The checkout of a run. The digests of `hashFiles` are worked out once: the jobs of a run read the same files again and again.
pub struct Listing {
    root: PathBuf,
    digests: Digests,
    scripts: Scripts,
    answers: bool,
    gh: bool,
    pages: bool,
}

impl Listing {
    /// Without [`Listing::read_by`] it opens no file for `hashFiles`. That is enough for a look at what the steps are, which does not need the key of a cache.
    pub fn new(root: &Path) -> Listing {
        Listing { root: root.to_path_buf(), digests: Digests::with(root, Reader::NotAsked), scripts: Scripts::of(root), answers: false, gh: false, pages: false }
    }

    /// The files of a workflow that is in no repository: there are none.
    pub fn none() -> Listing {
        Listing { digests: Digests::with(Path::new(""), Reader::NoFiles), ..Listing::new(Path::new("")) }
    }

    /// For a run, which needs the keys of its caches. The process of `worker` opens the files.
    pub fn read_by(self, worker: &Result<Worker, String>) -> Listing {
        let digests = Digests::of(&self.root, worker);
        self.knowing(digests)
    }

    /// For a step whose parts were worked out before: what they asked for is not worked out again.
    pub fn knowing(mut self, digests: Digests) -> Listing {
        self.digests = digests;
        self
    }

    /// For the jobs of a machine where azci answers for GitHub (`door.rs`): a step that writes there is one that runs.
    /// `gh`: the tool store has the program.
    pub fn answering(mut self, answers: bool, gh: bool) -> Listing {
        (self.answers, self.gh) = (answers, gh);
        self
    }

    /// For a run that brings its pages somewhere itself (`ci_pages.rs`), after the jobs.
    pub fn with_pages(mut self, pages: bool) -> Listing {
        self.pages = pages;
        self
    }

    pub fn has_pages(&self) -> bool {
        self.pages
    }

    /// Whether a script that writes to GitHub runs on this machine; `gh`: it starts that program.
    pub fn answers(&self, gh: bool) -> bool {
        self.answers && (self.gh || !gh)
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// What the scripts of the checkout do: the jobs of a run start the same ones.
    pub fn scripts(&self) -> &Scripts {
        &self.scripts
    }

    /// The digest of the files that match the patterns ([`Digests::hash`]).
    pub fn hash_files(&self, patterns: &[String]) -> Result<String, String> {
        self.digests.hash(patterns)
    }

    /// Why a `${{ hashFiles('x') }}` that [`Listing::expand`] left in a text has no answer.
    pub fn no_digest_in(&self, text: &str) -> Option<String> {
        expr::parts(text).iter().find_map(|part| self.digests.known(&patterns_of(part.trim())?)?.err())
    }

    /// The text with each `${{ hashFiles('x') }}` put in as the digest of the files. What else is in `${{ }}` stays as it is, and so does a digest that
    /// nobody could work out: the key of the cache is not known then.
    pub fn expand(&self, text: &str) -> String {
        let mut out = String::new();
        let mut rest = text;
        while let Some(start) = rest.find("${{") {
            out.push_str(&rest[..start]);
            let after = &rest[start + 3..];
            let Some(end) = after.find("}}") else {
                out.push_str(&rest[start..]);
                return out;
            };
            let inner = after[..end].trim();
            match patterns_of(inner) {
                Some(patterns) => match self.hash_files(&patterns) {
                    Ok(digest) => out.push_str(&digest),
                    // `no_digest_in` says why
                    Err(_) => out.push_str(&rest[start..start + 3 + end + 2]),
                },
                None => out.push_str(&rest[start..start + 3 + end + 2]),
            }
            rest = &after[end + 2..];
        }
        out.push_str(rest);
        out
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Hit {
    /// An entry with this very key.
    Exact,
    /// An entry whose key starts with a restore key: its whole key.
    Prefix(String),
    Miss,
}

/// The outputs of `actions/cache`. `found`: the key of the entry that was restored, and whether it brought everything that the step names. As on
/// GitHub `cache-hit` is `true` only for the whole entry of this very key, `false` for another one, and empty for none.
pub fn outputs(key: &str, found: Option<(&str, bool)>) -> Vec<(String, String)> {
    let hit = match found {
        Some((matched, true)) if matched == key => "true",
        Some(_) => "false",
        None => "",
    };
    let matched = found.map_or("", |(matched, _)| matched);
    [("cache-hit", hit), ("cache-primary-key", key), ("cache-matched-key", matched)].map(|(name, value)| (name.to_string(), value.to_string())).to_vec()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Saved {
    Stored(u64),
    /// There is an entry with this key: it is not changed.
    Exists,
    TooBig(u64),
    /// None of the paths is there.
    Absent,
}

pub struct DirCache {
    pub root: PathBuf,
}

fn mtime(path: &Path) -> SystemTime {
    fs::metadata(path).and_then(|m| m.modified()).unwrap_or(SystemTime::UNIX_EPOCH)
}

fn size_of(path: &Path) -> u64 {
    let Ok(meta) = fs::symlink_metadata(path) else { return 0 };
    if meta.is_dir() {
        fs::read_dir(path).into_iter().flatten().flatten().map(|e| size_of(&e.path())).sum()
    } else {
        meta.len()
    }
}

/// Copies what stands in the folder of a job to a place of azci's own that is not there yet, a folder with everything in it, links as links. An
/// error when it is more than `room`. `deep`: how many folders are above it. The disk of the cache can take two names of the job for one: the second one would
/// go through a link that the first one is, so it ends the copy.
fn copy_into(from: Stands, to: &Path, room: &mut u64, deep: usize, tell: &mut dyn FnMut(Tell)) -> Result<(), String> {
    tell(Tell::Entry);
    let failed = |e: std::io::Error| crate::fsio::io_error(to, &e);
    crate::disk_names::check_beside(to)?;
    match from {
        // it went while its folder was read
        Stands::Nothing => Ok(()),
        Stands::File(open) => open.copy_to(to, room),
        Stands::Other(shown) => Err(step_read::no_file(&shown)),
        Stands::Folder(_) if deep >= step_read::MOST_DEEP => Err(format!("more than {} folders inside each other", step_read::MOST_DEEP)),
        Stands::Folder(folder) => {
            fs::create_dir(to).map_err(failed)?;
            for name in folder.names()? {
                if !crate::step_place::is_ours(&name.to_string_lossy()) {
                    copy_into(folder.at(&name)?, &to.join(&name), room, deep + 1, tell)?;
                }
            }
            Ok(())
        }
        #[cfg(unix)]
        Stands::Link(target) => std::os::unix::fs::symlink(target, to).map_err(failed),
        #[cfg(not(unix))]
        Stands::Link(_) => Ok(()),
    }
}

/// The folder below the folder of a node that holds the caches of the jobs from other machines, one for each sender and repository.
const FROM: &str = "dircache-from";
/// The most bytes such a cache keeps.
const MOST_FROM_BYTES: u64 = 4 << 30;

/// The caches that a run reaches: its own, which it writes, and the one of the main branch of its repository, which it reads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shelf {
    /// The folder of every cache that shares the room.
    all: PathBuf,
    most: u64,
    own: PathBuf,
    /// `None` for a run of the main branch.
    main: Option<PathBuf>,
}

impl Shelf {
    /// The caches of a run of `repository` below the folder of a node. A job that another machine sent has caches of its own, so that it neither reads
    /// what the jobs here kept nor leaves something under a key they will ask for: `sender` is what `ci_box` says of it.
    pub fn of(node: &Path, sender: Option<&str>, repository: &str, kept_for: &KeptFor) -> Shelf {
        let (all, most) = match sender {
            None => (node.join("dircache"), MOST_TOTAL_BYTES),
            Some(sender) => (node.join(FROM).join(&hex_of(sender.as_bytes())[..32]), MOST_FROM_BYTES),
        };
        let folder = all.join(&hex_of(repository.as_bytes())[..32]);
        let main = (!kept_for.is_main()).then(|| folder.join(KeptFor::Main.folder()));
        Shelf { most, own: folder.join(kept_for.folder()), main, all }
    }

    /// What a restore finds, and in which cache: its own one is asked first for the key and for each restore key, then the one of the main branch, as on
    /// GitHub.
    pub fn lookup(&self, key: &str, restore_keys: &[String], paths: &[String]) -> (Hit, DirCache) {
        let own = DirCache { root: self.own.clone() };
        match (own.lookup(key, restore_keys, paths), &self.main) {
            (Hit::Miss, Some(main)) => {
                let main = DirCache { root: main.clone() };
                (main.lookup(key, restore_keys, paths), main)
            }
            (hit, _) => (hit, own),
        }
    }

    /// Keeps the paths under `key` in the own cache ([`DirCache::save`]), and makes room for them.
    pub fn save(&self, worker: &Result<Worker, String>, key: &str, paths: &[String], work: &Path, most: u64) -> Result<Saved, String> {
        let saved = (DirCache { root: self.own.clone() }).save(worker, key, paths, work, most);
        if matches!(saved, Ok(Saved::Stored(_))) {
            self.trim(self.most);
        }
        saved
    }

    /// Removes entries until all caches together are not larger than `most`: the ones that were used longest ago, those of the main branches last, so
    /// that nobody drives them out by filling a cache of his own. How many went.
    fn trim(&self, most: u64) -> usize {
        let folders = |of: &Path| fs::read_dir(of).into_iter().flatten().flatten().filter(|e| e.file_type().is_ok_and(|kind| kind.is_dir())).map(|e| e.path()).collect::<Vec<_>>();
        let mut entries: Vec<(bool, SystemTime, u64, PathBuf)> = Vec::new();
        for cache in folders(&self.all).iter().flat_map(|repository| folders(repository)) {
            // an azci that was ended while it removed them left these
            for rest in folders(&cache).iter().filter(|entry| entry.file_name().is_some_and(|name| name.to_string_lossy().starts_with(GONE))) {
                // drop: the next save tries again
                let _ = fs::remove_dir_all(rest);
            }
            let is_main = cache.ends_with(KeptFor::Main.folder());
            let kept = folders(&cache).into_iter().filter(|entry| !entry.file_name().is_some_and(|name| name.to_string_lossy().starts_with('.')));
            entries.extend(kept.map(|entry| (is_main, mtime(&DirCache::key_file(&entry)), size_of(&entry), entry)));
        }
        let mut total: u64 = entries.iter().map(|(_, _, size, _)| size).sum();
        entries.sort();
        let mut gone = 0;
        for (_, _, size, path) in entries {
            if total <= most {
                break;
            }
            // under its own name a half removed entry would still be found, for example without its files
            let (Some(cache), Some(name)) = (path.parent(), path.file_name()) else { continue };
            let gone_to = format!("{GONE}{}", name.to_string_lossy());
            let moved = crate::step_place::place_below(cache, &gone_to, &path, crate::step_place::Whose::Azci);
            if moved.is_ok() && fs::remove_dir_all(cache.join(&gone_to)).is_ok() {
                total = total.saturating_sub(size);
                gone += 1;
            }
        }
        gone
    }
}

/// The paths of an entry with their numbers, as the process that copies them reads them: `0/node_modules`.
pub(crate) fn numbered(paths: &[(usize, String)]) -> Vec<String> {
    paths.iter().map(|(number, path)| format!("{number}/{path}")).collect()
}

/// One of them again: the folder of azci's own that is named by the number, and the path.
fn place_of(numbered: &str) -> Result<(usize, &str), String> {
    let place = numbered.split_once('/').and_then(|(number, path)| Some((number.parse().ok()?, path)));
    place.ok_or_else(|| format!("{numbered:?} is no path of an entry"))
}

/// Copies paths of the work folder into the new folder `data`. This and [`bring`] run in the process of [`crate::file_worker`].
pub(crate) fn keep(work: &Path, data: &Path, paths: &[String], most: u64, tell: &mut dyn FnMut(Tell)) -> Result<u64, String> {
    let mut room = most;
    for path in paths {
        let (number, path) = place_of(path)?;
        copy_into(step_read::below(work, path)?, &data.join(number.to_string()), &mut room, 0, tell)?;
    }
    Ok(most - room)
}

/// Copies them back.
pub(crate) fn bring(data: &Path, work: &Path, paths: &[String], most: u64, tell: &mut dyn FnMut(Tell)) -> Result<u64, String> {
    let mut room = most;
    for path in paths {
        let (number, path) = place_of(path)?;
        copy_back(&data.join(number.to_string()), work, path, &mut room, tell)?;
    }
    Ok(most - room)
}

/// Copies an entry of the cache to `rel` below the work folder through open folders: a step can have left a link there that names any
/// place of this machine.
fn copy_back(from: &Path, work: &Path, rel: &str, room: &mut u64, tell: &mut dyn FnMut(Tell)) -> Result<(), String> {
    tell(Tell::Entry);
    let meta = fs::symlink_metadata(from).map_err(|e| format!("{}: {e}", from.display()))?;
    if meta.is_file() {
        *room = room.checked_sub(meta.len()).ok_or_else(|| format!("{}: {} bytes are too big for the {room} bytes of room that are left", from.display(), meta.len()))?;
    }
    if !(rel.is_empty() && meta.is_dir()) {
        crate::step_place::copy_below(work, rel, from, crate::step_place::Whose::Azci)?;
    }
    if meta.is_dir() {
        for entry in fs::read_dir(from).map_err(|e| format!("{}: {e}", from.display()))? {
            let entry = entry.map_err(|e| format!("{}: {e}", from.display()))?;
            copy_back(&entry.path(), work, &crate::step_place::joined(rel, &entry.file_name().to_string_lossy()), room, tell)?;
        }
    }
    Ok(())
}

impl DirCache {
    fn entry(&self, key: &str) -> PathBuf {
        self.root.join(hex_of(key.as_bytes()))
    }

    fn key_file(entry: &Path) -> PathBuf {
        entry.join("key")
    }

    fn same_paths(entry: &Path, paths: &[String]) -> bool {
        fs::read_to_string(entry.join("paths")).is_ok_and(|text| text.lines().eq(paths.iter().map(String::as_str)))
    }

    /// What a restore of `key` (then each restore key in turn) would find for these paths.
    pub fn lookup(&self, key: &str, restore_keys: &[String], paths: &[String]) -> Hit {
        let exact = self.entry(key);
        if Self::key_file(&exact).is_file() && Self::same_paths(&exact, paths) {
            return Hit::Exact;
        }
        let entries: Vec<(PathBuf, String)> = fs::read_dir(&self.root)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| !e.file_name().to_string_lossy().starts_with('.') && e.path().is_dir() && Self::same_paths(&e.path(), paths))
            .filter_map(|e| Some((e.path(), fs::read_to_string(Self::key_file(&e.path())).ok()?)))
            .collect();
        for restore in restore_keys.iter().filter(|r| !r.is_empty()) {
            let newest = entries.iter().filter(|(_, k)| k.starts_with(restore.as_str())).max_by_key(|(dir, _)| mtime(&Self::key_file(dir)));
            if let Some((_, matched)) = newest {
                return Hit::Prefix(matched.clone());
            }
        }
        Hit::Miss
    }

    /// Puts the paths of the entry with this key into the folder `work`. The bytes put back.
    pub fn restore(&self, worker: &Result<Worker, String>, key: &str, paths: &[String], work: &Path) -> Result<u64, String> {
        let entry = self.entry(key);
        let failed = |why: String| format!("cache: {why}");
        let data = entry.join("data");
        // all of them are looked at before the first one is put back: a job whose cache is a miss should not find a part of it
        let (mut folders, mut single) = (Vec::new(), Vec::new());
        for (i, path) in paths.iter().map(|path| crate::step_place::joined("", path)).enumerate() {
            let from = data.join(i.to_string());
            match fs::symlink_metadata(&from) {
                Ok(kept) if kept.is_dir() => folders.push((i, path)),
                Ok(_) => single.push((from, path)),
                // the job that saved the entry did not have this path
                Err(why) if why.kind() == std::io::ErrorKind::NotFound => {}
                Err(why) => return Err(failed(crate::fsio::io_error(&from, &why))),
            }
        }
        // no entry is saved without a path, so somebody has removed them since
        if folders.is_empty() && single.is_empty() {
            return Err(failed("the entry has none of its paths any more".to_string()));
        }
        let worker = if folders.is_empty() { None } else { Some(worker.clone().map_err(failed)?) };
        let mut room = MOST_ENTRY_BYTES;
        for (from, path) in single {
            // one file or one link: the lock would need the whole folder that it goes to
            copy_back(&from, work, &path, &mut room, &mut crate::file_worker::aloud).map_err(failed)?;
        }
        for (_, path) in folders.iter().filter(|(_, path)| !path.is_empty()) {
            crate::step_place::make_below(work, path, crate::step_place::Whose::Azci).map_err(failed)?;
        }
        if let Some(worker) = worker {
            room -= worker.bring(&data, work, &folders, room).map_err(failed)?;
        }
        // the entry was used: the oldest go first
        if let Ok(file) = fs::OpenOptions::new().write(true).open(Self::key_file(&entry)) {
            let _ = file.set_modified(SystemTime::now());
        }
        Ok(MOST_ENTRY_BYTES - room)
    }

    /// Keeps the paths of the folder `work` under `key`, when no entry has the key yet and the paths are not larger than `most`.
    pub fn save(&self, worker: &Result<Worker, String>, key: &str, paths: &[String], work: &Path, most: u64) -> Result<Saved, String> {
        let entry = self.entry(key);
        if entry.exists() {
            return Ok(Saved::Exists);
        }
        // a path that leads through a link names files of this machine, not of the job
        let mut present: Vec<(usize, String)> = Vec::new();
        for (i, path) in paths.iter().map(|path| crate::step_place::joined("", path)).enumerate() {
            match step_read::below(work, &path).map_err(|why| format!("cache: {path}: {why}"))? {
                Stands::Nothing => {}
                Stands::Folder(_) | Stands::File(_) | Stands::Link(_) | Stands::Other(_) => present.push((i, path)),
            }
        }
        if present.is_empty() {
            return Ok(Saved::Absent);
        }
        // by name: it only says early what the copy would find out as well
        let total: u64 = present.iter().map(|(_, p)| size_of(&work.join(p))).sum();
        if total > most {
            return Ok(Saved::TooBig(total));
        }
        fs::create_dir_all(&self.root).map_err(|e| format!("{}: {e}", self.root.display()))?;
        let tmp = self.root.join(format!(".tmp-{}-{}", std::process::id(), &hex_of(key.as_bytes())[..12]));
        let _ = fs::remove_dir_all(&tmp);
        let made = (|| -> Result<(), String> {
            let data = tmp.join("data");
            fs::create_dir_all(&data).map_err(|e| crate::fsio::io_error(&data, &e))?;
            worker.clone()?.keep(work, &data, &present, most)?;
            fs::write(tmp.join("paths"), paths.join("\n")).map_err(|e| crate::fsio::io_error(&tmp.join("paths"), &e))?;
            fs::write(Self::key_file(&tmp), key).map_err(|e| crate::fsio::io_error(&Self::key_file(&tmp), &e))
        })();
        if let Err(why) = made {
            let _ = fs::remove_dir_all(&tmp);
            return Err(format!("cache: {why}"));
        }
        if fs::rename(&tmp, &entry).is_err() {
            // another job saved the same key in the meantime
            let _ = fs::remove_dir_all(&tmp);
            return Ok(Saved::Exists);
        }
        Ok(Saved::Stored(total))
    }
}

#[cfg(test)]
#[path = "dircache_test.rs"]
mod tests;
