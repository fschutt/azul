//! The rest of what the websites offer: the inbox of notifications, search, the files a run
//! left behind, what protects a branch (view only), releases, the installations of a GitHub App.
//! One trait, [`Extras`], implemented for GitHub ([`crate::github_extras`]) and GitLab
//! ([`crate::gitlab_extras`]). The capability flags ([`crate::caps`]) say which of these a host
//! has; a call a host cannot answer is a typed refusal, never an empty made-up answer.
//!
//! The rules of [`crate::write`] hold here too: what a person typed (a query, a release's text) is
//! refused with a sentence when it is too long, never cut; ids and names that go in a path are
//! checked; a write is sent once.

use serde_json::Value;

use crate::error::ForgeError;
use crate::http::{json, Session};
use crate::model::{ItemState, Release};
use crate::provider::{Page, RepoPath};
use crate::transport::ApiRequest;
use crate::write::{check_ref, check_sha, check_text, MAX_WRITE_BODY, MAX_WRITE_TITLE};

/// What a notification is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubjectKind {
    Issue,
    Change,
    Release,
    Commit,
    /// A discussion, a check suite, anything else the host files in the inbox.
    Other,
}

/// One line of the inbox.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notification {
    /// The host's id (a string on GitHub, a number on GitLab).
    pub id: String,
    /// `owner/name`, or the project path.
    pub repo: String,
    pub title: String,
    pub kind: SubjectKind,
    /// The issue or change number, when the subject has one.
    pub number: Option<u64>,
    /// Why it is here: `mentioned`, `review_requested`, `assigned`, ...
    pub reason: String,
    pub unread: bool,
    /// UTC milliseconds.
    pub updated_at: i64,
    /// The page of the subject on the website.
    pub url: String,
}

/// What a search looks through.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchScope {
    Issues,
    Changes,
    Code,
}

/// One hit of a search.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchHit {
    pub scope: SearchScope,
    /// `owner/name`, or empty when the host did not say.
    pub repo: String,
    pub title: String,
    pub number: Option<u64>,
    pub state: Option<ItemState>,
    /// The file (code hits).
    pub path: Option<String>,
    /// The first line of text that matched (code hits), when the host sent it.
    pub snippet: Option<String>,
    pub url: String,
}

/// A page of hits.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SearchPage {
    pub hits: Vec<SearchHit>,
    /// How many the host says there are.
    pub total: Option<u64>,
    pub has_next: bool,
    /// The host stops listing here (GitHub: the first 1,000 results of a search).
    pub host_limit_reached: bool,
}

/// The most of a search the host will list (GitHub).
pub const SEARCH_RESULT_CAP: u64 = 1000;
/// The longest query: GitHub's own limit is 256 characters.
pub const MAX_QUERY: usize = 256;
/// Entries of an inbox or a search page.
pub const PER_PAGE: u32 = 30;

/// A file a run left behind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Artifact {
    pub id: String,
    pub name: String,
    pub size: u64,
    pub expired: bool,
    /// UTC milliseconds.
    pub created_at: Option<i64>,
    pub expires_at: Option<i64>,
    /// The API path of the download, relative to the API root. Reading it takes the account's
    /// token; this layer does not download.
    /// Relative to the API root. The host may send it on to its storage: ask for it with
    /// [`ApiRequest::download`], a plain call stays on the server.
    pub download_path: String,
}

/// One rule that protects a branch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProtectionRule {
    /// Changes need `count` approvals (`None`: the host says reviews are needed, not how many).
    RequiresReviews { count: Option<u32> },
    RequiresChecks { names: Vec<String> },
    CodeOwnerReview,
    BlocksForcePush,
    BlocksDeletion,
    LinearHistory,
    SignedCommits,
    /// Only some people may push.
    PushRestricted,
    /// Only some people may merge.
    MergeRestricted,
    /// A rule this layer has no name for; the host's own word.
    Other(String),
}

/// What protects a branch, as far as this account may see it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Protection {
    pub protected: bool,
    pub rules: Vec<ProtectionRule>,
}

/// A release to publish.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct NewRelease {
    pub tag: String,
    pub name: String,
    pub body: String,
    pub draft: bool,
    pub prerelease: bool,
    /// The branch or commit a new tag is made at, when the tag does not exist yet.
    pub target: Option<String>,
}

impl NewRelease {
    /// # Errors
    ///
    /// [`ForgeError::Limit`] for a tag that cannot be right, a name or text over the cap.
    pub fn validate(&self) -> Result<(), ForgeError> {
        check_ref("the tag", &self.tag)?;
        check_text("the release name", &self.name, MAX_WRITE_TITLE, false)?;
        check_text("the release text", &self.body, MAX_WRITE_BODY, false)?;
        if let Some(target) = &self.target {
            if check_sha(target).is_err() {
                check_ref("the target", target)?;
            }
        }
        Ok(())
    }
}

