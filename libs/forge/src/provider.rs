//! What the views ask a forge for, in the neutral model. One trait, one implementation per forge
//! ([`crate::github`], later [`crate::gitlab`]); the door underneath (token over HTTPS, the user's
//! own `gh`, a stand-in) is the [`crate::http::Session`] the provider owns, so a view does not
//! know which answered.
//!
//! Every list is ONE page: `page` counts from 1 and a page says whether another follows. A view
//! asks for the next page when the user scrolls; nothing here walks a list of ten thousand items
//! unasked. What is longer than its cap is cut with a [`crate::limits::Note`], never a crash.

use crate::error::ForgeError;
use crate::http::RateState;
use crate::limits::Notes;
use crate::transport::ApiReply;
use crate::model::{
    Check, Comment, Commit, Item, ItemKind, Job, RefEntry, Release, Repo, Review, Run, Thread,
    TreeEntry,
};

/// A repository on the provider's host: the namespace (`acme`, or `group/sub` on GitLab) and the
/// name.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct RepoPath {
    pub owner: String,
    pub name: String,
}

impl RepoPath {
    #[must_use]
    pub fn new(owner: &str, name: &str) -> Self {
        RepoPath {
            owner: owner.to_string(),
            name: name.to_string(),
        }
    }

    /// `owner/name`.
    #[must_use]
    pub fn full(&self) -> String {
        format!("{}/{}", self.owner, self.name)
    }
}

/// One page of a list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page<T> {
    pub items: Vec<T>,
    /// The host says another page follows.
    pub has_next: bool,
}

impl<T> Default for Page<T> {
    fn default() -> Self {
        Page {
            items: Vec::new(),
            has_next: false,
        }
    }
}

/// Which items a list shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StateFilter {
    #[default]
    Open,
    Closed,
    All,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SortBy {
    #[default]
    Updated,
    Created,
    Comments,
}

/// What an issue or change list is asked for.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ItemFilter {
    pub state: StateFilter,
    pub labels: Vec<String>,
    pub assignee: Option<String>,
    pub author: Option<String>,
    pub sort: SortBy,
    /// Oldest first (the default is newest first).
    pub ascending: bool,
}

/// A file of the repository: its bytes (cut at the cap) and where it came from.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FileContent {
    pub path: String,
    pub bytes: Vec<u8>,
    /// The size the forge reported; larger than `bytes.len()` when cut.
    pub size: u64,
    pub truncated: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FileStatus {
    #[default]
    Modified,
    Added,
    Removed,
    Renamed,
    Copied,
}

/// A file of a change.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ChangedFile {
    pub path: String,
    /// Where it was, for a rename.
    pub old_path: Option<String>,
    pub status: FileStatus,
    pub additions: u32,
    pub deletions: u32,
    /// The unified diff of the file; `None` for a binary or a file the host would not diff.
    pub patch: Option<String>,
}

/// One commit with the files it changed (picture 06).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CommitDetail {
    pub commit: Commit,
    pub files: Vec<ChangedFile>,
    /// The host lists a limited number of files (GitHub: 300); the commit changed more.
    pub files_cut: bool,
}

/// The most files of one commit the host lists in one answer (GitHub says 300).
pub const MAX_COMMIT_FILES: usize = 300;

/// The log of a job as text: the bytes read (cut at [`crate::limits::MAX_REPLY_BYTES`] and at the
/// provider's own log cap) and whether anything was left out.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct JobLog {
    pub text: String,
    pub truncated: bool,
}

/// Where a list of attached files looks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttachedTo {
    /// The issues and pull requests themselves.
    Items,
    /// Their comments.
    Comments,
}

/// Which text links an upload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UploadOn {
    /// An issue or pull request, or a comment on it.
    Item(u64),
    /// The notes of the release with this tag.
    Release(String),
}

/// A file that hangs on an item without being named in a text (Forgejo keeps such a list).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attached {
    /// The issue or pull request (they share one count where a host has such files).
    pub number: u64,
    pub name: String,
    pub size: Option<u64>,
    pub url: String,
}

/// A branch or tag name with the commit it points at.
pub type Refs = Vec<RefEntry>;

/// Reads of one forge. The first group is the Code tab, the second the Issues and Pull requests
/// tabs, the third the Actions tab.
pub trait Provider {
    /// The repository's own data (picture 01: About, counts, topics, licence).
    ///
    /// # Errors
    ///
    /// The door's or host's error.
    fn repo(&mut self, repo: &RepoPath) -> Result<Repo, ForgeError>;

    /// Branches (then tags), at most [`crate::limits::MAX_PAGES`] pages of each.
    ///
    /// # Errors
    ///
    /// As above.
    fn refs(&mut self, repo: &RepoPath) -> Result<Refs, ForgeError>;

