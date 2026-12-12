//! What a person does on a forge besides reading: open an issue or a pull request, comment, edit,
//! close and reopen, label, assign, review, ask for reviewers, merge, mark ready, re-run and
//! cancel a run, resolve a thread. One trait, [`Writer`], implemented for GitHub
//! ([`crate::github_write`]) and GitLab ([`crate::gitlab_write`]); the views read through
//! [`crate::provider::Provider`] and write through this, and the capability flags
//! ([`crate::caps`]) say which control a host shows.
//!
//! Rules that hold for every call:
//!
//! - Text a person typed is never cut. A title or a body over the cap is REFUSED with a sentence
//!   ([`ForgeError::Limit`]) before anything is sent; the dialog shows it and keeps the text.
//! - A name that goes in a path (a run id, a comment id, a branch) is checked first: digits only,
//!   or a branch with no `..` and no control character. A forge's text never becomes a path.
//! - A write is sent once. It is never retried by this layer: a second POST would be a second
//!   comment. The caller decides.
//! - What a host cannot do is a typed refusal ([`ForgeError::Limit`] with the reason), never a
//!   made-up success.

use serde_json::Value;

use crate::error::ForgeError;
use crate::limits::MAX_LOGIN_LEN;
use crate::model::{Comment, Item, ItemKind, MergeMethod, ReviewState, Side};
use crate::provider::RepoPath;
use crate::transport::{ApiMethod, ApiRequest, ReplySize};

/// The longest title: GitHub and GitLab both stop at 256.
pub const MAX_WRITE_TITLE: usize = 256;
/// The longest body or comment: GitHub's limit (65,536 characters); GitLab's is higher.
pub const MAX_WRITE_BODY: usize = 65_536;
/// The most labels, assignees or reviewers in one call.
pub const MAX_NAMES: usize = 100;
/// The most comments in one review.
pub const MAX_REVIEW_COMMENTS: usize = 200;
/// The longest label name, branch name or thread id.
pub const MAX_NAME_LEN: usize = 255;

/// Refuses a text that is too long (or, when `required`, empty). The sentence names what and how
/// long it may be, never the text.
///
/// # Errors
///
/// [`ForgeError::Limit`].
pub fn check_text(what: &str, text: &str, max: usize, required: bool) -> Result<(), ForgeError> {
    if required && text.trim().is_empty() {
        return Err(ForgeError::Limit(format!("{what} is empty")));
    }
    if text.chars().count() > max {
        return Err(ForgeError::Limit(format!(
            "{what} is longer than {max} characters; shorten it"
        )));
    }
    Ok(())
}

/// Refuses a list of names (labels, logins) that is too long, or holds an empty name, a long
/// one, or a control character.
///
/// # Errors
///
/// [`ForgeError::Limit`].
pub fn check_names(what: &str, names: &[String], longest: usize) -> Result<(), ForgeError> {
    if names.len() > MAX_NAMES {
        return Err(ForgeError::Limit(format!(
            "at most {MAX_NAMES} {what} at once"
        )));
    }
    for name in names {
        if name.trim().is_empty() || name.chars().count() > longest || name.chars().any(char::is_control) {
            return Err(ForgeError::Limit(format!("one of the {what} cannot be right")));
        }
    }
    Ok(())
}

/// An id that goes in a path: a run, a job or a comment is a number.
///
/// # Errors
///
/// [`ForgeError::Limit`].
pub fn check_numeric_id(what: &str, id: &str) -> Result<(), ForgeError> {
    if id.is_empty() || id.len() > 20 || !id.bytes().all(|b| b.is_ascii_digit()) {
        return Err(ForgeError::Limit(format!("{what} must be a number")));
    }
    Ok(())
}

/// A branch or tag name that goes in a path.
///
/// # Errors
///
/// [`ForgeError::Limit`].
pub fn check_ref(what: &str, name: &str) -> Result<(), ForgeError> {
    if name.is_empty()
        || name.chars().count() > MAX_NAME_LEN
        || name.contains("..")
        || name.starts_with('/')
        || name.ends_with('/')
        || name.chars().any(|c| c.is_control() || c == ' ')
    {
        return Err(ForgeError::Limit(format!("{what} cannot be right")));
    }
    Ok(())
}

