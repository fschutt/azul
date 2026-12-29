//! What changed in a checkout, how old its branches are, and how far two of them are apart.
//!
//! The library gix reads the repository, and gix obeys settings: `git status` and gix both start `filter.x.clean` for a file that `.gitattributes` gives to
//! the filter `x`. So gix never sees the folder of the repository. It opens a folder of ours ([`OwnFolder`]) with settings that we write: a few values of the
//! real ones, each taken by its name ([`OF_THE_REPOSITORY`]), and the way to the objects. The branches are read by us, and the index is a copy.
//!
//! A file that belongs to a filter is compared as it lies on the disk. Example: git-lfs keeps a pointer in the repository and the picture on the disk. Such a
//! file counts as changed when its size or time is another one than in the index, until the person runs `git status`.
//!
//! A submodule is a repository with settings of its own. It is not looked into, and it does not count as a change.

use std::{
    collections::BTreeSet,
    fmt, fs, io,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc,
    },
    time::Duration,
};

use gix::bstr::BString;

use crate::{
    own::OwnFolder,
    person::{self, Person},
    place::is_on_another_computer,
    read::{Fault, Folder, Is},
    repository::{Head, Repository},
    settings::Settings,
};

/// The settings of a repository that count here: how its files lie on this disk. Every other one is passed over.
static OF_THE_REPOSITORY: [&str; 6] = ["filemode", "ignorecase", "symlinks", "precomposeunicode", "autocrlf", "eol"];
/// Those that the person can set for all repositories.
static OF_THE_PERSON: [&str; 2] = ["autocrlf", "eol"];
/// The most memory for one object of the repository.
const LARGEST_OBJECT: u64 = 256 << 20;
/// The most bytes of the index, and the most parts of one that lies in parts.
const LARGEST_INDEX: u64 = 256 << 20;
const MOST_INDEX_PARTS: usize = 8;
/// The most bytes of a list of patterns, and of the list of commits without history.
const LARGEST_LIST: u64 = 16 << 20;
/// How many folders of objects lead to one another, and the most packs of one.
const MOST_ALTERNATES: usize = 5;
const MOST_PACKS: usize = 20_000;
/// The most folders of a checkout that are looked at for another repository.
const MOST_FOLDERS: usize = 100_000;
/// How long a look that is out of time has to end by itself.
const GRACE: Duration = Duration::from_secs(1);

/// How much a look may cost.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// The most files that the index may have.
    pub files: usize,
    /// How long one question may take. Zero: no question is asked.
    pub time: Duration,
    /// The most changes that are listed. The others are counted.
    pub listed: usize,
    /// The most commits that are counted between two branches.
    pub commits: usize,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits { files: 150_000, time: Duration::from_secs(3), listed: 20_000, commits: 1_000 }
    }
}

/// Why there is no answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotKnown {
    /// The repository has no files beside it.
    NoFiles,
    /// The index has more files than [`Limits::files`].
    TooManyFiles(usize),
    OutOfTime,
    /// The repository names its objects with SHA-256, which is not read here.
    Sha256,
    /// Its objects are on another computer, says this file.
    ObjectsElsewhere(PathBuf),
    /// A file or a folder of the repository was not read.
    Fault(Fault),
    /// What gix says about it.
    Failed(String),
}

impl fmt::Display for NotKnown {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NotKnown::NoFiles => write!(to, "this repository has no files beside it"),
            NotKnown::TooManyFiles(count) => write!(to, "the repository has {count} files, which are too many for a look"),
            NotKnown::OutOfTime => write!(to, "the look took too long"),
            NotKnown::Sha256 => write!(to, "the repository names its objects with SHA-256, which is not read here"),
            NotKnown::ObjectsElsewhere(at) => write!(to, "{} names a folder on another computer", at.display()),
            NotKnown::Fault(why) => why.fmt(to),
            NotKnown::Failed(why) => write!(to, "{why}"),
        }
    }
}

impl std::error::Error for NotKnown {}

impl From<Fault> for NotKnown {
    fn from(why: Fault) -> NotKnown {
        NotKnown::Fault(why)
    }
}

fn failed(why: impl fmt::Display) -> NotKnown {
    NotKnown::Failed(why.to_string())
}

/// Which files that git does not know are listed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum New {
    LeftOut,
    /// Each one, but a folder with new files only is one entry: `notes/`. Those that a `.gitignore` names are not there.
    ByFolder,
}