    /// The entries of a folder at `rev` (a branch, tag or commit); `path` empty is the root.
    ///
    /// # Errors
    ///
    /// As above; a path that is a file or does not exist is [`ForgeError::NotFound`] or a parse
    /// error.
    fn tree(&mut self, repo: &RepoPath, rev: &str, path: &str) -> Result<Vec<TreeEntry>, ForgeError>;

    /// A file at `rev`, cut at [`crate::limits::MAX_REPLY_BYTES`].
    ///
    /// # Errors
    ///
    /// As above.
    fn file(&mut self, repo: &RepoPath, rev: &str, path: &str) -> Result<FileContent, ForgeError>;

    /// The language shares of the repository, biggest first, in bytes.
    ///
    /// # Errors
    ///
    /// As above.
    fn languages(&mut self, repo: &RepoPath) -> Result<Vec<(String, u64)>, ForgeError>;

    /// Releases, newest first.
    ///
    /// # Errors
    ///
    /// As above.
    fn releases(&mut self, repo: &RepoPath, page: u32) -> Result<Page<Release>, ForgeError>;

    /// Commits of `rev`, newest first; `path` limits them to a file or folder.
    ///
    /// # Errors
    ///
    /// As above.
    fn commits(
        &mut self,
        repo: &RepoPath,
        rev: &str,
        path: Option<&str>,
        page: u32,
    ) -> Result<Page<Commit>, ForgeError>;

    /// One commit with the files it changed and their diffs.
    ///
    /// # Errors
    ///
    /// As above; [`ForgeError::NotFound`] for a commit the host does not have.
    fn commit(&mut self, repo: &RepoPath, sha: &str) -> Result<CommitDetail, ForgeError>;

    /// The commits of a change, oldest first (as the host lists them).
    ///
    /// # Errors
    ///
    /// As above.
    fn change_commits(&mut self, repo: &RepoPath, number: u64, page: u32) -> Result<Page<Commit>, ForgeError>;

    /// How many commits `rev` has, when the host can say: GitHub has no count, so the number is
    /// the last page of a list with one commit per page. `None` when the host cannot say.
    ///
    /// # Errors
    ///
    /// As above.
    fn commit_count(&mut self, repo: &RepoPath, rev: &str) -> Result<Option<u64>, ForgeError>;

    /// Issues (`ItemKind::Issue`) or pull / merge requests (`ItemKind::Change`).
    ///
    /// # Errors
    ///
    /// As above.
    fn items(
        &mut self,
        repo: &RepoPath,
        kind: ItemKind,
        filter: &ItemFilter,
        page: u32,
    ) -> Result<Page<Item>, ForgeError>;

    /// One issue or change, with its change data for a change.
    ///
    /// # Errors
    ///
    /// As above.
    fn item(&mut self, repo: &RepoPath, kind: ItemKind, number: u64) -> Result<Item, ForgeError>;

    /// The conversation of an item, oldest first.
    ///
    /// # Errors
    ///
    /// As above.
    fn comments(
        &mut self,
        repo: &RepoPath,
        kind: ItemKind,
        number: u64,
        page: u32,
    ) -> Result<Page<Comment>, ForgeError>;

    /// The files of a change with their diffs.
    ///
    /// # Errors
    ///
    /// As above.
    fn change_files(
        &mut self,
        repo: &RepoPath,
        number: u64,
        page: u32,
    ) -> Result<Page<ChangedFile>, ForgeError>;

    /// The reviews of a change.
    ///
    /// # Errors
    ///
    /// As above.
    fn reviews(&mut self, repo: &RepoPath, number: u64) -> Result<Vec<Review>, ForgeError>;

    /// The code discussions of a change. Where the host's REST API does not say whether one is
    /// resolved, `resolved` is `None`.
    ///
    /// # Errors
    ///
    /// As above.
    fn threads(&mut self, repo: &RepoPath, number: u64) -> Result<Vec<Thread>, ForgeError>;

    /// The checks of a commit.
    ///
    /// # Errors
    ///
    /// As above.
    fn checks(&mut self, repo: &RepoPath, sha: &str) -> Result<Vec<Check>, ForgeError>;

    /// Workflow runs (GitHub) or pipelines (GitLab), newest first.
    ///
    /// # Errors
    ///
    /// As above.
    fn runs(
        &mut self,
        repo: &RepoPath,
        branch: Option<&str>,
        page: u32,
    ) -> Result<Page<Run>, ForgeError>;

