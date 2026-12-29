//! The repositories that azci makes: the one that a job finds beside its files, the one that a commit is fetched into, the one that a folder without git gets.
//!
//! Each of them begins empty, with no hook, no template and no setting but those that are written here. What comes in is named: a commit with its files,
//! or with the commits before it too. Example: a job with `fetch-depth: 1` gets the one commit of the run, and `git log` in the job shows that one.
//!
//! The functions here write by plain paths, so they are for a folder that nobody else can write to yet: before the job begins.

use std::{
    fs,
    io::BufWriter,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use gix::bstr::BString;
use gix_pack::data::output::{self, bytes::FromEntriesIter, count::PackLocation, entry};

use crate::{
    git::{Format, Trouble},
    git_checkout::{is_program, Lies, Looking, Rules},
    git_config::Settings,
    git_read::{disk, At, Head, Named, NotRead, Reader},
    git_wire::{self, Depth, Id, KIND},
};

/// How long a repository may take to be filled.
const LONGEST: Duration = Duration::from_secs(900);

/// Whose files a repository is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Made {
    /// For the files of the folder: it is the `.git` in it.
    ForFiles,
    /// The folder itself is the repository.
    Bare,
}

/// What is known of the files beside a repository when its index is written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Files {
    /// azci has just written or compared each one.
    AreOfTheCommit,
    /// Each one is read.
    AreUnknown,
}

/// A repository that was made here.
#[derive(Clone, Debug)]
pub struct New(PathBuf);

fn failed(at: &Path) -> impl Fn(std::io::Error) -> Trouble + '_ {
    move |e| Trouble::Broken { at: at.to_path_buf(), why: e.to_string() }
}

/// Makes an empty repository in `folder`, which has none, on the branch `main`.
pub fn init(folder: &Path, made: Made, format: Format) -> Result<New, Trouble> {
    let own = match made {
        Made::ForFiles => folder.join(".git"),
        Made::Bare => folder.to_path_buf(),
    };
    if made == Made::ForFiles {
        // one that is there is somebody else's
        fs::create_dir(&own).map_err(failed(&own))?;
    }
    for name in ["objects/info", "objects/pack", "refs/heads", "refs/tags", "info"] {
        let place = own.join(name);
        fs::create_dir_all(&place).map_err(failed(&place))?;
    }
    let new = New(own);
    let mut settings = Settings::default();
    settings.put("core", None, "repositoryformatversion", if format == Format::Sha256 { "1" } else { "0" });
    settings.put("core", None, "bare", if made == Made::Bare { "true" } else { "false" });
    settings.put("core", None, "filemode", if cfg!(unix) { "true" } else { "false" });
    settings.put("core", None, "logallrefupdates", if made == Made::Bare { "false" } else { "true" });
    if cfg!(windows) {
        settings.put("core", None, "symlinks", "false");
    }
    if cfg!(target_os = "macos") {
        settings.put("core", None, "precomposeunicode", "true");
    }
    if format == Format::Sha256 {
        settings.put("extensions", None, "objectformat", "sha256");
    }
    new.write("config", settings.written())?;
    // this disk takes `CONFIG` for the same file
    if fs::symlink_metadata(new.0.join("CONFIG")).is_ok() {
        settings.put("core", None, "ignorecase", "true");
        new.write("config", settings.written())?;
    }
    new.on_branch("refs/heads/main")?;
    Ok(new)
}

impl New {
    /// The folder with its objects and its refs.
    pub fn folder(&self) -> &Path {
        &self.0
    }

    fn write(&self, name: &str, text: impl AsRef<[u8]>) -> Result<(), Trouble> {
        let file = self.0.join(name);
        fs::write(&file, text).map_err(failed(&file))
    }

    /// Adds settings behind those that are there.
    pub fn set(&self, more: &Settings) -> Result<(), Trouble> {
        let file = self.0.join("config");
        let there = fs::read_to_string(&file).map_err(failed(&file))?;
        self.write("config", there + &more.written())
    }

    /// The files that `git add` and `git status` leave out: lines as in a `.gitignore`.
    pub fn leave_out(&self, lines: &str) -> Result<(), Trouble> {
        self.write("info/exclude", lines)
    }

    /// Puts it on a branch, which need not have a commit yet: `refs/heads/main`.
    pub fn on_branch(&self, full: &str) -> Result<(), Trouble> {
        self.write("HEAD", format!("ref: {}\n", whole(full)?))
    }

    /// Puts it on a commit and on no branch.
    pub fn on_commit(&self, id: Id) -> Result<(), Trouble> {
        self.write("HEAD", format!("{id}\n"))
    }

    /// Lets a ref lead to an object: `refs/tags/v1`.
    pub fn point(&self, full: &str, id: Id) -> Result<(), Trouble> {
        let full = whole(full)?;
        let file = self.0.join(full);
        let above = file.parent().unwrap_or(&self.0);
        fs::create_dir_all(above).map_err(failed(above))?;
        self.write(full, format!("{id}\n"))
    }

