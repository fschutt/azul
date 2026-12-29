//! What azci asks about the files of a checkout: which ones there are, which ones changed, and whether a folder holds the files of a commit.
//!
//! The first two take the word of the index, as git does. Example: `git update-index --assume-unchanged x` in a checkout makes git say that `x` is as it
//! was. [`Repository::compared`] is for the questions where that is not good enough, and reads each file of the folder.
//!
//! A submodule is a repository with settings of its own. It is opened as one ([`Repository::at`]) and asked for its commit; its files are not looked at.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};

use gix::{
    bstr::{BStr, BString, ByteSlice},
    filter::plumbing::{
        driver::apply::Delay,
        pipeline::convert::{to_worktree, ToGitOutcome, ToWorktreeOutcome},
    },
    objs::Kind as ObjectKind,
    worktree::stack::state::attributes::Source,
};

use crate::{
    git::{Repository, Trouble},
    git_read::{broken, disk, At, Head, Loose, NotRead, Reader},
    git_wire::{Id, KIND},
};

/// The largest file whose lines are looked at when its bytes are other ones than those of the commit.
const LARGEST_TEXT: u64 = 256 << 20;

/// Which files of a checkout are asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Which {
    /// Those of the index.
    Tracked,
    /// Those that git does not know and that no `.gitignore` names.
    Loose,
    Both,
}

/// Whether a file that the commit does not have makes a folder another one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Others {
    Count,
    Overlook,
}

/// Whether the files of a folder are those of a commit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Compared {
    Same,
    /// The path of one that is another file, that is missing or that is too many.
    Other(String),
}

/// What a submodule is at, beside what the repository around it says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Module {
    /// At the same commit, or nobody has fetched it.
    AsSaid,
    Elsewhere,
}

/// Looks at the submodule in the folder `at`.
fn module_at(at: &Path, said: Id) -> Result<Module, Trouble> {
    let repository = match Repository::at(at) {
        Ok(repository) => repository,
        Err(Trouble::NoRepository(_)) => return Ok(Module::AsSaid),
        Err(why) => return Err(why),
    };
    // a folder without a repository of its own lies in the one around it
    let is_own = repository.top.as_ref().is_some_and(|top| fs::canonicalize(top).ok() == fs::canonicalize(at).ok());
    if !is_own {
        return Ok(Module::AsSaid);
    }
    Ok(match repository.reader()?.head()? {
        Head::Branch { commit, .. } | Head::Commit(commit) if commit != said => Module::Elsewhere,
        Head::Branch { .. } | Head::Commit(_) | Head::Unborn(_) => Module::AsSaid,
    })
}

impl Repository {
    /// The files below the folder that this was opened from, each with its way from there, in order. A repository in the checkout that git does not know
    /// is one entry with a slash at its end: `vendor/other/`.
    pub fn files(&self, which: Which) -> Result<Vec<String>, Trouble> {
        let below = self.below_top()?;
        let all = self.files_from_top(which)?;
        let below = below.to_str().ok_or_else(|| NotRead::NotUtf8(below.display().to_string()))?;
        if below.is_empty() {
            return Ok(all.into_iter().collect());
        }
        let below = format!("{}/", below.replace(std::path::MAIN_SEPARATOR, "/"));
        Ok(all.into_iter().filter_map(|path| path.strip_prefix(&below).map(str::to_string)).filter(|path| !path.is_empty()).collect())
    }

    /// All files of the checkout with their way from the top, whichever folder this was opened from.
    pub fn files_from_top(&self, which: Which) -> Result<BTreeSet<String>, Trouble> {
        let reader = self.reader()?;
        let mut all = BTreeSet::new();
        if which != Which::Loose {
            all.extend(reader.tracked()?.into_iter().map(|file| file.path));
        }
        if which != Which::Tracked {
            all.extend(reader.loose()?.into_iter().map(|one| match one {
                Loose::File(path) => path,
                Loose::Repository(path) => format!("{path}/"),
            }));
        }
        Ok(all)
    }

    /// The files that are other ones than those of the index, with their paths from the top. A submodule is one of them when it is at another commit.
    pub fn changed(&self) -> Result<BTreeSet<String>, Trouble> {
        let reader = self.reader()?;
        let top = self.top.as_deref().ok_or(NotRead::NoFiles)?;
        let mut names = reader.changed()?;
        for file in reader.tracked()? {
            if let At::Module(id) = file.at {
                if module_at(&top.join(&file.path), id)? == Module::Elsewhere {
                    names.insert(file.path);
                }
            }
        }
        Ok(names)
    }