/// Where a GitHub App is installed for this account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Installation {
    pub id: String,
    /// The user or organisation the app is installed on.
    pub account: String,
    /// All repositories (`true`), or only the ones chosen.
    pub all_repositories: bool,
}

/// The other actions of a forge. Blocking: worker threads only.
pub trait Extras {
    /// The inbox, one page. `all` includes what is read (GitHub) or done (GitLab).
    ///
    /// # Errors
    ///
    /// The door's or host's error.
    fn notifications(&mut self, all: bool, page: u32) -> Result<Page<Notification>, ForgeError>;

    /// Marks one inbox entry read (GitHub) or done (GitLab).
    ///
    /// # Errors
    ///
    /// [`ForgeError::Limit`] for an id that is no number; the door's or host's error.
    fn mark_notification_done(&mut self, id: &str) -> Result<(), ForgeError>;

    /// Marks the whole inbox read or done.
    ///
    /// # Errors
    ///
    /// The door's or host's error.
    fn mark_all_notifications_done(&mut self) -> Result<(), ForgeError>;

    /// Searches inside `repo`, or across the host when `repo` is `None`.
    ///
    /// # Errors
    ///
    /// [`ForgeError::Limit`] for an empty or long query; the door's or host's error.
    fn search(
        &mut self,
        repo: Option<&RepoPath>,
        scope: SearchScope,
        query: &str,
        page: u32,
    ) -> Result<SearchPage, ForgeError>;

    /// The files a run left behind. On GitLab the artifacts belong to jobs, and a pipeline's
    /// are the artifacts of its jobs.
    ///
    /// # Errors
    ///
    /// [`ForgeError::Limit`] for a run id that is no number; the door's or host's error.
    fn run_artifacts(&mut self, repo: &RepoPath, run_id: &str) -> Result<Vec<Artifact>, ForgeError>;

    /// What protects a branch. An unprotected branch is `Ok` with `protected: false`.
    ///
    /// # Errors
    ///
    /// [`ForgeError::Limit`] for a branch name that cannot be right; the door's or host's error.
    fn protection(&mut self, repo: &RepoPath, branch: &str) -> Result<Protection, ForgeError>;

    /// Publishes a release (and its tag, when the tag is new).
    ///
    /// # Errors
    ///
    /// [`ForgeError::Limit`] before anything is sent; GitLab has no drafts and no prereleases and
    /// says so.
    fn create_release(&mut self, repo: &RepoPath, new: &NewRelease) -> Result<Release, ForgeError>;

    /// Deletes a release. The tag stays.
    ///
    /// # Errors
    ///
    /// As above.
    fn delete_release(&mut self, repo: &RepoPath, tag: &str) -> Result<(), ForgeError>;

    /// Where the GitHub App of the sign-in is installed for this account.
    ///
    /// # Errors
    ///
    /// GitLab has no such thing: [`ForgeError::Limit`].
    fn installations(&mut self) -> Result<Vec<Installation>, ForgeError>;
}

/// A query is typed by a person: too long is refused, an empty one too.
///
/// # Errors
///
/// [`ForgeError::Limit`].
pub fn check_query(query: &str) -> Result<(), ForgeError> {
    check_text("the search", query, MAX_QUERY, true)?;
    if query.chars().any(char::is_control) {
        return Err(ForgeError::Limit(String::from("the search holds a control character")));
    }
    Ok(())
}

/// The last number in a URL path (`.../issues/12`): GitHub's notification subjects only carry an
/// API URL.
#[must_use]
pub fn number_in_url(url: &str) -> Option<u64> {
    url.split(['?', '#']).next()?.rsplit('/').next()?.parse().ok()
}

/// One page of a list and whether another follows (a `Link` header, or GitLab's `x-next-page`).
pub(crate) fn list_page(session: &mut Session, path: &str) -> Result<(Vec<Value>, bool), ForgeError> {
    let reply = session.get(&ApiRequest::get(path).listing())?;
    let has_next = reply.header("link").is_some_and(|h| crate::link::parse(h).next.is_some())
        || reply.header("x-next-page").is_some_and(|n| !n.trim().is_empty());
    match json::<Value>(&reply)? {
        Value::Array(items) => Ok((items, has_next)),
        _ => Err(ForgeError::Parse(String::from("a list is no array"))),
    }
}

/// One JSON document.
pub(crate) fn document(session: &mut Session, path: &str) -> Result<Value, ForgeError> {
    json(&session.get(&ApiRequest::get(path).listing())?)
}

#[cfg(test)]
#[path = "extras_test.rs"]
mod extras_test;
