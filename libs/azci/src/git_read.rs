//! What azci asks a repository of this machine: which commit a name means, which files a commit or a checkout has, what changed, whether one commit comes
//! before another. azci reads the files of the repository itself, through the library `gix`, and no program is started for it.
//!
//! A repository is written by strangers, and its settings can name programs (`core.fsmonitor`, `filter.lfs.clean`, `diff.external`). [`Reader::of`] gets the
//! folder that `git.rs` makes for one question, with settings that azci wrote, and opens it without the environment and without the settings of the person
//! or of the machine. So a file that `.gitattributes` gives to a filter is compared as it lies on the disk: it can count as changed, and its filter does not
//! run.
//!
//! "Not known" is an answer of its own here. Example: a clone made with `--depth 1` has one commit. Whether another commit comes before it cannot be said
//! from this clone, and [`Reader::order`] says [`Order::NotKnown`] and not "no".

use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque},
    fmt,
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};

use gix::{
    bstr::{BStr, BString, ByteSlice},
    objs::Kind as ObjectKind,
    status::plumbing::{
        index_as_worktree::{traits::FastEq, traits::SubmoduleStatus, EntryStatus},
        index_as_worktree_with_renames::{Entry as Found, VisitEntry},
    },
};

use crate::{
    git_tree::{judged, BadName, Objects, Refused},
    git_wire::{plain_text, Id, NoId, KIND},
};

/// The most memory for one object, and for one that is a commit or a folder.
const LARGEST_OBJECT: u64 = 512 << 20;
const LARGEST_COMMIT: u64 = 4 << 20;
const LARGEST_FOLDER: u64 = 64 << 20;
/// The most commits that are looked at for one question. Linux has more than a million.
const MOST_COMMITS: usize = 20_000_000;
/// The most objects that are taken along into another repository.
const MOST_OBJECTS: usize = 40_000_000;
/// How many tags lie on each other: git makes one.
const MOST_TAGS: usize = 16;
/// The most files and folders of one commit, the most bytes of all their paths, and the most folders in each other. The first two are for a commit that
/// has the same folder again and again: 20 folders that each hold the next one ten times are a few kilobytes, and more files than any disk takes.
const MOST_FILES: usize = 4_000_000;
const MOST_NAMES: usize = 512 << 20;
const MOST_DEPTH: usize = 2_048;

/// Why there is no answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotRead {
    /// The repository names its objects with SHA-256.
    Sha256,
    /// Something in the repository is not as git writes it.
    Broken { what: String, why: String },
    /// The clone lacks this object. A clone with `--filter=blob:none` lacks files.
    Missing(Id),
    /// It is there and it is something else: a folder where a commit was asked for.
    OtherKind { id: Id, kind: Kind, wanted: Kind },
    TooLarge { id: Id, most: u64 },
    TooMany(usize),
    /// The repository has no files beside it.
    NoFiles,
    /// The name of a file is no UTF-8. This is the name with a sign for each part that is none.
    NotUtf8(String),
    /// A commit has a name that no checkout may have: `..`, `.git`.
    Refused(Refused),
    /// The commit has more files than are read, or longer paths.
    TooManyFiles(Id),
    TooManyObjects(usize),
    /// Something on the disk cannot be read.
    Disk { at: PathBuf, why: String },
}

impl fmt::Display for NotRead {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NotRead::Sha256 => write!(to, "{}", NoId::Sha256),
            NotRead::Broken { what, why } => write!(to, "{what} cannot be read: {}", plain_text(why.as_bytes(), 300)),
            NotRead::Missing(id) => write!(to, "this clone lacks {id}: `git fetch --refetch --no-filter` gets what it was made without"),
            NotRead::OtherKind { id, kind, wanted } => write!(to, "{id} is {kind} and not {wanted}"),
            NotRead::TooLarge { id, most } => write!(to, "{id} is larger than {most} bytes"),
            NotRead::TooMany(most) => write!(to, "the history has more than {most} commits"),
            NotRead::NoFiles => write!(to, "this repository has no files beside it"),
            NotRead::NotUtf8(name) => write!(to, "the name of a file is not UTF-8: {}", plain_text(name.as_bytes(), 300)),
            NotRead::Refused(why) => why.fmt(to),
            NotRead::TooManyFiles(id) => write!(to, "the commit {id} has more files than azci reads, or longer paths"),
            NotRead::TooManyObjects(most) => write!(to, "the history has more than {most} objects"),
            NotRead::Disk { at, why } => write!(to, "{}: {why}", at.display()),
        }
    }
}

impl From<NotRead> for String {
    fn from(why: NotRead) -> String {
        why.to_string()
    }
}

pub(crate) fn broken(what: &str) -> impl Fn(gix::Error) -> NotRead + '_ {
    move |e| NotRead::Broken { what: what.to_string(), why: e.to_string() }
}

/// The same for something on the disk.
pub(crate) fn disk(at: &Path) -> impl Fn(std::io::Error) -> NotRead + '_ {
    move |e| NotRead::Disk { at: at.to_path_buf(), why: e.to_string() }
}