/// A branch name that goes in a path.
///
/// # Errors
///
/// [`ForgeError::Limit`].
pub fn check_branch(name: &str) -> Result<(), ForgeError> {
    check_ref("the branch name", name)
}

/// A request with a JSON body.
///
/// # Errors
///
/// [`ForgeError::Parse`] when the body cannot be written (it cannot happen for a `json!` value).
pub fn json_request(method: ApiMethod, path: &str, body: &Value) -> Result<ApiRequest, ForgeError> {
    let bytes = serde_json::to_vec(body)
        .map_err(|_| ForgeError::Parse(String::from("a request body could not be written")))?;
    Ok(ApiRequest {
        method,
        path: path.to_string(),
        headers: Vec::new(),
        body: Some(bytes),
        size: ReplySize::Document,
    })
}

/// A request with no body.
#[must_use]
pub fn bare_request(method: ApiMethod, path: &str) -> ApiRequest {
    ApiRequest {
        method,
        path: path.to_string(),
        headers: Vec::new(),
        body: None,
        size: ReplySize::Document,
    }
}

/// A new issue.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct NewIssue {
    pub title: String,
    pub body: String,
    pub labels: Vec<String>,
    /// Logins.
    pub assignees: Vec<String>,
    /// The milestone's number (GitHub) or id (GitLab).
    pub milestone: Option<u64>,
}

impl NewIssue {
    /// # Errors
    ///
    /// [`ForgeError::Limit`] for a title that is empty or long, a body that is long, names that
    /// cannot be right.
    pub fn validate(&self) -> Result<(), ForgeError> {
        check_text("the title", &self.title, MAX_WRITE_TITLE, true)?;
        check_text("the text", &self.body, MAX_WRITE_BODY, false)?;
        check_names("labels", &self.labels, MAX_NAME_LEN)?;
        check_names("assignees", &self.assignees, MAX_LOGIN_LEN)
    }
}

/// A new pull request (GitHub) or merge request (GitLab).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct NewChange {
    pub title: String,
    pub body: String,
    /// The branch with the work (`owner:branch` for a fork on GitHub).
    pub head: String,
    /// The branch it goes into.
    pub base: String,
    pub draft: bool,
}

impl NewChange {
    /// # Errors
    ///
    /// [`ForgeError::Limit`].
    pub fn validate(&self) -> Result<(), ForgeError> {
        check_text("the title", &self.title, MAX_WRITE_TITLE, true)?;
        check_text("the text", &self.body, MAX_WRITE_BODY, false)?;
        // A fork's head is `owner:branch`.
        let head = self.head.rsplit_once(':').map_or(self.head.as_str(), |(_, b)| b);
        check_branch(head)?;
        check_branch(&self.base)?;
        if self.head == self.base {
            return Err(ForgeError::Limit(String::from(
                "the branch and the branch it goes into are the same",
            )));
        }
        Ok(())
    }
}

/// Open or closed: what a person can set. Merged is the merge's doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Openness {
    Open,
    Closed,
}

/// What to change on an issue or a pull request. A field left `None` stays as it is.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ItemEdit {
    pub title: Option<String>,
    pub body: Option<String>,
    pub state: Option<Openness>,
    /// The whole label list after the edit.
    pub labels: Option<Vec<String>>,
    /// The whole assignee list after the edit (logins).
    pub assignees: Option<Vec<String>>,
    /// `Some(None)` removes the milestone.
    pub milestone: Option<Option<u64>>,
}

impl ItemEdit {
    /// Whether there is nothing to change.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.title.is_none()
            && self.body.is_none()
            && self.state.is_none()
            && self.labels.is_none()
            && self.assignees.is_none()
            && self.milestone.is_none()
    }

    /// # Errors
    ///
    /// [`ForgeError::Limit`] for an empty edit, or a field that cannot be right.
    pub fn validate(&self) -> Result<(), ForgeError> {
        if self.is_empty() {
            return Err(ForgeError::Limit(String::from("there is nothing to change")));
        }
        if let Some(title) = &self.title {
            check_text("the title", title, MAX_WRITE_TITLE, true)?;
        }
        if let Some(body) = &self.body {
            check_text("the text", body, MAX_WRITE_BODY, false)?;
        }
        if let Some(labels) = &self.labels {
            check_names("labels", labels, MAX_NAME_LEN)?;
        }
        if let Some(assignees) = &self.assignees {
            check_names("assignees", assignees, MAX_LOGIN_LEN)?;
        }
        Ok(())
    }
}