    /// Takes over the objects `wants` of another repository with all that belongs to them: a commit with its files, with [`Depth::Whole`] also the commits
    /// before it. Where that one has them in a pack already they are copied as they are.
    pub fn take(&self, from: &Reader, wants: &[Id], depth: Depth) -> Result<(), Trouble> {
        let until = Instant::now() + LONGEST;
        let limits = git_wire::Limits { time: LONGEST, ..Default::default() };
        let wrong = |why: String| Trouble::Broken { at: self.0.clone(), why };
        let mut commits = Vec::new();
        for want in wants {
            // a tag can be on a file, which has no past
            if let Named::Commit(commit) = from.commit_at(*want)? {
                commits.push(commit);
            }
        }
        let (commits, cut) = match depth {
            Depth::Whole => {
                let past = from.past(&commits)?;
                (past.commits, past.cut)
            }
            Depth::One => {
                let mut cut = Vec::new();
                for commit in &commits {
                    if from.has_past(*commit)? {
                        cut.push(*commit);
                    }
                }
                (commits, cut)
            }
        };
        let ids = from.parts(&[wants, &commits].concat())?;
        let incoming = git_wire::Incoming::below(&self.0.join("objects")).map_err(|e| wrong(e.to_string()))?;
        let pack = incoming.0.join("taken");
        packed(from, ids, &pack, until).map_err(|e| wrong(format!("the objects of the commit: {e}")))?;
        let made = git_wire::indexed(&pack, &incoming.0, &limits, until).map_err(|e| wrong(e.to_string()))?;
        // the end of the history first: a reader that sees the new commits has to know where they end
        git_wire::shallow_with(&self.0, &cut, &[]).map_err(|e| wrong(e.to_string()))?;
        git_wire::placed(&made, &self.0, git_wire::Files::All).map_err(|e| wrong(e.to_string()))
    }

    /// Lets it read the objects of the clone whose repository is `common`, so that a commit costs no copy. Its history ends where the one of the clone ends.
    pub fn lean_on(&self, common: &Path) -> Result<(), Trouble> {
        let objects = common.join("objects");
        let text = objects.to_str().filter(|text| !text.contains(['\n', '\r']) && !text.starts_with(['#', '"']));
        let text = text.ok_or_else(|| Trouble::Broken { at: objects.clone(), why: "git cannot be told a folder of this name".to_string() })?;
        self.write("objects/info/alternates", format!("{text}\n"))?;
        let cut = common.join("shallow");
        match fs::read(&cut) {
            Ok(cut) => self.write("shallow", cut),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(failed(&cut)(e)),
        }
    }

    /// The same repository, open for questions, with its files in `files`.
    pub fn reader(&self, files: Option<&Path>) -> Result<Reader, Trouble> {
        Ok(Reader::of(&self.0, files)?)
    }

    /// Writes the index: the files of the commit, and for each file in `files` that is the same one its size and its time, so that git needs not read it
    /// again. One that is another file, or that is missing, is a change for git, as in a checkout. An empty folder is made for each submodule.
    pub fn list(&self, files: &Path, commit: Id, are: Files) -> Result<(), Trouble> {
        let reader = self.reader(Some(files))?;
        let folder = reader.folder_of(commit)?;
        let mut index = reader.repository.index_from_tree(folder.raw()).map_err(|e| Trouble::Broken { at: self.0.clone(), why: format!("the files of the commit: {e}") })?;
        // what a file may do is not compared: in a WASM job each one has the same rights
        let mut looking = Looking::at(&reader, files, commit, Rules { starts: false, links: cfg!(unix) });
        for (entry, path) in index.entries_mut_with_paths() {
            let path: BString = path.to_owned();
            let at = At::of(u16::try_from(entry.mode.bits()).unwrap_or(0), Id::of(entry.id));
            let lies = looking.folders.at(&path)?;
            let place = match (&lies, at) {
                (Lies::At(place, _), At::File(_) | At::Program(_) | At::Link(_)) => place.clone(),
                (Lies::Nowhere, At::Module(_)) => {
                    let place = gix::path::from_bstr(&path).map_err(|_| NotRead::NotUtf8(path.to_string()))?;
                    let place = files.join(place);
                    fs::create_dir_all(&place).map_err(disk(&place))?;
                    continue;
                }
                _ => continue,
            };
            // the time before the content: a file that is written meanwhile has a later one
            let meta = gix::index::fs::Metadata::from_path_no_follow(&place).map_err(disk(&place))?;
            if are == Files::AreOfTheCommit || looking.is_same(&path, at, lies)? {
                if let Ok(stat) = gix::index::entry::Stat::from_fs(&meta) {
                    entry.stat = stat;
                }
            }
        }
        self.write_index(&index)
    }