/// A path as text. One that is no text is an error: a file that azci lists under another name than its own is a file that it does not see.
pub(crate) fn text(path: &BStr) -> Result<String, NotRead> {
    path.to_str().map(str::to_string).map_err(|_| NotRead::NotUtf8(path.to_str_lossy().into_owned()))
}

/// What an object is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Commit,
    Folder,
    File,
    Tag,
}

impl fmt::Display for Kind {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        to.write_str(match self {
            Kind::Commit => "a commit",
            Kind::Folder => "a folder",
            Kind::File => "a file",
            Kind::Tag => "a tag",
        })
    }
}

impl Kind {
    fn of(kind: ObjectKind) -> Kind {
        match kind {
            ObjectKind::Commit => Kind::Commit,
            ObjectKind::Tree => Kind::Folder,
            ObjectKind::Blob => Kind::File,
            ObjectKind::Tag => Kind::Tag,
        }
    }
}

/// Whether an object is here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Held {
    Here { kind: Kind, size: u64 },
    Missing,
}

/// The content of a file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Content {
    Here(Vec<u8>),
    /// It has this many bytes, which is more than was asked for.
    TooLarge(u64),
    Missing,
}

/// What a name of a commit means: `main`, `v1.0`, `HEAD~2`, `09723a51`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Named {
    Commit(Id),
    /// The repository has nothing of this name, or the short name fits more than one object. The text says which.
    Nothing(String),
    /// The name leads to an object that this clone lacks.
    Missing(Id),
    /// It is the name of a folder or of a file.
    NoCommit { id: Id, kind: Kind },
}

/// What a checkout is at.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Head {
    /// On a branch, with its whole name (`refs/heads/main`), at this commit.
    Branch { name: String, commit: Id },
    /// On a branch that has no commit yet.
    Unborn(String),
    /// At a commit and on no branch.
    Commit(Id),
}

/// What a ref holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Leads {
    /// The name of another ref: `refs/remotes/origin/HEAD` holds `refs/remotes/origin/main`.
    To(String),
    At(Id),
    /// There is no ref of this name.
    Absent,
}

/// Why something about the history cannot be said.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unknown {
    /// The clone was made without the commits before this one (`--depth`).
    Cut(Id),
    /// The clone lacks this commit.
    Missing(Id),
}

impl fmt::Display for Unknown {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Unknown::Cut(id) => write!(to, "this clone has no history before {id}"),
            Unknown::Missing(id) => write!(to, "this clone lacks the commit {id}"),
        }
    }
}

/// Whether one commit is another one or comes before it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Order {
    Before,
    NotBefore,
    NotKnown(Unknown),
}

/// The commit where two histories part.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Common {
    At(Id),
    /// They have no commit in common.
    None,
    NotKnown(Unknown),
}

/// Commits of a history, or why they are not all known.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum History<T> {
    All(Vec<T>),
    NotKnown(Unknown),
}

/// What stands at a path of a commit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum At {
    Absent,
    File(Id),
    /// A file that can be started.
    Program(Id),
    Link(Id),
    Folder(Id),
    /// The commit of another repository.
    Module(Id),
    /// Something that git does not write.
    Other(u16),
}

impl At {
    pub(crate) fn of(mode: u16, id: Id) -> At {
        match mode {
            0o100_644 | 0o100_664 => At::File(id),
            0o100_755 => At::Program(id),
            0o120_000 => At::Link(id),
            0o040_000 => At::Folder(id),
            0o160_000 => At::Module(id),
            other => At::Other(other),
        }
    }
}

/// Before and after one change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Change {
    pub before: At,
    pub after: At,
}

/// Which commit changed a path last.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Last {
    By(Id),
    /// The path was never there.
    Never,
    NotKnown(Unknown),
}

/// A file of the index: what `git add` took.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tracked {
    pub path: String,
    pub at: At,
    pub is: Merge,
}

/// Whether the two sides of a merge disagree about a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Merge {
    Settled,
    Open,
}

/// Something in the checkout that git does not know and that no `.gitignore` names.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Loose {
    File(String),
    /// A folder with a repository of its own. git does not look into it.
    Repository(String),
}

/// A repository, open for questions.
pub struct Reader {
    pub(crate) repository: gix::Repository,
    pub(crate) objects: Objects,
    /// The commits whose history the clone was made without.
    cut: HashSet<Id>,
    /// What was read of the history already.
    known: RefCell<HashMap<Id, Parents>>,
}

impl fmt::Debug for Reader {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        to.debug_struct("Reader").field("folder", &self.repository.git_dir()).field("files", &self.repository.workdir()).finish_non_exhaustive()
    }
}

/// Commits with all those before them ([`Reader::past`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Past {
    pub commits: Vec<Id>,
    /// Those of them whose own past the clone was made without.
    pub cut: Vec<Id>,
}

/// The commits before one.
#[derive(Clone, Debug)]
enum Parents {
    Of(Vec<Id>),
    Unknown(Unknown),
}