    /// Whether `folder` holds the files of the commit. Each one is read, and neither an index nor the time of a file counts. A file whose lines end as
    /// `.gitattributes` or the settings of the repository say is the same one. A submodule has no files there where others count; else it is at the commit
    /// that is said.
    pub fn compared(&self, folder: &Path, commit: Id, others: Others) -> Result<Compared, Trouble> {
        let folder = &fs::canonicalize(folder).map_err(disk(folder))?;
        let reader = self.reader_of(Some(folder.as_path()))?;
        let files = reader.files_of(commit)?;
        let rules = Rules { starts: cfg!(unix) && self.settings.is_on("core", None, "filemode") != Some(false), links: cfg!(unix) && self.settings.is_on("core", None, "symlinks") != Some(false) };
        let mut looking = Looking::at(&reader, folder, commit, rules);
        for (path, at) in &files {
            let is_same = match (at, looking.folders.at(path)?) {
                (At::Module(_), Lies::Nowhere) => true,
                (At::Module(id), Lies::At(place, meta)) if meta.is_dir() => match others {
                    Others::Count => fs::read_dir(&place).map_err(disk(&place))?.next().is_none(),
                    Others::Overlook => module_at(&place, *id)? == Module::AsSaid,
                },
                (_, lies) => looking.is_same(path, *at, lies)?,
            };
            if !is_same {
                return Ok(Compared::Other(path.to_str_lossy().into_owned()));
            }
        }
        match others {
            Others::Overlook => Ok(Compared::Same),
            Others::Count => Ok(one_too_many(folder, &files)?.map_or(Compared::Same, Compared::Other)),
        }
    }
}

/// What the settings of a repository say about the disk that it lies on.
pub(crate) struct Rules {
    /// A file is marked when it can be started.
    pub(crate) starts: bool,
    /// A link is a link. Else it is a file with the way as its text.
    pub(crate) links: bool,
}

/// A folder that is compared with a commit, file by file.
pub(crate) struct Looking<'a> {
    reader: &'a Reader,
    commit: Id,
    rules: Rules,
    pub(crate) folders: Folders<'a>,
    /// Read when the first file has other bytes than the commit.
    lines: Option<Lines<'a>>,
}

impl<'a> Looking<'a> {
    pub(crate) fn at(reader: &'a Reader, folder: &'a Path, commit: Id, rules: Rules) -> Looking<'a> {
        Looking { reader, commit, rules, folders: Folders { top: folder, known: HashMap::new() }, lines: None }
    }

    /// Whether the file or the link that lies there is the one of the commit. A submodule is never one.
    pub(crate) fn is_same(&mut self, path: &BString, at: At, lies: Lies) -> Result<bool, NotRead> {
        let Lies::At(place, meta) = lies else { return Ok(false) };
        Ok(match at {
            At::Link(id) if meta.is_symlink() => {
                let to = fs::read_link(&place).map_err(disk(&place))?;
                let to = gix::path::to_unix_separators_on_windows(gix::path::into_bstr(to).map_err(broken("a link"))?);
                id_of(&to)? == id
            }
            At::Link(id) if meta.is_file() && !self.rules.links => read(&place, meta.len())? == id,
            At::File(id) | At::Program(id) if meta.is_file() && (!self.rules.starts || is_program(&meta) == matches!(at, At::Program(_))) => {
                read(&place, meta.len())? == id || {
                    let lines = match self.lines.take() {
                        Some(lines) => lines,
                        None => Lines::of(self.reader, self.commit, Source::WorktreeThenIdMapping)?,
                    };
                    self.lines.insert(lines).make_it(path.as_ref(), &place, meta.len(), id)?
                }
            }
            At::Module(_) | At::Link(_) | At::File(_) | At::Program(_) => false,
            At::Other(mode) => return Err(NotRead::Broken { what: path.to_string(), why: format!("it is no file, no folder and no link (mode {mode:o})") }),
            // a path that is absent is in no list, and a folder is a part of others
            At::Absent | At::Folder(_) => false,
        })
    }
}