    /// Writes an index that names each file of the folder `files` and says of none what is in it, as `git add --intent-to-add --force .` does: git knows the
    /// files, and none of their content is copied into the repository.
    pub fn name_all(&self, files: &Path) -> Result<(), Trouble> {
        let mut state = gix::index::State::new(KIND);
        let nothing = gix::ObjectId::empty_blob(KIND);
        let flags = gix::index::entry::Flags::INTENT_TO_ADD | gix::index::entry::Flags::EXTENDED;
        let mut open = vec![PathBuf::new()];
        while let Some(folder) = open.pop() {
            let place = files.join(&folder);
            for entry in fs::read_dir(&place).map_err(failed(&place))? {
                let entry = entry.map_err(failed(&place))?;
                let path = folder.join(entry.file_name());
                if path == Path::new(".git") {
                    continue;
                }
                let kind = entry.file_type().map_err(failed(&place))?;
                if kind.is_dir() {
                    open.push(path);
                    continue;
                }
                let mode = if kind.is_symlink() {
                    gix::index::entry::Mode::SYMLINK
                } else if entry.metadata().is_ok_and(|meta| is_program(&meta)) {
                    gix::index::entry::Mode::FILE_EXECUTABLE
                } else {
                    gix::index::entry::Mode::FILE
                };
                let name = gix::path::to_unix_separators_on_windows(gix::path::into_bstr(path.as_path()).map_err(|_| NotRead::NotUtf8(path.display().to_string()))?);
                state.dangerously_push_entry(gix::index::entry::Stat::default(), nothing, flags, mode, name.as_ref());
            }
        }
        state.sort_entries();
        self.write_index(&gix::index::File::from_state(state, self.0.join("index")))
    }

    fn write_index(&self, index: &gix::index::File) -> Result<(), Trouble> {
        // without the parts that let git read it with more threads: those end in a WASM job with a trap
        let options = gix::index::write::Options { extensions: gix::index::write::Extensions::None, skip_hash: false };
        let mut bytes = Vec::new();
        index.write_to(&mut bytes, options).map_err(|e| Trouble::Broken { at: self.0.join("index"), why: e.to_string() })?;
        self.write("index", bytes)
    }

    /// Where another repository is, for this one: on its branch when it is on one.
    pub fn stand_as(&self, head: &Head) -> Result<(), Trouble> {
        match head {
            Head::Branch { name, commit } => self.point(name, *commit).and_then(|()| self.on_branch(name)),
            Head::Commit(commit) => self.on_commit(*commit),
            Head::Unborn(name) => self.on_branch(name),
        }
    }
}

/// The name of a ref that can be a file below `refs`: no `..` in it, no `.lock` at its end.
fn whole(full: &str) -> Result<&str, Trouble> {
    let is_fine = full.starts_with("refs/") && gix::validate::reference::name(full.into()).is_ok() && !full.contains(['\\', ':']);
    if is_fine { Ok(full) } else { Err(Trouble::NoCommit { name: git_wire::plain_text(full.as_bytes(), 200), why: "it is no name for a ref".to_string() }) }
}

/// Writes these objects of `from` into the pack `to`.
fn packed(from: &Reader, ids: Vec<Id>, to: &Path, until: Instant) -> Result<(), String> {
    let count = u32::try_from(ids.len()).map_err(|_| "too many objects for one pack".to_string())?;
    let counts: Vec<output::Count> = ids.into_iter().map(|id| output::Count { id: id.raw().to_owned(), entry_pack_location: PackLocation::NotLookedUp }).collect();
    let text = |e: gix::Error| e.to_string();
    let mut objects = from.objects.shared().map_err(|e| e.to_string())?;
    // `git gc` in the clone may take a pack away while it is read here
    objects.prevent_pack_unload();
    let options = entry::iter_from_counts::Options { thread_limit: Some(1), chunk_size: 100, ..Default::default() };
    let version = options.version;
    let entries = entry::iter_from_counts(counts, objects, Box::new(gix::progress::Discard), options).map_err(text)?;
    let mut next = 0;
    let in_order = entries.map(move |chunk| -> Result<Vec<output::Entry>, gix::Error> {
        let (number, entries) = chunk?;
        // the place of an object in the pack is counted: one part before another would give a pack that is wrong
        if number != next {
            return Err(gix::error::message!("part {number} of the pack came before part {next}").into());
        }
        next += 1;
        Ok(entries)
    });
    let file = fs::File::create_new(to).map_err(|e| e.to_string())?;
    let mut written = FromEntriesIter::new(in_order, BufWriter::new(file), count, version, KIND);
    for part in &mut written {
        part.map_err(text)?;
        if Instant::now() > until {
            return Err(format!("not done in {} s", LONGEST.as_secs()));
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "git_made_test.rs"]
mod tests;