impl Reader {
    /// `folder` is a repository with settings that azci wrote; `files` is where its files are.
    pub fn of(folder: &Path, files: Option<&Path>) -> Result<Reader, NotRead> {
        let settings = [
            // a ref below refs/replace/ shows one commit in the place of another, and this file says which commit comes before which without the commits
            BString::from("core.useReplaceRefs=false"),
            BString::from("core.commitGraph=false"),
            BString::from("core.fsmonitor=false"),
            BString::from(format!("gitoxide.objects.allocLimit={LARGEST_OBJECT}")),
        ];
        // the folder was made by azci or judged by `git.rs`, and the owner of the files was looked at there
        let options = gix::open::Options::isolated().open_path_as_is(true).with_enforced_trust(gix::sec::Trust::Full).config_overrides(settings);
        let mut repository = gix::open_opts(folder, options).map_err(|e| {
            let is_other = e.to_string().to_ascii_lowercase().contains("sha256");
            if is_other { NotRead::Sha256 } else { broken("the repository")(e) }
        })?;
        // where the files are is said here and in no settings: a setting can say it in another way for each system
        repository.set_workdir(files.map(Path::to_path_buf)).map_err(broken("the folder with the files"))?;
        let cut = crate::git_wire::shallow_of(repository.common_dir()).map_err(|fault| NotRead::Broken { what: "the list of the commits without history".to_string(), why: fault.to_string() })?;
        let objects = Objects::at(&repository.common_dir().join("objects"), LARGEST_OBJECT).map_err(|e| NotRead::Broken { what: "the folder of the objects".to_string(), why: e.to_string() })?;
        Ok(Reader { repository, objects, cut: cut.into_iter().collect(), known: RefCell::default() })
    }

    // -----------------------------------------------------------------------------------------------------------
    // objects

    pub fn held(&self, id: Id) -> Result<Held, NotRead> {
        let found = self.objects.find(id).map_err(|e| broken(&id.to_string())(e))?;
        Ok(found.map_or(Held::Missing, |(kind, size)| Held::Here { kind: Kind::of(kind), size }))
    }

    /// The bytes of an object that has to be a `kind`.
    fn bytes(&self, id: Id, kind: ObjectKind, most: u64) -> Result<Vec<u8>, NotRead> {
        match self.held(id)? {
            Held::Missing => Err(NotRead::Missing(id)),
            Held::Here { kind: found, .. } if found != Kind::of(kind) => Err(NotRead::OtherKind { id, kind: found, wanted: Kind::of(kind) }),
            Held::Here { size, .. } if size > most => Err(NotRead::TooLarge { id, most }),
            Held::Here { .. } => self.objects.read(id, kind, most, &id.to_string()).map_err(|why: Refused| NotRead::Broken { what: id.to_string(), why: why.to_string() }),
        }
    }

    /// The content of a file, if it has at most `most` bytes.
    pub fn content(&self, id: Id, most: u64) -> Result<Content, NotRead> {
        match self.held(id)? {
            Held::Missing => Ok(Content::Missing),
            Held::Here { kind: Kind::File, size } if size > most => Ok(Content::TooLarge(size)),
            Held::Here { .. } => self.bytes(id, ObjectKind::Blob, most).map(Content::Here),
        }
    }

    // -----------------------------------------------------------------------------------------------------------
    // names

    /// The commit that a name means, as `git rev-parse NAME^{commit}` finds it.
    pub fn commit(&self, name: &str) -> Result<Named, NotRead> {
        match Id::read(name) {
            Ok(id) => return self.commit_at(id),
            Err(NoId::Sha256) => return Err(NotRead::Sha256),
            Err(NoId::Other(_)) => {}
        }
        match self.repository.rev_parse_single(name) {
            Ok(id) => self.commit_at(Id::of(id.detach())),
            Err(why) => Ok(Named::Nothing(plain_text(why.probable_cause().to_string().as_bytes(), 300))),
        }
    }

    /// The commit that an object is or that a tag is on.
    pub(crate) fn commit_at(&self, start: Id) -> Result<Named, NotRead> {
        let mut id = start;
        for _ in 0..MOST_TAGS {
            match self.held(id)? {
                Held::Missing => return Ok(Named::Missing(id)),
                Held::Here { kind: Kind::Commit, .. } => return Ok(Named::Commit(id)),
                Held::Here { kind: Kind::Tag, .. } => {
                    let text = self.bytes(id, ObjectKind::Tag, LARGEST_COMMIT)?;
                    id = gix::objs::TagRefIter::from_bytes(&text, KIND).target_id().map(Id::of).map_err(broken("a tag"))?;
                }
                Held::Here { kind, .. } => return Ok(Named::NoCommit { id, kind }),
            }
        }
        Err(NotRead::Broken { what: start.to_string(), why: format!("more than {MOST_TAGS} tags on each other") })
    }

    /// The commit that the checkout is at.
    pub fn head_commit(&self) -> Result<Id, NotRead> {
        match self.head()? {
            Head::Branch { commit, .. } | Head::Commit(commit) => Ok(commit),
            Head::Unborn(name) => Err(NotRead::Broken { what: name, why: "the branch has no commit yet".to_string() }),
        }
    }