/// How a file with a new name is told.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Renames {
    /// As one change with the old name.
    Found,
    /// As one file that went and one that came.
    AsTwo,
}

/// Between which two a change is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Between {
    /// The commit and the index: what the next commit takes.
    CommitAndIndex,
    /// The index and the files on the disk.
    IndexAndFiles,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum How {
    Added,
    Modified,
    Deleted,
    Renamed { from: String },
    Copied { from: String },
    /// A file became a link, or the other way round.
    OtherKind,
    /// Both sides of a merge changed it, and nobody has decided yet.
    Conflict,
    /// git does not know the file.
    New,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    /// The path from the top of the files, with `/`.
    pub path: String,
    pub between: Between,
    pub how: How,
}

/// The changes of a checkout.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Changes {
    /// Those of files that git knows by their path, then the new files. A file that was added and then written to again is there twice.
    pub list: Vec<Change>,
    /// How many files that git knows have a change, also those that are not listed.
    pub known: usize,
    /// How many new files or folders there are.
    pub new: usize,
    /// How many changes are not in the list.
    pub more: usize,
}

/// A branch with the time of its last commit in seconds since 1970.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tip {
    pub name: String,
    pub time: i64,
}

/// How many commits one branch has that another one lacks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Apart {
    pub ahead: usize,
    pub behind: usize,
    /// One of them stopped at [`Limits::commits`]: there are at least so many.
    pub capped: bool,
}

/// Whether a question needs the index.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Index {
    Taken,
    LeftOut,
}

/// The folder of ours, open with gix. gix has files of it open, so it goes first.
struct Opened {
    repository: gix::Repository,
    _folder: OwnFolder,
}

/// Opens a repository that this program has written itself: `folder` holds our settings, and `files` is where the files are. Neither the environment nor the
/// settings of the person or of the machine count. This is the one place that opens a repository with gix.
pub fn open_ours(folder: &Path, files: Option<&Path>, largest_object: u64) -> Result<gix::Repository, gix::Error> {
    let settings = [
        // a ref below refs/replace/ shows one commit in the place of another
        BString::from("core.useReplaceRefs=false"),
        // that file says without the commits which one comes before which: whoever wrote it can say what he wants
        BString::from("core.commitGraph=false"),
        BString::from("core.fsmonitor=false"),
        BString::from(format!("gitoxide.objects.allocLimit={largest_object}")),
    ];
    let options = gix::open::Options::isolated().open_path_as_is(true).with_enforced_trust(gix::sec::Trust::Full).config_overrides(settings);
    let mut repository = gix::open_opts(folder, options)?;
    // where the files are is said here and in no settings: a setting can say it in another way for each system
    repository.set_workdir(files.map(Path::to_path_buf))?;
    Ok(repository)
}

/// Runs a question on a thread of its own and waits for `time`. The question is told to stop, and one that does not is left behind: opening a pipe that
/// lies in the checkout as `.gitignore` never ends.
fn within<T: Send + 'static>(time: Duration, ask: impl FnOnce(&Arc<AtomicBool>) -> Result<T, NotKnown> + Send + 'static) -> Result<T, NotKnown> {
    if time.is_zero() {
        return Err(NotKnown::OutOfTime);
    }
    let stop = Arc::new(AtomicBool::new(false));
    let theirs = stop.clone();
    let (send, answer) = mpsc::sync_channel(1);
    std::thread::Builder::new()
        .name("foreign-folder".to_string())
        // drop: nobody waits any more
        .spawn(move || drop(send.send(ask(&theirs))))
        .map_err(failed)?;
    let ended = |why| match why {
        mpsc::RecvTimeoutError::Timeout => NotKnown::OutOfTime,
        mpsc::RecvTimeoutError::Disconnected => failed("the look ended without an answer"),
    };
    match answer.recv_timeout(time) {
        Ok(found) => found,
        Err(mpsc::RecvTimeoutError::Timeout) => {
            stop.store(true, Ordering::Release);
            answer.recv_timeout(GRACE).map_err(ended)?
        }
        Err(why) => Err(ended(why)),
    }
}

/// Whether something has this name. A link counts, wherever it leads.
fn is_there(at: &Path) -> Result<bool, NotKnown> {
    match fs::symlink_metadata(at) {
        Ok(_) => Ok(true),
        Err(why) if why.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(why) => Err(failed(format!("{}: {why}", at.display()))),
    }
}