#[cfg(unix)]
pub(crate) fn is_program(meta: &fs::Metadata) -> bool {
    // git looks at the right of the owner
    std::os::unix::fs::PermissionsExt::mode(&meta.permissions()) & 0o100 != 0
}

#[cfg(not(unix))]
pub(crate) fn is_program(_meta: &fs::Metadata) -> bool {
    false
}

/// Where a path of a commit lies on the disk.
pub(crate) enum Lies {
    Nowhere,
    /// A folder on the way is a link: what lies there is not in this checkout.
    BehindALink,
    At(PathBuf, fs::Metadata),
}

/// The folders of a checkout that were looked at.
pub(crate) struct Folders<'a> {
    top: &'a Path,
    known: HashMap<BString, Is>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Is {
    Folder,
    Link,
    Missing,
}

/// What lies at a path, without following a link; `None`: there is no such thing.
fn looked_at(at: &Path) -> Result<Option<fs::Metadata>, NotRead> {
    match fs::symlink_metadata(at) {
        Ok(meta) => Ok(Some(meta)),
        Err(e) if matches!(e.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory) => Ok(None),
        Err(e) => Err(disk(at)(e)),
    }
}

fn on_disk(top: &Path, path: &BStr) -> Result<PathBuf, NotRead> {
    gix::path::from_bstr(path).map(|path| top.join(path)).map_err(|_| NotRead::NotUtf8(path.to_str_lossy().into_owned()))
}

impl Folders<'_> {
    pub(crate) fn at(&mut self, path: &BString) -> Result<Lies, NotRead> {
        for (end, _) in path.iter().enumerate().filter(|(_, sign)| **sign == b'/') {
            let above = path[..end].as_bstr();
            let is = match self.known.get(above) {
                Some(is) => *is,
                None => {
                    let is = match looked_at(&on_disk(self.top, above)?)? {
                        Some(meta) if meta.is_dir() => Is::Folder,
                        // a file in the place of a folder
                        Some(meta) if !meta.is_symlink() => Is::Missing,
                        Some(_) => Is::Link,
                        None => Is::Missing,
                    };
                    self.known.insert(above.to_owned(), is);
                    is
                }
            };
            match is {
                Is::Folder => {}
                Is::Link => return Ok(Lies::BehindALink),
                Is::Missing => return Ok(Lies::Nowhere),
            }
        }
        let place = on_disk(self.top, path.as_ref())?;
        Ok(looked_at(&place)?.map_or(Lies::Nowhere, |meta| Lies::At(place, meta)))
    }
}

/// The name that git gives to a file of this content.
fn id_of(content: &[u8]) -> Result<Id, NotRead> {
    gix::objs::compute_hash(KIND, ObjectKind::Blob, content).map(Id::of).map_err(broken("a file"))
}

/// Opens a file that was one a moment ago. A pipe that took its place is an error and keeps nobody waiting.
fn opened(at: &Path) -> Result<fs::File, NotRead> {
    let mut how = fs::OpenOptions::new();
    how.read(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::custom_flags(&mut how, libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY);
    let file = how.open(at).map_err(disk(at))?;
    if file.metadata().map_err(disk(at))?.is_file() { Ok(file) } else { Err(NotRead::Disk { at: at.to_path_buf(), why: "it is not a file any more".to_string() }) }
}

/// The name that git gives to the file at `at` as it lies there, with `size` bytes. One that grows or shrinks meanwhile is an error.
fn read(at: &Path, size: u64) -> Result<Id, NotRead> {
    let mut file = opened(at)?;
    gix::objs::compute_stream_hash(KIND, ObjectKind::Blob, &mut file, size, &mut gix::progress::Discard, &AtomicBool::new(false))
        .map(Id::of)
        .map_err(|e| NotRead::Disk { at: at.to_path_buf(), why: e.to_string() })
}

/// What `.gitattributes` and the settings say about the lines of files.
pub(crate) struct Lines<'a> {
    pipeline: gix::filter::Pipeline<'a>,
    index: gix::index::File,
}