/// One comment on a line of code, part of a review.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewComment {
    pub path: String,
    /// The line (the last line of a range).
    pub line: u32,
    /// The first line of a range, when it is one.
    pub start_line: Option<u32>,
    pub side: Side,
    pub body: String,
}

/// A review: a verdict, a text, and comments on lines.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewReview {
    /// Commented, Approved or ChangesRequested.
    pub verdict: ReviewState,
    pub body: String,
    /// The commit the comments are about; the head commit when `None`.
    pub commit_sha: Option<String>,
    pub comments: Vec<ReviewComment>,
}

impl NewReview {
    /// # Errors
    ///
    /// [`ForgeError::Limit`] for a verdict a person cannot give, a review that says nothing, a
    /// text or a comment that is too long, a path that cannot be right.
    pub fn validate(&self) -> Result<(), ForgeError> {
        if !matches!(
            self.verdict,
            ReviewState::Commented | ReviewState::Approved | ReviewState::ChangesRequested
        ) {
            return Err(ForgeError::Limit(String::from(
                "a review comments, approves or asks for changes",
            )));
        }
        check_text("the review text", &self.body, MAX_WRITE_BODY, false)?;
        if self.comments.len() > MAX_REVIEW_COMMENTS {
            return Err(ForgeError::Limit(format!(
                "at most {MAX_REVIEW_COMMENTS} comments in one review"
            )));
        }
        if self.verdict != ReviewState::Approved && self.body.trim().is_empty() && self.comments.is_empty() {
            return Err(ForgeError::Limit(String::from(
                "a review that comments or asks for changes needs a text or a comment",
            )));
        }
        for comment in &self.comments {
            check_text("a comment", &comment.body, MAX_WRITE_BODY, true)?;
            if comment.path.is_empty()
                || comment.path.chars().count() > crate::limits::MAX_URL_LEN
                || comment.path.chars().any(char::is_control)
                || comment.line == 0
                || comment.start_line.is_some_and(|s| s == 0 || s > comment.line)
            {
                return Err(ForgeError::Limit(String::from(
                    "a comment on code needs a file and a line",
                )));
            }
        }
        if let Some(sha) = &self.commit_sha {
            check_sha(sha)?;
        }
        Ok(())
    }
}

/// A commit id: 7 to 64 hex digits.
///
/// # Errors
///
/// [`ForgeError::Limit`].
pub fn check_sha(sha: &str) -> Result<(), ForgeError> {
    if !(7..=64).contains(&sha.len()) || !sha.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(ForgeError::Limit(String::from("a commit id is 7 to 64 hex digits")));
    }
    Ok(())
}

/// How to merge.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MergeRequest {
    pub method: MergeMethod,
    /// The commit title (squash and merge commits), or the host's.
    pub title: Option<String>,
    /// The commit message, or the host's.
    pub message: Option<String>,
    /// Merge only if the head is still this commit: a push since the person looked is refused.
    pub expected_head: Option<String>,
    /// Merge as soon as the checks pass instead of now.
    pub when_checks_pass: bool,
}

impl MergeRequest {
    /// # Errors
    ///
    /// [`ForgeError::Limit`].
    pub fn validate(&self) -> Result<(), ForgeError> {
        if let Some(title) = &self.title {
            check_text("the commit title", title, MAX_WRITE_TITLE, false)?;
        }
        if let Some(message) = &self.message {
            check_text("the commit text", message, MAX_WRITE_BODY, false)?;
        }
        if let Some(sha) = &self.expected_head {
            check_sha(sha)?;
        }
        Ok(())
    }
}

/// What a merge did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MergeOutcome {
    /// Merged; the commit the host made, when it said.
    Merged { sha: Option<String> },
    /// The host will merge when the checks pass.
    Queued,
}

/// Which jobs to run again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rerun {
    /// Every job of the run (GitHub). GitLab can only retry the failed jobs, so it does that.
    All,
    /// The failed jobs.
    Failed,
}