/// The first folder below `top` that has a `.git`. No link is followed. The disk is asked for the name, so that `.GIT` counts where it is the same one.
fn repository_below(top: &Path, stop: &AtomicBool) -> Result<Option<PathBuf>, NotKnown> {
    let (mut open, mut seen) = (vec![top.to_path_buf()], 0);
    while let Some(folder) = open.pop() {
        seen += 1;
        if stop.load(Ordering::Acquire) {
            return Err(NotKnown::OutOfTime);
        }
        if seen > MOST_FOLDERS {
            return Err(failed(format!("the checkout has more than {MOST_FOLDERS} folders, which are too many for a look")));
        }
        let is_top = folder == top;
        if !is_top && is_there(&folder.join(".git"))? {
            return Ok(Some(folder));
        }
        let not_read = |why: io::Error| failed(format!("{}: {why}", folder.display()));
        for entry in fs::read_dir(&folder).map_err(not_read)? {
            let entry = entry.map_err(not_read)?;
            if entry.file_type().map_err(not_read)?.is_dir() && !(is_top && entry.file_name() == ".git") {
                open.push(entry.path());
            }
        }
    }
    Ok(None)
}

impl Repository {
    /// What changed in the checkout.
    pub fn changes(&self, limits: &Limits, new: New, renames: Renames) -> Result<Changes, NotKnown> {
        if self.place.top.is_none() {
            return Err(NotKnown::NoFiles);
        }
        let limits = *limits;
        self.ask(limits.time, Index::Taken, move |opened, stop| changes_of(&opened.repository, &limits, new, renames, stop))
    }

    /// A repository of its own in the checkout, or the folder with the repositories of submodules. git goes into one when a commit has it as a submodule.
    /// The index says that for this branch only: after `git switch other` git also reads the settings of a submodule that only `other` has. So the folders
    /// on the disk are looked at.
    pub fn another_inside(&self, limits: &Limits) -> Result<Option<PathBuf>, NotKnown> {
        let (top, submodules) = (self.place.top.clone(), self.place.common.join("modules"));
        within(limits.time, move |stop| {
            if is_there(&submodules)? {
                return Ok(Some(submodules));
            }
            top.map_or(Ok(None), |top| repository_below(&top, stop))
        })
    }

    /// The branches with the time of the last commit of each. One whose commit is not here has the time 0.
    pub fn tips(&self, limits: &Limits) -> Result<Vec<Tip>, NotKnown> {
        let branches: Vec<(String, String)> = self.branches().map(|(name, commit)| (name.to_string(), commit.to_string())).collect();
        self.ask(limits.time, Index::LeftOut, move |opened, stop| {
            let mut tips = Vec::with_capacity(branches.len());
            for (name, commit) in branches {
                if stop.load(Ordering::Acquire) {
                    return Err(NotKnown::OutOfTime);
                }
                let time = id_of(&commit)
                    .and_then(|id| opened.repository.find_object(id).map_err(failed))
                    .and_then(|object| object.try_into_commit().map_err(failed))
                    .and_then(|commit| commit.time().map_err(failed));
                tips.push(Tip { name, time: time.map_or(0, |time| time.seconds) });
            }
            Ok(tips)
        })
    }

    /// How far a commit is from another one.
    pub fn apart(&self, ours: &str, theirs: &str, limits: &Limits) -> Result<Apart, NotKnown> {
        let (ours, theirs, most) = (id_of(ours)?, id_of(theirs)?, limits.commits);
        self.ask(limits.time, Index::LeftOut, move |opened, stop| {
            let (ahead, is_cut) = count(&opened.repository, ours, theirs, most, stop)?;
            let (behind, is_cut_too) = count(&opened.repository, theirs, ours, most, stop)?;
            Ok(Apart { ahead, behind, capped: is_cut || is_cut_too })
        })
    }