impl<'a> Lines<'a> {
    /// `from`: whether the `.gitattributes` of the folder count, or those of the commit alone.
    pub(crate) fn of(reader: &'a Reader, commit: Id, from: Source) -> Result<Lines<'a>, NotRead> {
        let what = "the attributes of the files";
        let index = reader.repository.index_from_tree(reader.folder_of(commit)?.raw()).map_err(broken("the files of the commit"))?;
        let stack = reader.repository.attributes_only(&index, from).map_err(broken(what))?.detach();
        Ok(Lines { pipeline: gix::filter::Pipeline::new(&reader.repository, stack).map_err(broken(what))?, index })
    }

    /// The bytes that a file of the commit has on this disk.
    pub(crate) fn on_disk(&mut self, path: &str, content: Vec<u8>) -> Result<Vec<u8>, String> {
        if content.len() as u64 > LARGEST_TEXT {
            return Ok(content);
        }
        let options = to_worktree::Options { can_delay: Delay::Forbid, unknown_encoding: to_worktree::UnknownEncoding::Ignore };
        let made = match self.pipeline.convert_to_worktree(&content, path.into(), options).map_err(|e| e.to_string())? {
            ToWorktreeOutcome::Buffer(made) => Some(made.to_vec()),
            // the settings here name no program
            ToWorktreeOutcome::Unchanged(_) | ToWorktreeOutcome::Process(_) => None,
        };
        Ok(made.unwrap_or(content))
    }

    /// Whether git would make `id` of the file at `place`.
    fn make_it(&mut self, path: &BStr, place: &Path, size: u64, id: Id) -> Result<bool, NotRead> {
        if size > LARGEST_TEXT {
            return Ok(false);
        }
        let way = gix::path::from_bstr(path).map_err(|_| NotRead::NotUtf8(path.to_str_lossy().into_owned()))?;
        let made = self.pipeline.convert_to_git(opened(place)?.take(size), &way, &self.index).map_err(|e| NotRead::Disk { at: place.to_path_buf(), why: e.to_string() })?;
        match made {
            ToGitOutcome::Buffer(content) => Ok(id_of(content)? == id),
            ToGitOutcome::Unchanged(_) => Ok(false),
            // the settings here name no program
            ToGitOutcome::Process(_) => Ok(false),
        }
    }
}

/// A name as a disk of a Mac or of Windows compares it.
fn folded(path: &BStr) -> String {
    gix::utils::str::precompose(path.to_str_lossy()).to_lowercase()
}

/// Whether two names lead to one file.
#[cfg(unix)]
fn is_one_file(a: &Path, b: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    let of = |at: &Path| fs::symlink_metadata(at).ok().map(|meta| (meta.dev(), meta.ino()));
    of(a).is_some_and(|one| of(b) == Some(one))
}

#[cfg(not(unix))]
fn is_one_file(_a: &Path, _b: &Path) -> bool {
    true
}

/// A file in the folder that the commit does not have. The `.git` at the top is no file of the checkout; one in a folder below counts, and so does each file
/// in it. An empty folder is not one: git keeps none.
fn one_too_many(top: &Path, files: &BTreeMap<BString, At>) -> Result<Option<String>, NotRead> {
    // the commit says `Readme` and the disk `README`: some disks take one for the other
    let mut by_fold: Option<HashMap<String, &BString>> = None;
    let mut open = vec![(top.to_path_buf(), BString::default())];
    while let Some((folder, above)) = open.pop() {
        for entry in fs::read_dir(&folder).map_err(disk(&folder))? {
            let entry = entry.map_err(disk(&folder))?;
            let name = entry.file_name();
            if above.is_empty() && name == ".git" {
                continue;
            }
            let mut path = above.clone();
            path.extend_from_slice(&gix::path::os_str_into_bstr(&name).map_err(|_| NotRead::NotUtf8(name.to_string_lossy().into_owned()))?);
            let is_folder = entry.file_type().map_err(disk(&entry.path()))?.is_dir();
            if files.contains_key(&path) {
                continue;
            }
            if is_folder {
                path.push(b'/');
                open.push((entry.path(), path));
                continue;
            }
            let by_fold = by_fold.get_or_insert_with(|| files.keys().map(|path| (folded(path.as_ref()), path)).collect());
            let is_known = match by_fold.get(&folded(path.as_ref())) {
                Some(known) => is_one_file(&on_disk(top, known.as_bstr())?, &entry.path()),
                None => false,
            };
            if !is_known {
                return Ok(Some(path.to_str_lossy().into_owned()));
            }
        }
    }
    Ok(None)
}

#[cfg(test)]
#[path = "git_checkout_test.rs"]
mod tests;