    /// What the checkout is at.
    pub fn head(&self) -> Result<Head, NotRead> {
        let name = match self.leads("HEAD")? {
            Leads::At(commit) => return Ok(Head::Commit(commit)),
            Leads::Absent => return Err(NotRead::Broken { what: "HEAD".to_string(), why: "it is not there".to_string() }),
            Leads::To(name) => name,
        };
        Ok(match self.commit(&name)? {
            Named::Commit(commit) => Head::Branch { name, commit },
            Named::Missing(id) => return Err(NotRead::Missing(id)),
            Named::NoCommit { id, kind } => return Err(NotRead::OtherKind { id, kind, wanted: Kind::Commit }),
            Named::Nothing(_) => Head::Unborn(name),
        })
    }

    /// What the ref with this whole name holds (`refs/remotes/origin/HEAD`).
    pub fn leads(&self, name: &str) -> Result<Leads, NotRead> {
        let found = self.repository.try_find_reference(name).map_err(broken("a ref"))?;
        // `main` is found as `refs/heads/main` too: the whole name was asked for
        let Some(found) = found.filter(|found| found.name().as_bstr() == name) else { return Ok(Leads::Absent) };
        Ok(match found.target() {
            gix::refs::TargetRef::Object(id) => Leads::At(Id::of(id.to_owned())),
            gix::refs::TargetRef::Symbolic(to) => Leads::To(to.as_bstr().to_string()),
        })
    }

    /// The whole name of the ref that a short name means, as `git rev-parse --symbolic-full-name` finds it: `origin` is `refs/remotes/origin/main` when
    /// `refs/remotes/origin/HEAD` leads there.
    pub fn full_name(&self, name: &str) -> Result<Option<String>, NotRead> {
        let places = [name.to_string(), format!("refs/{name}"), format!("refs/tags/{name}"), format!("refs/heads/{name}"), format!("refs/remotes/{name}"), format!("refs/remotes/{name}/HEAD")];
        for place in places {
            let mut at = place;
            for _ in 0..MOST_TAGS {
                match self.leads(&at)? {
                    Leads::To(next) => at = next,
                    Leads::At(_) => return Ok(Some(at)),
                    Leads::Absent => break,
                }
            }
        }
        Ok(None)
    }

    /// The refs below a folder (`refs/heads/`) with the object that each leads to. One that leads nowhere is left out, as in `git for-each-ref`.
    pub fn refs(&self, folder: &str) -> Result<Vec<(String, Id)>, NotRead> {
        let platform = self.repository.references().map_err(broken("the refs"))?;
        let mut found = Vec::new();
        for one in platform.prefixed(folder).map_err(broken("the refs"))? {
            let Ok(mut one) = one else { continue };
            let name = one.name().as_bstr().to_string();
            if let Ok(id) = one.follow_to_object() {
                found.push((name, Id::of(id.detach())));
            }
        }
        found.sort();
        Ok(found)
    }

    // -----------------------------------------------------------------------------------------------------------
    // history

    fn parents(&self, id: Id) -> Result<Parents, NotRead> {
        if let Some(known) = self.known.borrow().get(&id) {
            return Ok(known.clone());
        }
        let found = match self.held(id)? {
            // it is not kept in mind: a fetch can bring it
            Held::Missing => return Ok(Parents::Unknown(Unknown::Missing(id))),
            Held::Here { .. } => {
                let text = self.bytes(id, ObjectKind::Commit, LARGEST_COMMIT)?;
                let mut ids = Vec::new();
                for part in gix::objs::CommitRefIter::from_bytes(&text, KIND) {
                    match part.map_err(broken("a commit"))? {
                        gix::objs::commit::ref_iter::Token::Tree { .. } => {}
                        gix::objs::commit::ref_iter::Token::Parent { id } => ids.push(Id::of(id)),
                        _ => break,
                    }
                }
                if self.cut.contains(&id) && !ids.is_empty() { Parents::Unknown(Unknown::Cut(id)) } else { Parents::Of(ids) }
            }
        };
        let mut known = self.known.borrow_mut();
        if known.len() >= MOST_COMMITS {
            return Err(NotRead::TooMany(MOST_COMMITS));
        }
        known.insert(id, found.clone());
        Ok(found)
    }

    /// Goes from `start` to the commits before it, the near ones first. `enters` says whether a commit is gone into; the walk ends at the first one that
    /// `ends` takes, and that one is the answer. The times in the commits do not count: whoever makes a commit writes them.
    fn walk(&self, start: Id, enters: &dyn Fn(Id) -> bool, ends: &dyn Fn(Id) -> bool) -> Result<Walked, NotRead> {
        let mut walked = Walked { seen: HashSet::new(), unknown: None, end: None };
        let mut open = VecDeque::from([start]);
        while let Some(at) = open.pop_front() {
            if !enters(at) || !walked.seen.insert(at) {
                continue;
            }
            if ends(at) {
                walked.end = Some(at);
                break;
            }
            match self.parents(at)? {
                Parents::Of(ids) => open.extend(ids),
                Parents::Unknown(why) => {
                    walked.unknown.get_or_insert(why);
                }
            }
        }
        Ok(walked)
    }