    /// The paths that two commits have differently. `from`: `None` has no files.
    pub fn differing(&self, from: Option<&str>, to: &str, limits: &Limits) -> Result<BTreeSet<String>, NotKnown> {
        let (from, to) = (from.map(id_of).transpose()?, id_of(to)?);
        self.ask(limits.time, Index::LeftOut, move |opened, _| {
            let repository = &opened.repository;
            let tree = |id| repository.find_object(id).map_err(failed)?.peel_to_tree().map_err(failed);
            let (from, to) = (from.map(tree).transpose()?, tree(to)?);
            let found = repository.diff_tree_to_tree(from.as_ref(), &to, gix::diff::Options::default()).map_err(failed)?;
            Ok(found.iter().flat_map(|change| [change.location().to_string(), change.source_location().to_string()]).collect())
        })
    }

    fn ask<T: Send + 'static>(&self, time: Duration, index: Index, ask: impl FnOnce(&Opened, &Arc<AtomicBool>) -> Result<T, NotKnown> + Send + 'static) -> Result<T, NotKnown> {
        let repository = self.clone();
        within(time, move |stop| ask(&repository.opened(index)?, stop))
    }

    /// Writes the folder that gix takes for the repository, and opens it.
    fn opened(&self, index: Index) -> Result<Opened, NotKnown> {
        let format = self.settings.last("extensions", None, "objectformat");
        if format.is_some_and(|format| !format.eq_ignore_ascii_case("sha1")) || self.head.commit().is_some_and(|commit| commit.len() != 40) {
            return Err(NotKnown::Sha256);
        }
        let shared = &self.place.shared;
        let objects = shared.folder("objects")?;
        judge_objects(&objects, 0)?;
        let folder = OwnFolder::new("azlin-look-").map_err(failed)?;
        for name in ["objects", "objects/info", "info", "refs"] {
            fs::create_dir(folder.path().join(name)).map_err(failed)?;
        }
        let way = objects.path().to_str().filter(|way| !way.contains(['\n', '\r']) && !way.starts_with(['#', '"']));
        let way = way.ok_or_else(|| failed(format!("{}: git cannot be told a folder of this name", objects.path().display())))?;
        let person = self.of_the_person();
        let written = [
            ("objects/info/alternates", format!("{way}\n")),
            // the commit itself: the branch was read already
            ("HEAD", match &self.head {
                Head::Branch { commit, .. } | Head::Commit(commit) => format!("{commit}\n"),
                Head::Unborn(name) => format!("ref: refs/heads/{name}\n"),
            }),
            ("config", self.told(&person).written()),
        ];
        for (name, text) in written {
            folder.write(name, text).map_err(failed)?;
        }
        take(shared, "shallow", &folder, "shallow", LARGEST_LIST)?;
        if shared.is("info")? == Some(Is::Folder) {
            let info = shared.folder("info")?;
            take(&info, "exclude", &folder, "info/exclude", LARGEST_LIST)?;
            take(&info, "attributes", &folder, "info/attributes", LARGEST_LIST)?;
        }
        if index == Index::Taken {
            self.take_index(&folder)?;
        }
        let repository = open_ours(folder.path(), self.place.top.as_deref(), LARGEST_OBJECT).map_err(failed)?;
        Ok(Opened { repository, _folder: folder })
    }

    /// The settings of the person, as data. Those that cannot be read count as none: the look is about the repository.
    fn of_the_person(&self) -> Settings {
        let of = person::Of { folder: &self.place.folder, branch: self.head.branch(), settings: &self.settings };
        let person = Person::here();
        let mut settings = person.settings(&of).unwrap_or_default();
        // the way is written out, and a file that is not there is left out
        if let Some(file) = person.excludes(&settings) {
            settings.put("core", None, "excludesfile", &file.to_string_lossy());
        }
        settings
    }

    /// The settings that gix gets.
    fn told(&self, person: &Settings) -> Settings {
        let word = |settings: &Settings, name: &str| {
            let is_word = |value: &String| !value.is_empty() && value.len() <= 20 && value.bytes().all(|b| b.is_ascii_alphanumeric());
            settings.all("core", None, name).last().map(|one| one.value.clone().unwrap_or_else(|| "true".to_string())).filter(is_word)
        };
        let mut own = Settings::default();
        own.put("core", None, "repositoryformatversion", "0");
        own.put("core", None, "bare", if self.place.top.is_some() { "false" } else { "true" });
        for name in OF_THE_REPOSITORY {
            let theirs = || OF_THE_PERSON.contains(&name).then(|| word(person, name)).flatten();
            if let Some(value) = word(&self.settings, name).or_else(theirs) {
                own.put("core", None, name, &value);
            }
        }
        if let Some(file) = person.last("core", None, "excludesfile").filter(|file| Path::new(file).is_file()) {
            own.put("core", None, "excludesfile", file);
        }
        own
    }

    /// Copies the index, and the parts of one that lies in parts.
    fn take_index(&self, folder: &OwnFolder) -> Result<(), NotKnown> {
        let own = &self.place.own;
        take(own, "index", folder, "index", LARGEST_INDEX)?;
        let mut parts = 0;
        for name in own.names(MOST_PACKS)? {
            let Some(name) = name.to_str().filter(|name| name.starts_with("sharedindex.")) else { continue };
            parts += 1;
            if parts > MOST_INDEX_PARTS {
                return Err(Fault::TooMany { at: own.path().join("sharedindex.*"), most: MOST_INDEX_PARTS }.into());
            }
            take(own, name, folder, name, LARGEST_INDEX)?;
        }
        Ok(())
    }
}