/// The writes of a forge. Every method sends once and returns what the host made, or the error.
/// Blocking: worker threads only.
pub trait Writer {
    /// Opens an issue.
    ///
    /// # Errors
    ///
    /// [`ForgeError::Limit`] before anything is sent; the door's or host's error.
    fn create_issue(&mut self, repo: &RepoPath, new: &NewIssue) -> Result<Item, ForgeError>;

    /// Opens a pull or merge request.
    ///
    /// # Errors
    ///
    /// As above; a branch the host does not have is its own refusal.
    fn create_change(&mut self, repo: &RepoPath, new: &NewChange) -> Result<Item, ForgeError>;

    /// Changes an issue or a change: its title, text, state, labels, assignees, milestone. The
    /// item is read again afterwards and returned as the host now has it.
    ///
    /// # Errors
    ///
    /// As above.
    fn edit_item(
        &mut self,
        repo: &RepoPath,
        kind: ItemKind,
        number: u64,
        edit: &ItemEdit,
    ) -> Result<Item, ForgeError>;

    /// Adds a comment to the conversation.
    ///
    /// # Errors
    ///
    /// As above.
    fn comment(
        &mut self,
        repo: &RepoPath,
        kind: ItemKind,
        number: u64,
        body: &str,
    ) -> Result<Comment, ForgeError>;

    /// Changes a comment of the conversation.
    ///
    /// # Errors
    ///
    /// As above; `comment_id` must be a number.
    fn edit_comment(
        &mut self,
        repo: &RepoPath,
        kind: ItemKind,
        number: u64,
        comment_id: &str,
        body: &str,
    ) -> Result<Comment, ForgeError>;

    /// Deletes a comment of the conversation.
    ///
    /// # Errors
    ///
    /// As above.
    fn delete_comment(
        &mut self,
        repo: &RepoPath,
        kind: ItemKind,
        number: u64,
        comment_id: &str,
    ) -> Result<(), ForgeError>;

    /// Submits a review of a change.
    ///
    /// # Errors
    ///
    /// As above. GitLab has no "request changes" that this layer can send: that is a refusal.
    fn submit_review(&mut self, repo: &RepoPath, number: u64, review: &NewReview) -> Result<(), ForgeError>;

    /// Asks people for a review (logins), keeping the ones already asked.
    ///
    /// # Errors
    ///
    /// As above.
    fn request_reviewers(&mut self, repo: &RepoPath, number: u64, logins: &[String]) -> Result<(), ForgeError>;

    /// Merges a change, or asks the host to merge it when the checks pass.
    ///
    /// # Errors
    ///
    /// As above; a change that cannot be merged now is the host's refusal (405 / 409 on GitHub).
    fn merge(&mut self, repo: &RepoPath, number: u64, how: &MergeRequest) -> Result<MergeOutcome, ForgeError>;

    /// Deletes a branch (after a merge).
    ///
    /// # Errors
    ///
    /// As above.
    fn delete_branch(&mut self, repo: &RepoPath, branch: &str) -> Result<(), ForgeError>;

    /// Marks a change ready for review (`draft: false`) or back to draft.
    ///
    /// # Errors
    ///
    /// As above.
    fn set_draft(&mut self, repo: &RepoPath, number: u64, draft: bool) -> Result<(), ForgeError>;

    /// Runs the jobs of a run again.
    ///
    /// # Errors
    ///
    /// As above.
    fn rerun(&mut self, repo: &RepoPath, run_id: &str, which: Rerun) -> Result<(), ForgeError>;

    /// Stops a run.
    ///
    /// # Errors
    ///
    /// As above.
    fn cancel_run(&mut self, repo: &RepoPath, run_id: &str) -> Result<(), ForgeError>;

    /// Resolves a discussion on code, or opens it again. `thread_id` is the id a
    /// [`crate::model::Thread`] carries. GitHub also takes the thread's own GraphQL id
    /// (`PRRT_...`). GitLab: the discussion's id.
    ///
    /// # Errors
    ///
    /// As above.
    fn set_thread_resolved(
        &mut self,
        repo: &RepoPath,
        number: u64,
        thread_id: &str,
        resolved: bool,
    ) -> Result<(), ForgeError>;
}

#[cfg(test)]
#[path = "write_test.rs"]
mod write_test;