    /// Whether a commit names others before it, also when the clone lacks them.
    pub fn has_past(&self, commit: Id) -> Result<bool, NotRead> {
        match self.parents(commit)? {
            Parents::Of(ids) => Ok(!ids.is_empty()),
            Parents::Unknown(Unknown::Cut(_)) => Ok(true),
            Parents::Unknown(Unknown::Missing(id)) => Err(NotRead::Missing(id)),
        }
    }

    /// The commits that these ones have before them, and they themselves; and those among them whose own past the clone was made without.
    pub fn past(&self, starts: &[Id]) -> Result<Past, NotRead> {
        let (mut seen, mut past) = (HashSet::new(), Past::default());
        let mut open: VecDeque<Id> = starts.iter().copied().collect();
        while let Some(at) = open.pop_front() {
            if !seen.insert(at) {
                continue;
            }
            match self.parents(at)? {
                Parents::Of(ids) => open.extend(ids),
                Parents::Unknown(Unknown::Cut(_)) => past.cut.push(at),
                Parents::Unknown(Unknown::Missing(id)) => return Err(NotRead::Missing(id)),
            }
            past.commits.push(at);
        }
        Ok(past)
    }

    /// All objects that belong to these ones, each once: of a tag what it is on, of a commit its folders and files, but not the commits before it. Each one
    /// is there.
    pub fn parts(&self, of: &[Id]) -> Result<Vec<Id>, NotRead> {
        let mut seen: HashSet<Id> = HashSet::new();
        let mut out: Vec<Id> = of.iter().copied().filter(|id| seen.insert(*id)).collect();
        // the list grows while it is gone through
        let mut next = 0;
        while let Some(id) = out.get(next).copied() {
            next += 1;
            if out.len() > MOST_OBJECTS {
                return Err(NotRead::TooManyObjects(MOST_OBJECTS));
            }
            match self.held(id)? {
                Held::Missing => return Err(NotRead::Missing(id)),
                Held::Here { kind: Kind::File, .. } => {}
                Held::Here { kind: Kind::Commit, .. } => {
                    let folder = self.folder_of(id)?;
                    if seen.insert(folder) {
                        out.push(folder);
                    }
                }
                Held::Here { kind: Kind::Tag, .. } => {
                    let text = self.bytes(id, ObjectKind::Tag, LARGEST_COMMIT)?;
                    let on = gix::objs::TagRefIter::from_bytes(&text, KIND).target_id().map(Id::of).map_err(broken("a tag"))?;
                    if seen.insert(on) {
                        out.push(on);
                    }
                }
                Held::Here { kind: Kind::Folder, .. } => {
                    let data = self.bytes(id, ObjectKind::Tree, LARGEST_FOLDER)?;
                    for entry in gix::objs::TreeRefIter::from_bytes(&data, KIND) {
                        let entry = entry.map_err(broken("a folder"))?;
                        let part = Id::of(entry.oid.to_owned());
                        match At::of(entry.mode.value(), part) {
                            // the commit of another repository
                            At::Module(_) => {}
                            _ => {
                                if seen.insert(part) {
                                    out.push(part);
                                }
                            }
                        }
                    }
                }
            }
        }
        Ok(out)
    }

    /// Whether `old` is `later` or one of the commits before it.
    pub fn order(&self, old: Id, later: Id) -> Result<Order, NotRead> {
        let walked = self.walk(later, &|_| true, &|id| id == old)?;
        Ok(match (walked.end, walked.unknown) {
            (Some(_), _) => Order::Before,
            (None, Some(why)) => Order::NotKnown(why),
            (None, None) => Order::NotBefore,
        })
    }

    /// The refs whose history has the commit, as `git for-each-ref --contains` lists them. One whose history is cut before it is not among them.
    pub fn holders(&self, commit: Id) -> Result<Vec<String>, NotRead> {
        // what is known of each commit: whether it is the one asked for, or has it before it
        let mut has: HashMap<Id, bool> = HashMap::from([(commit, true)]);
        let mut out = Vec::new();
        for (name, id) in self.refs("refs/")? {
            let Named::Commit(tip) = self.commit_at(id)? else { continue };
            let mut open = vec![tip];
            while let Some(at) = open.last().copied() {
                if has.contains_key(&at) {
                    open.pop();
                    continue;
                }
                let before = match self.parents(at)? {
                    Parents::Of(ids) => ids,
                    Parents::Unknown(_) => Vec::new(),
                };
                if before.iter().any(|id| has.get(id) == Some(&true)) {
                    has.insert(at, true);
                } else if let Some(next) = before.iter().find(|id| !has.contains_key(id)) {
                    open.push(*next);
                } else {
                    has.insert(at, false);
                }
            }
            if has.get(&tip) == Some(&true) {
                out.push(name);
            }
        }
        Ok(out)
    }