/// Copies a file of the repository into our folder, with its time: a file of the checkout that is not older than the index is read again. One that is not there
/// is left out.
fn take(from: &Folder, name: &str, to: &OwnFolder, new: &str, most: u64) -> Result<(), NotKnown> {
    let mut file = match from.file(name) {
        Ok(file) => file,
        Err(Fault::Missing(_)) => return Ok(()),
        Err(why) => return Err(why.into()),
    };
    let meta = file.metadata().map_err(failed)?;
    if meta.len() > most {
        return Err(Fault::TooLarge { at: from.path().join(name), most }.into());
    }
    let mut copied = || -> io::Result<()> {
        let mut copy = fs::File::create(to.path().join(new))?;
        // no more than was asked for, also when it grows meanwhile
        io::copy(&mut io::Read::take(&mut file, most), &mut copy)?;
        copy.set_modified(meta.modified()?)
    };
    copied().map_err(failed)
}

/// Looks at the folder with the objects before gix does: no link in it, no pipe, and no way to another computer.
fn judge_objects(objects: &Folder, depth: usize) -> Result<(), NotKnown> {
    for name in objects.names(MOST_PACKS)? {
        let Some(name) = name.to_str() else { continue };
        match objects.is(name)? {
            Some(Is::Link) => return Err(Fault::Link(objects.path().join(name)).into()),
            Some(Is::Other) => return Err(Fault::OtherKind { at: objects.path().join(name), wanted: "folder" }.into()),
            Some(Is::File { .. } | Is::Folder) | None => {}
        }
    }
    if objects.is("pack")? == Some(Is::Folder) {
        let packs = objects.folder("pack")?;
        for name in packs.names(MOST_PACKS)? {
            let Some(name) = name.to_str() else { continue };
            match packs.is(name)? {
                Some(Is::Link) => return Err(Fault::Link(packs.path().join(name)).into()),
                Some(Is::Other) => return Err(Fault::OtherKind { at: packs.path().join(name), wanted: "file" }.into()),
                Some(Is::File { .. } | Is::Folder) | None => {}
            }
        }
    }
    if objects.is("info")? != Some(Is::Folder) {
        return Ok(());
    }
    // `git clone --shared` leaves the objects in the other repository and names it here
    let info = objects.folder("info")?;
    let elsewhere = || NotKnown::ObjectsElsewhere(info.path().join("alternates"));
    for line in info.text("alternates", LARGEST_LIST)?.unwrap_or_default().lines().filter(|line| !line.is_empty() && !line.starts_with('#')) {
        // git writes one with special signs in quotes, and what is in there would have to be judged too
        if line.starts_with('"') || is_on_another_computer(line, cfg!(windows)) {
            return Err(elsewhere());
        }
        if depth >= MOST_ALTERNATES {
            return Err(Fault::TooMany { at: info.path().join("alternates"), most: MOST_ALTERNATES }.into());
        }
        judge_objects(&Folder::open(&objects.path().join(line))?, depth + 1)?;
    }
    Ok(())
}

fn id_of(commit: &str) -> Result<gix::ObjectId, NotKnown> {
    gix::ObjectId::from_hex(commit.as_bytes()).map_err(failed)
}