    /// The jobs of a run with their steps.
    ///
    /// # Errors
    ///
    /// As above.
    fn run_jobs(&mut self, repo: &RepoPath, run_id: &str) -> Result<Vec<Job>, ForgeError>;

    /// The log of a job (GitHub: the host answers with a redirect to a signed address, which the
    /// door follows; the address carries no token of ours).
    ///
    /// # Errors
    ///
    /// As above; a log that has expired is [`ForgeError::NotFound`].
    fn job_log(&mut self, repo: &RepoPath, job_id: &str) -> Result<JobLog, ForgeError>;

    /// The files that hang on items or comments beside their texts. A host whose files are only
    /// links in the texts has none.
    ///
    /// # Errors
    ///
    /// As above.
    fn attached(&mut self, _repo: &RepoPath, _place: AttachedTo, _page: u32) -> Result<Page<Attached>, ForgeError> {
        Ok(Page::default())
    }

    /// How many entries a page of the lists has from now on. The views read small pages, a copy the
    /// largest the host gives.
    fn set_page_size(&mut self, _entries: u32) {}

    /// The numbers of the items with a comment that was written or edited at `since_ms` or later, on a
    /// host where an edit does not move the item's own `updated_at`, each with the time of the comment.
    /// The numbers are of issues and of pull requests, and one may come twice.
    ///
    /// # Errors
    ///
    /// As above.
    fn commented_since(&mut self, _repo: &RepoPath, _since_ms: i64, _page: u32) -> Result<Page<(u64, i64)>, ForgeError> {
        Ok(Page::default())
    }

    /// Bytes `from..=to` of the file at `url`, for a file the API itself hands out (a release file of
    /// GitHub, an upload of GitLab). `None`: the API does not know this address, and the file is
    /// read at the address itself.
    fn api_file(
        &mut self,
        _repo: &RepoPath,
        _url: &str,
        _from: u64,
        _to: u64,
    ) -> Option<Result<ApiReply, ForgeError>> {
        None
    }

    /// The address the upload `url` in a text of `on` is read at for a short time, where the host hides
    /// the uploads of a private repository from the token (GitHub). `None`: there is none.
    ///
    /// # Errors
    ///
    /// As above.
    fn signed_upload(&mut self, _repo: &RepoPath, _on: &UploadOn, _url: &str) -> Result<Option<String>, ForgeError> {
        Ok(None)
    }

    /// The address behind a release file's address, for a host that gives both (GitLab): the file is read
    /// there.
    fn file_home(&self, _url: &str) -> Option<String> {
        None
    }

    /// What the host names the version of the file at `url` by, for a release file of a page that
    /// was read: `sha256:<hex>` where the host knows the hash, else an id.
    fn file_version(&self, _url: &str) -> Option<String> {
        None
    }

    /// What was capped so far (long texts cut, pages cut).
    fn notes(&self) -> Notes;

    /// What the last answers said about the request limits (the source strip shows it).
    fn rate(&self) -> RateState;

    /// The writes of this host ([`crate::write::Writer`]); `None` for a provider that only reads
    /// (the copy in the repository's own refs).
    fn writer(&mut self) -> Option<&mut dyn crate::write::Writer> {
        None
    }

    /// The other actions ([`crate::extras::Extras`]); `None` where the provider has none.
    fn extras(&mut self) -> Option<&mut dyn crate::extras::Extras> {
        None
    }

    /// The SSH keys of the account ([`crate::ssh_keys::SshKeys`]); `None` where there are none.
    fn ssh_keys(&mut self) -> Option<&mut dyn crate::ssh_keys::SshKeys> {
        None
    }
}

/// The README of a folder listing: `README`, `README.md`, `readme.rst`, ... Markdown first, then
/// the other known forms, then a bare `README`.
#[must_use]
pub fn pick_readme(entries: &[TreeEntry]) -> Option<&TreeEntry> {
    use crate::model::TreeKind;
    let files = entries
        .iter()
        .filter(|e| matches!(e.kind, TreeKind::File | TreeKind::Symlink));
    let rank = |name: &str| -> Option<u8> {
        let lower = name.to_ascii_lowercase();
        match lower.as_str() {
            "readme.md" | "readme.markdown" => Some(0),
            "readme.rst" | "readme.txt" | "readme.adoc" | "readme.org" => Some(1),
            "readme" => Some(2),
            _ => lower.starts_with("readme.").then_some(3),
        }
    };
    files
        .filter_map(|e| {
            let name = e.path.rsplit('/').next().unwrap_or(&e.path);
            rank(name).map(|r| (r, e))
        })
        .min_by_key(|(r, _)| *r)
        .map(|(_, e)| e)
}

#[cfg(test)]
#[path = "provider_test.rs"]
mod provider_test;