    /// The commit where two histories part, as `git merge-base` finds it.
    pub fn common(&self, one: Id, other: Id) -> Result<Common, NotRead> {
        let (of_one, of_other) = (self.walk(one, &|_| true, &|_| false)?, self.walk(other, &|_| true, &|_| false)?);
        let unknown = of_one.unknown.or(of_other.unknown);
        // a commit counts when no other common one comes after it
        let mut shared: HashSet<Id> = of_one.seen.intersection(&of_other.seen).copied().collect();
        for id in of_one.seen.intersection(&of_other.seen) {
            if let Parents::Of(ids) = self.parents(*id)? {
                ids.iter().for_each(|parent| {
                    shared.remove(parent);
                });
            }
        }
        // two sides that were merged into each other have more than one: git names the newest first
        let mut best: Vec<(i64, Id)> = shared.into_iter().map(|id| Ok((self.time(id)?, id))).collect::<Result<_, NotRead>>()?;
        best.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
        Ok(match (best.first(), unknown) {
            (Some((_, id)), _) => Common::At(*id),
            (None, Some(why)) => Common::NotKnown(why),
            (None, None) => Common::None,
        })
    }

    /// The commits that `to` has and `from` has not, each after those before it. In a clone without its whole history it can be more of them: those that
    /// `from` has too, behind its cut.
    pub fn since(&self, from: Id, to: Id) -> Result<History<Id>, NotRead> {
        let old = self.walk(from, &|_| true, &|_| false)?.seen;
        let new = self.walk(to, &|id| !old.contains(&id), &|_| false)?;
        if let Some(why) = new.unknown {
            return Ok(History::NotKnown(why));
        }
        // a commit is written down when all of those before it are
        let (mut out, mut done) = (Vec::new(), HashSet::new());
        let mut open = vec![(to, 0)];
        while let Some((at, next)) = open.pop() {
            if done.contains(&at) || !new.seen.contains(&at) {
                continue;
            }
            let Parents::Of(ids) = self.parents(at)? else { continue };
            match ids.get(next) {
                Some(before) => open.extend([(at, next + 1), (*before, 0)]),
                None => {
                    done.insert(at);
                    out.push(at);
                }
            }
        }
        Ok(History::All(out))
    }

    // -----------------------------------------------------------------------------------------------------------
    // commits and their files