/// The commits that `from` has and `without` lacks, at most `most`, and whether it stopped there.
fn count(repository: &gix::Repository, from: gix::ObjectId, without: gix::ObjectId, most: usize, stop: &AtomicBool) -> Result<(usize, bool), NotKnown> {
    if from == without {
        return Ok((0, false));
    }
    let mut count = 0;
    for commit in repository.rev_walk([from]).with_hidden([without]).all().map_err(failed)? {
        commit.map_err(failed)?;
        count += 1;
        if count >= most {
            return Ok((most, true));
        }
        if stop.load(Ordering::Acquire) {
            return Err(NotKnown::OutOfTime);
        }
    }
    Ok((count, false))
}

fn changes_of(repository: &gix::Repository, limits: &Limits, new: New, renames: Renames, stop: &Arc<AtomicBool>) -> Result<Changes, NotKnown> {
    let files = repository.index_or_empty().map_err(failed)?.entries().len();
    if files > limits.files {
        return Err(NotKnown::TooManyFiles(files));
    }
    let failed = |why: gix::Error| if stop.load(Ordering::Acquire) { NotKnown::OutOfTime } else { failed(why) };
    let items = repository
        .status(gix::progress::Discard)
        .map_err(failed)?
        .untracked_files(match new {
            New::LeftOut => gix::status::UntrackedFiles::None,
            New::ByFolder => gix::status::UntrackedFiles::Collapsed,
        })
        // gix would open each submodule with the settings that stand there
        .index_worktree_submodules(None)
        .index_worktree_rewrites(None)
        .tree_index_track_renames(match renames {
            Renames::Found => gix::status::tree_index::TrackRenames::Given(gix::diff::Rewrites::default()),
            Renames::AsTwo => gix::status::tree_index::TrackRenames::Disabled,
        })
        .should_interrupt_owned(stop.clone())
        .into_iter(Vec::<BString>::new())
        .map_err(failed)?;
    let mut changes = Changes::default();
    let mut known = BTreeSet::new();
    for item in items {
        let Some(change) = change_of(item.map_err(failed)?) else { continue };
        if change.how == How::New {
            changes.new += 1;
        } else {
            known.insert(change.path.clone());
        }
        if changes.list.len() < limits.listed {
            changes.list.push(change);
        } else {
            changes.more += 1;
        }
    }
    if stop.load(Ordering::Acquire) {
        return Err(NotKnown::OutOfTime);
    }
    changes.known = known.len();
    changes.list.sort_by(|a, b| ((a.how == How::New), &a.path, a.between).cmp(&((b.how == How::New), &b.path, b.between)));
    Ok(changes)
}

/// `None`: only the time of the file is another one, or git does not list it.
fn change_of(item: gix::status::Item) -> Option<Change> {
    use gix::{
        diff::index::ChangeRef,
        status::index_worktree::{iter::Summary, Item},
    };
    let mut path = item.location().to_string();
    let (between, how) = match item {
        gix::status::Item::TreeIndex(change) => (Between::CommitAndIndex, match change {
            ChangeRef::Addition { .. } => How::Added,
            ChangeRef::Deletion { .. } => How::Deleted,
            ChangeRef::Modification { .. } => How::Modified,
            ChangeRef::Rewrite { source_location, copy: true, .. } => How::Copied { from: source_location.to_string() },
            ChangeRef::Rewrite { source_location, copy: false, .. } => How::Renamed { from: source_location.to_string() },
        }),
        gix::status::Item::IndexWorktree(change) => {
            if matches!(&change, Item::DirectoryContents { entry, .. } if matches!(entry.disk_kind, Some(gix::dir::entry::Kind::Directory | gix::dir::entry::Kind::Repository))) {
                path.push('/');
            }
            let how = match (change.summary()?, &change) {
                (Summary::Removed, _) => How::Deleted,
                (Summary::Added, _) => How::New,
                (Summary::Modified, _) => How::Modified,
                (Summary::TypeChange, _) => How::OtherKind,
                (Summary::IntentToAdd, _) => How::Added,
                (Summary::Conflict, _) => How::Conflict,
                (Summary::Renamed, Item::Rewrite { source, .. }) => How::Renamed { from: source.rela_path().to_string() },
                (Summary::Copied, Item::Rewrite { source, .. }) => How::Copied { from: source.rela_path().to_string() },
                (Summary::Renamed | Summary::Copied, _) => How::Added,
            };
            (Between::IndexAndFiles, how)
        }
    };
    Some(Change { path, between, how })
}

#[cfg(test)]
#[path = "changes_test.rs"]
mod tests;