    fn part<T>(&self, commit: Id, take: impl FnOnce(&gix::objs::CommitRef<'_>) -> Result<T, gix::Error>) -> Result<T, NotRead> {
        let text = self.bytes(commit, ObjectKind::Commit, LARGEST_COMMIT)?;
        gix::objs::CommitRef::from_bytes(&text, KIND).and_then(|commit| take(&commit)).map_err(broken("a commit"))
    }

    fn time(&self, commit: Id) -> Result<i64, NotRead> {
        self.part(commit, |commit| commit.time().map(|time| time.seconds))
    }

    /// The folder with all files of a commit.
    pub fn folder_of(&self, commit: Id) -> Result<Id, NotRead> {
        self.part(commit, |commit| Ok(Id::of(commit.tree())))
    }

    /// The first line of what was written about a commit.
    pub fn title(&self, commit: Id) -> Result<String, NotRead> {
        self.part(commit, |commit| Ok(plain_text(&commit.message_summary(), 1_000)))
    }

    /// The whole text that was written about a commit.
    pub fn message(&self, commit: Id) -> Result<String, NotRead> {
        self.part(commit, |commit| Ok(commit.message.to_str_lossy().into_owned()))
    }

    /// The name of who made a commit, as the commit says it.
    pub fn author(&self, commit: Id) -> Result<String, NotRead> {
        self.part(commit, |commit| commit.author().map(|who| plain_text(who.name.trim(), 200)))
    }

    /// The first signs of a name, as many as this repository needs to tell it from others.
    pub fn short(&self, id: Id) -> String {
        use gix::prelude::ObjectIdExt;
        id.raw().to_owned().attach(&self.repository).shorten_or_id().to_string()
    }

    /// What stands at `path` in a commit: `azci.json`, `libs/azci/Cargo.toml`.
    pub fn at(&self, commit: Id, path: &str) -> Result<At, NotRead> {
        let mut at = At::Folder(self.folder_of(commit)?);
        for part in path.split('/') {
            let At::Folder(folder) = at else { return Ok(At::Absent) };
            let data = self.bytes(folder, ObjectKind::Tree, LARGEST_FOLDER)?;
            at = At::Absent;
            for entry in gix::objs::TreeRefIter::from_bytes(&data, KIND) {
                let entry = entry.map_err(broken("a folder"))?;
                if entry.filename == part {
                    at = At::of(entry.mode.value(), Id::of(entry.oid.to_owned()));
                    break;
                }
            }
        }
        Ok(at)
    }

    /// The files of a commit with their paths from the top, as `git ls-tree -r` lists them. Links and submodules are among them, and folders are parts of
    /// the paths. A name that leads elsewhere is an error, so a path of this list can be joined to a folder.
    pub fn files_of(&self, commit: Id) -> Result<BTreeMap<BString, At>, NotRead> {
        let mut out = BTreeMap::new();
        let (mut count, mut names) = (0, 0);
        let mut open = vec![(BString::default(), self.folder_of(commit)?, 0)];
        while let Some((above, folder, depth)) = open.pop() {
            let data = self.bytes(folder, ObjectKind::Tree, LARGEST_FOLDER)?;
            for entry in gix::objs::TreeRefIter::from_bytes(&data, KIND) {
                let entry = entry.map_err(broken("a folder"))?;
                let mut path = above.clone();
                path.extend_from_slice(entry.filename);
                (count, names) = (count + 1, names + path.len());
                if count > MOST_FILES || names > MOST_NAMES || depth >= MOST_DEPTH {
                    return Err(NotRead::TooManyFiles(commit));
                }
                match judged(entry.filename, cfg!(windows)) {
                    // the caller says whether it needs a text
                    Ok(_) | Err(BadName::NotUtf8) => {}
                    Err(what) => return Err(NotRead::Refused(Refused::Name { path: path.to_str_lossy().into_owned(), what })),
                }
                match At::of(entry.mode.value(), Id::of(entry.oid.to_owned())) {
                    At::Folder(id) => {
                        path.push(b'/');
                        open.push((path, id, depth + 1));
                    }
                    at => {
                        if out.insert(path.clone(), at).is_some() {
                            return Err(NotRead::Refused(Refused::Twice(path.to_str_lossy().into_owned())));
                        }
                    }
                }
            }
        }
        Ok(out)
    }

    /// Each change of a path in the commits that `to` has and `from` has not, the oldest first. A merge is compared with each side.
    pub fn changes(&self, from: Id, to: Id, path: &str) -> Result<History<Change>, NotRead> {
        let commits = match self.since(from, to)? {
            History::All(commits) => commits,
            History::NotKnown(why) => return Ok(History::NotKnown(why)),
        };
        let mut known: HashMap<Id, At> = HashMap::new();
        let mut at = |commit: Id| -> Result<At, NotRead> {
            if let Some(at) = known.get(&commit) {
                return Ok(*at);
            }
            let found = self.at(commit, path)?;
            known.insert(commit, found);
            Ok(found)
        };
        let mut out = Vec::new();
        for commit in commits {
            let after = at(commit)?;
            let Parents::Of(parents) = self.parents(commit)? else { continue };
            // the first commit of a history has every file as a new one
            let before = if parents.is_empty() { vec![At::Absent] } else { parents.into_iter().map(&mut at).collect::<Result<_, _>>()? };
            out.extend(before.into_iter().filter(|before| *before != after).map(|before| Change { before, after }));
        }
        Ok(History::All(out))
    }

    /// The commit that a path has its present content from, as `git log -1 -- PATH` finds it: a merge that took one side as it was does not count.
    pub fn last_change(&self, commit: Id, path: &str) -> Result<Last, NotRead> {
        let (mut here, mut now) = (commit, self.at(commit, path)?);
        loop {
            let parents = match self.parents(here)? {
                Parents::Of(parents) => parents,
                Parents::Unknown(why) => return Ok(Last::NotKnown(why)),
            };
            if parents.is_empty() {
                return Ok(if now == At::Absent { Last::Never } else { Last::By(here) });
            }
            let mut same = None;
            for parent in parents {
                let before = self.at(parent, path)?;
                if before == now {
                    same = Some((parent, before));
                    break;
                }
            }
            match same {
                Some((parent, before)) => (here, now) = (parent, before),
                None => return Ok(Last::By(here)),
            }
        }
    }

    // -----------------------------------------------------------------------------------------------------------
    // the checkout

    fn index(&self) -> Result<gix::worktree::Index, NotRead> {
        self.repository.index_or_empty().map_err(broken("the index"))
    }

    /// The entries of an index, with the files of a folder that a sparse checkout keeps as one entry.
    fn entries(&self, index: &gix::index::State) -> Result<Vec<Tracked>, NotRead> {
        let mut out: Vec<Tracked> = Vec::with_capacity(index.entries().len());
        for entry in index.entries() {
            let path = text(entry.path(index))?;
            let is = if entry.stage() == gix::index::entry::Stage::Unconflicted { Merge::Settled } else { Merge::Open };
            if entry.mode.is_sparse() {
                let below = self.repository.index_from_tree(&entry.id).map_err(broken("a folder of a sparse checkout"))?;
                let folder = path.trim_end_matches('/');
                out.extend(self.entries(&below)?.into_iter().map(|file| Tracked { path: format!("{folder}/{}", file.path), ..file }));
                continue;
            }
            // a file that a merge left open has up to three entries
            if is == Merge::Open && out.last().is_some_and(|last| last.path == path) {
                continue;
            }
            let mode = u16::try_from(entry.mode.bits()).unwrap_or(0);
            out.push(Tracked { path, at: At::of(mode, Id::of(entry.id)), is });
        }
        Ok(out)
    }

    /// The files that git knows, as `git ls-files --stage` lists them, each once.
    pub fn tracked(&self) -> Result<Vec<Tracked>, NotRead> {
        let index = self.index()?;
        self.entries(&index)
    }

    /// What lies in the checkout and is neither known to git nor named by a `.gitignore`: `git ls-files --others --exclude-standard`.
    pub fn loose(&self) -> Result<Vec<Loose>, NotRead> {
        if self.repository.workdir().is_none() {
            return Err(NotRead::NoFiles);
        }
        let what = "the checkout";
        let options = self.repository.dirwalk_options().map_err(broken(what))?.emit_untracked(gix::dir::walk::EmissionMode::Matching).emit_ignored(None).recurse_repositories(false);
        let walk = self.repository.dirwalk_iter(self.index()?, None::<&str>, Default::default(), options).map_err(broken(what))?;
        let mut out = Vec::new();
        for item in walk {
            let entry = item.map_err(broken(what))?.entry;
            if entry.status != gix::dir::entry::Status::Untracked {
                continue;
            }
            let path = text(entry.rela_path.as_ref())?;
            match entry.disk_kind {
                Some(gix::dir::entry::Kind::File | gix::dir::entry::Kind::Symlink) => out.push(Loose::File(path)),
                Some(gix::dir::entry::Kind::Repository) => out.push(Loose::Repository(path)),
                // an empty folder, a pipe or a socket: git keeps none of them
                Some(gix::dir::entry::Kind::Directory | gix::dir::entry::Kind::Untrackable) | None => {}
            }
        }
        out.sort();
        Ok(out)
    }

    /// The files that are other ones than those of the index: `git diff --name-only`. A file is read when its size or its time say that it can have changed.
    /// A submodule is not looked at.
    pub fn changed(&self) -> Result<BTreeSet<String>, NotRead> {
        if self.repository.workdir().is_none() {
            return Err(NotRead::NoFiles);
        }
        let index = self.index()?;
        let mut names = Names(Vec::new());
        let stop = AtomicBool::new(false);
        let options = gix::status::index_worktree::Options { sorting: None, dirwalk_options: None, rewrites: None, ..Default::default() };
        self.repository
            .index_worktree_status(&index, None::<&BStr>, &mut names, FastEq, NoModules, &mut gix::progress::Discard, &stop, options)
            .map_err(broken("the checkout"))?;
        names.0.iter().map(|name| text(name.as_ref())).collect()
    }

    /// The files of the index that are other ones than those of the commit: `git diff --cached --name-only`.
    pub fn added(&self) -> Result<BTreeSet<String>, NotRead> {
        let commit = match self.head()? {
            Head::Branch { commit, .. } | Head::Commit(commit) => Some(commit),
            Head::Unborn(_) => None,
        };
        let old = match commit {
            Some(commit) => {
                let folder = self.folder_of(commit)?;
                let list = self.repository.index_from_tree(folder.raw()).map_err(broken("the files of the commit"))?;
                self.entries(&list)?
            }
            None => Vec::new(),
        };
        let by_path = |list: Vec<Tracked>| -> BTreeMap<String, (At, Merge)> { list.into_iter().map(|file| (file.path, (file.at, file.is))).collect() };
        let (old, new) = (by_path(old), by_path(self.tracked()?));
        let is_other = |path: &&String| old.get(*path) != new.get(*path) || new.get(*path).is_some_and(|(_, is)| *is == Merge::Open);
        Ok(old.keys().chain(new.keys()).filter(is_other).cloned().collect())
    }
}

/// What a walk through the history found.
struct Walked {
    seen: HashSet<Id>,
    /// The first place where the history is not known further.
    unknown: Option<Unknown>,
    end: Option<Id>,
}

/// Takes the names of the files that changed.
struct Names(Vec<BString>);

impl<'a> VisitEntry<'a> for Names {
    type ContentChange = ();
    type SubmoduleStatus = ();

    fn visit_entry(&mut self, entry: Found<'a, (), ()>) {
        match entry {
            // the file is the same one, and only its time is another
            Found::Modification { status: EntryStatus::NeedsUpdate(_), .. } => {}
            Found::Modification { rela_path, status: EntryStatus::Conflict { .. } | EntryStatus::Change(_) | EntryStatus::IntentToAdd, .. } => {
                self.0.push(rela_path.to_owned());
            }
            // these two come from a walk through the folders, which is switched off
            Found::DirectoryContents { .. } | Found::Rewrite { .. } => {}
        }
    }
}

/// Leaves submodules out: each is a repository with settings of its own, which `git.rs` opens by itself.
#[derive(Clone)]
struct NoModules;

impl SubmoduleStatus for NoModules {
    type Output = ();

    fn status(&mut self, _entry: &gix::index::Entry, _path: &BStr) -> gix::Result<Option<()>> {
        Ok(None)
    }
}

#[cfg(test)]
#[path = "git_read_test.rs"]
mod tests;
