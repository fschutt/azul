//! The GitHub REST API as a [`Provider`]: the paths it asks and the mapping of what comes back to
//! the neutral model. The mapping functions are plain functions of JSON, so each is tested on a
//! recorded shape; the provider only chooses the path and the page.
//!
//! Facts used (GitHub REST, read from its documentation, not guessed):
//! - Lists take `per_page` (at most 100) and `page`; the `Link` header says whether a `next`
//!   follows. The issues list holds pull requests too (they carry a `pull_request` key).
//! - `contents/{path}` returns an array for a folder and an object for a file; with
//!   `Accept: application/vnd.github.raw+json` a file comes back as its bytes.
//! - A pull request's `mergeable_state` is `clean`, `dirty`, `blocked`, `behind`, `unstable`,
//!   `draft`, `has_hooks` or `unknown`; `mergeable` is null until GitHub has computed it.
//! - REST does not say whether a review thread is resolved (GraphQL does), so a thread built from
//!   REST has `resolved: None`.

use std::collections::BTreeMap;

use serde_json::Value;

use crate::error::ForgeError;
use crate::http::{json, RateState, Session};
use crate::limits::{cap_text, Notes, MAX_BODY_LEN, MAX_TITLE_LEN};
use crate::link;
use crate::model::{
    display_ref, Approvals, BranchEnd, ChangeInfo, Check, CheckState, Comment, Commit, ForgeKind,
    Item, ItemKind, ItemState, Job, Label, MergeMethod, MergeState, Milestone, Permissions,
    Reactions, RefEntry, RefKind, Release, Asset, Repo, Review, ReviewState, Run, RunKind, Side,
    Anchor, Stage, Step, Thread, TreeEntry, TreeKind, User,
};
use crate::provider::{
    ChangedFile, CommitDetail, FileContent, FileStatus, ItemFilter, JobLog, Page, Provider,
    RepoPath, SortBy, StateFilter, UploadOn, MAX_COMMIT_FILES,
};
use crate::time::parse_iso8601_ms;
use crate::transport::{ApiReply, ApiRequest};
use crate::urlenc::{encode_component, encode_path};

/// Items per page of a list the views show.
pub const PER_PAGE: u32 = 30;
/// A file longer than this is cut when it is read for a view (2 MiB).
pub const MAX_FILE_VIEW: usize = 2 * 1024 * 1024;
/// The most bytes of a job's log one view keeps.
pub const MAX_LOG_VIEW: usize = 1024 * 1024;
/// A diff longer than this is cut per file (256 KiB).
pub const MAX_PATCH: usize = 256 * 1024;

// ---------------------------------------------------------------- small readers of JSON

pub(crate) fn text(v: &Value, key: &str) -> Option<String> {
    v.get(key).and_then(Value::as_str).map(str::to_string)
}

pub(crate) fn nonempty(v: &Value, key: &str) -> Option<String> {
    text(v, key).filter(|s| !s.is_empty())
}

pub(crate) fn number(v: &Value, key: &str) -> Option<u64> {
    v.get(key).and_then(Value::as_u64)
}

pub(crate) fn count(v: &Value, key: &str) -> u32 {
    number(v, key).map_or(0, |n| u32::try_from(n).unwrap_or(u32::MAX))
}

pub(crate) fn flag(v: &Value, key: &str) -> bool {
    v.get(key).and_then(Value::as_bool).unwrap_or(false)
}

pub(crate) fn when(v: &Value, key: &str) -> Option<i64> {
    v.get(key).and_then(Value::as_str).and_then(parse_iso8601_ms)
}

/// An id that is a number or a string, as text.
pub(crate) fn id_text(v: &Value, key: &str) -> Option<String> {
    match v.get(key)? {
        Value::Number(n) => Some(n.to_string()),
        Value::String(s) if !s.is_empty() => Some(s.clone()),
        _ => None,
    }
}

pub(crate) fn capped(notes: &mut Notes, what: &'static str, raw: &str, max: usize) -> String {
    let (out, cut) = cap_text(raw, max);
    if cut {
        notes.add(what, max as u64, raw.len() as u64);
    }
    out
}

pub(crate) fn parse_err(what: &str) -> ForgeError {
    ForgeError::Parse(format!("the host sent no {what}"))
}

// ---------------------------------------------------------------- mapping

/// A user or bot (`login`, `id`, `avatar_url`, `type`). `None` for a ghost (null).
#[must_use]
pub fn user_from(v: &Value) -> Option<User> {
    let login = nonempty(v, "login")?;
    Some(User {
        login,
        id: id_text(v, "id"),
        name: nonempty(v, "name"),
        avatar_url: nonempty(v, "avatar_url"),
        bot: text(v, "type").is_some_and(|t| t.eq_ignore_ascii_case("bot")),
    })
}

fn users_from(v: &Value, key: &str) -> Vec<User> {
    v.get(key)
        .and_then(Value::as_array)
        .map(|list| list.iter().filter_map(user_from).collect())
        .unwrap_or_default()
}

fn label_from(v: &Value) -> Option<Label> {
    Some(Label {
        name: nonempty(v, "name")?,
        color: nonempty(v, "color"),
        description: nonempty(v, "description"),
    })
}

fn reactions_from(v: &Value) -> Reactions {
    let mut counts = BTreeMap::new();
    if let Some(object) = v.get("reactions").and_then(Value::as_object) {
        for (name, value) in object {
            if matches!(name.as_str(), "url" | "total_count") {
                continue;
            }
            if let Some(n) = value.as_u64().filter(|n| *n > 0) {
                counts.insert(name.clone(), u32::try_from(n).unwrap_or(u32::MAX));
            }
        }
    }
    Reactions { counts }
}

/// A repository.
///
/// # Errors
///
/// [`ForgeError::Parse`] for an answer with no name.
pub fn repo_from(v: &Value, host: &str, notes: &mut Notes) -> Result<Repo, ForgeError> {
    let name = nonempty(v, "name").ok_or_else(|| parse_err("repository name"))?;
    let owner = v
        .get("owner")
        .and_then(|o| nonempty(o, "login"))
        .or_else(|| {
            nonempty(v, "full_name").and_then(|f| f.split_once('/').map(|(o, _)| o.to_string()))
        })
        .ok_or_else(|| parse_err("repository owner"))?;
    let permissions = v.get("permissions").map(|p| Permissions {
        admin: flag(p, "admin"),
        push: flag(p, "push"),
        pull: flag(p, "pull"),
    });
    Ok(Repo {
        host: host.to_string(),
        owner,
        name,
        description: capped(notes, "a description", &text(v, "description").unwrap_or_default(), MAX_TITLE_LEN),
        default_branch: text(v, "default_branch").unwrap_or_default(),
        private: flag(v, "private"),
        archived: flag(v, "archived"),
        fork: flag(v, "fork"),
        url: text(v, "html_url").unwrap_or_default(),
        clone_https: text(v, "clone_url").unwrap_or_default(),
        clone_ssh: text(v, "ssh_url").unwrap_or_default(),
        stars: count(v, "stargazers_count"),
        forks: count(v, "forks_count"),
        open_issues: count(v, "open_issues_count"),
        topics: v
            .get("topics")
            .and_then(Value::as_array)
            .map(|l| l.iter().filter_map(|t| t.as_str().map(str::to_string)).collect())
            .unwrap_or_default(),
        license: v
            .get("license")
            .and_then(|l| nonempty(l, "spdx_id").or_else(|| nonempty(l, "name")))
            .filter(|s| s != "NOASSERTION"),
        language: nonempty(v, "language"),
        updated_at: when(v, "pushed_at").or_else(|| when(v, "updated_at")),
        permissions: permissions.unwrap_or_default(),
    })
}

/// A branch or tag of `branches` / `tags`.
#[must_use]
pub fn ref_from(v: &Value, kind: RefKind) -> Option<RefEntry> {
    Some(RefEntry {
        name: nonempty(v, "name")?,
        kind,
        sha: v.get("commit").and_then(|c| nonempty(c, "sha")).unwrap_or_default(),
        protected: flag(v, "protected"),
    })
}

/// An entry of a folder listing.
#[must_use]
pub fn tree_entry_from(v: &Value) -> Option<TreeEntry> {
    let kind = match text(v, "type")?.as_str() {
        "file" => TreeKind::File,
        "dir" => TreeKind::Dir,
        "symlink" => TreeKind::Symlink,
        "submodule" => TreeKind::Submodule,
        _ => return None,
    };
    Some(TreeEntry {
        path: nonempty(v, "path")?,
        kind,
        sha: text(v, "sha").unwrap_or_default(),
        size: number(v, "size"),
    })
}

/// A commit of `commits`.
pub fn commit_from(v: &Value, notes: &mut Notes) -> Option<Commit> {
    let sha = nonempty(v, "sha")?;
    let inner = v.get("commit")?;
    let message = capped(notes, "a commit message", &text(inner, "message").unwrap_or_default(), MAX_BODY_LEN);
    let when_ms = inner
        .get("committer")
        .and_then(|c| when(c, "date"))
        .or_else(|| inner.get("author").and_then(|a| when(a, "date")))
        .unwrap_or(0);
    Some(Commit {
        sha,
        message,
        author: v.get("author").and_then(user_from),
        author_name: inner
            .get("author")
            .and_then(|a| text(a, "name"))
            .unwrap_or_default(),
        committed_at: when_ms,
        parents: v
            .get("parents")
            .and_then(Value::as_array)
            .map(|l| l.iter().filter_map(|p| nonempty(p, "sha")).collect())
            .unwrap_or_default(),
        url: text(v, "html_url").unwrap_or_default(),
    })
}

/// A release.
#[must_use]
pub fn release_from(v: &Value, notes: &mut Notes) -> Option<Release> {
    Some(Release {
        tag: nonempty(v, "tag_name")?,
        name: text(v, "name").unwrap_or_default(),
        body: capped(notes, "release notes", &text(v, "body").unwrap_or_default(), MAX_BODY_LEN),
        draft: flag(v, "draft"),
        prerelease: flag(v, "prerelease"),
        created_at: when(v, "created_at"),
        published_at: when(v, "published_at"),
        url: text(v, "html_url").unwrap_or_default(),
        assets: v
            .get("assets")
            .and_then(Value::as_array)
            .map(|l| {
                l.iter()
                    .filter_map(|a| {
                        Some(Asset {
                            name: nonempty(a, "name")?,
                            size: number(a, "size").unwrap_or(0),
                            url: text(a, "browser_download_url").unwrap_or_default(),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default(),
    })
}

fn merge_state(v: &Value) -> MergeState {
    if flag(v, "draft") {
        return MergeState::Draft;
    }
    match text(v, "mergeable_state").as_deref() {
        Some("clean") => MergeState::Clean,
        Some("dirty") => MergeState::Conflicts,
        Some("blocked") => MergeState::Blocked,
        Some("behind") => MergeState::Behind,
        Some("unstable") => MergeState::ChecksFailing,
        Some("draft") => MergeState::Draft,
        _ => MergeState::Unknown,
    }
}

fn merge_method(raw: &str) -> Option<MergeMethod> {
    match raw.to_ascii_uppercase().as_str() {
        "MERGE" => Some(MergeMethod::Merge),
        "SQUASH" => Some(MergeMethod::Squash),
        "REBASE" => Some(MergeMethod::Rebase),
        _ => None,
    }
}

fn branch_end(v: &Value, repo_full_name: Option<&str>) -> BranchEnd {
    let repo = v
        .get("repo")
        .and_then(|r| nonempty(r, "full_name"))
        // A branch of the repository itself needs no repository name.
        .filter(|name| Some(name.as_str()) != repo_full_name);
    BranchEnd {
        name: text(v, "ref").unwrap_or_default(),
        sha: text(v, "sha").unwrap_or_default(),
        repo,
    }
}

/// An issue or a pull request: the shape of the issues list, the pulls list and the single
/// pull request. `kind_hint` is what the caller asked for; an issues-list entry with a
/// `pull_request` key is a change whatever was asked.
///
/// # Errors
///
/// [`ForgeError::Parse`] for an entry with no number or no dates.
pub fn item_from(v: &Value, kind_hint: ItemKind, notes: &mut Notes) -> Result<Item, ForgeError> {
    let num = number(v, "number").ok_or_else(|| parse_err("item number"))?;
    let is_change = v.get("pull_request").is_some() || v.get("head").is_some() || kind_hint == ItemKind::Change;
    let kind = if is_change { ItemKind::Change } else { ItemKind::Issue };
    let merged_at = when(v, "merged_at").or_else(|| {
        v.get("pull_request").and_then(|p| when(p, "merged_at"))
    });
    let state = if flag(v, "merged") || merged_at.is_some() {
        ItemState::Merged
    } else if text(v, "state").as_deref() == Some("closed") {
        ItemState::Closed
    } else {
        ItemState::Open
    };
    let created_at = when(v, "created_at").ok_or_else(|| parse_err("creation date"))?;
    let change = (kind == ItemKind::Change && v.get("head").is_some()).then(|| change_from(v));
    Ok(Item {
        kind,
        number: num,
        display_ref: display_ref(ForgeKind::Github, kind, num),
        title: capped(notes, "a title", &text(v, "title").unwrap_or_default(), MAX_TITLE_LEN),
        state,
        author: v.get("user").and_then(user_from),
        labels: v
            .get("labels")
            .and_then(Value::as_array)
            .map(|l| l.iter().filter_map(label_from).collect())
            .unwrap_or_default(),
        assignees: users_from(v, "assignees"),
        milestone: v.get("milestone").filter(|m| !m.is_null()).map(|m| Milestone {
            title: text(m, "title").unwrap_or_default(),
            number: number_of(m),
            due_on: when(m, "due_on"),
            open: text(m, "state").as_deref() != Some("closed"),
        }),
        created_at,
        updated_at: when(v, "updated_at").unwrap_or(created_at),
        closed_at: when(v, "closed_at"),
        body: capped(notes, "a text", &text(v, "body").unwrap_or_default(), MAX_BODY_LEN),
        comment_count: count(v, "comments"),
        locked: flag(v, "locked"),
        url: text(v, "html_url").unwrap_or_default(),
        reactions: reactions_from(v),
        change,
        extra: BTreeMap::new(),
    })
}

fn number_of(v: &Value) -> Option<u64> {
    number(v, "number")
}

fn change_from(v: &Value) -> ChangeInfo {
    let head = v.get("head").cloned().unwrap_or(Value::Null);
    let base = v.get("base").cloned().unwrap_or(Value::Null);
    let base_repo = base.get("repo").and_then(|r| nonempty(r, "full_name"));
    ChangeInfo {
        draft: flag(v, "draft"),
        head: branch_end(&head, base_repo.as_deref()),
        base: branch_end(&base, base_repo.as_deref()),
        mergeable: v.get("mergeable").and_then(Value::as_bool),
        merge_state: merge_state(v),
        additions: v.get("additions").and_then(Value::as_u64).map(|n| u32::try_from(n).unwrap_or(u32::MAX)),
        deletions: v.get("deletions").and_then(Value::as_u64).map(|n| u32::try_from(n).unwrap_or(u32::MAX)),
        changed_files: v.get("changed_files").and_then(Value::as_u64).map(|n| u32::try_from(n).unwrap_or(u32::MAX)),
        commits: v.get("commits").and_then(Value::as_u64).map(|n| u32::try_from(n).unwrap_or(u32::MAX)),
        requested_reviewers: users_from(v, "requested_reviewers"),
        reviews: Vec::new(),
        approvals: Approvals::default(),
        auto_merge: v
            .get("auto_merge")
            .filter(|a| !a.is_null())
            .and_then(|a| text(a, "merge_method"))
            .and_then(|m| merge_method(&m)),
        merged_by: v.get("merged_by").and_then(user_from),
    }
}

/// A conversation comment or a review comment.
#[must_use]
pub fn comment_from(v: &Value, notes: &mut Notes) -> Option<Comment> {
    let created_at = when(v, "created_at")?;
    Some(Comment {
        id: id_text(v, "id")?,
        author: v.get("user").and_then(user_from),
        body: capped(notes, "a comment", &text(v, "body").unwrap_or_default(), MAX_BODY_LEN),
        created_at,
        updated_at: when(v, "updated_at").unwrap_or(created_at),
        reactions: reactions_from(v),
        in_reply_to: id_text(v, "in_reply_to_id"),
        url: text(v, "html_url"),
        extra: BTreeMap::new(),
    })
}

/// A review.
#[must_use]
pub fn review_from(v: &Value, notes: &mut Notes) -> Option<Review> {
    let state = match text(v, "state")?.to_ascii_uppercase().as_str() {
        "APPROVED" => ReviewState::Approved,
        "CHANGES_REQUESTED" => ReviewState::ChangesRequested,
        "DISMISSED" => ReviewState::Dismissed,
        "PENDING" => ReviewState::Pending,
        _ => ReviewState::Commented,
    };
    Some(Review {
        id: id_text(v, "id")?,
        author: v.get("user").and_then(user_from),
        state,
        body: capped(notes, "a review", &text(v, "body").unwrap_or_default(), MAX_BODY_LEN),
        submitted_at: when(v, "submitted_at"),
        commit: nonempty(v, "commit_id"),
        extra: BTreeMap::new(),
    })
}

/// The review comments of a change, grouped into threads by the comment they answer. REST cannot
/// say whether a thread is resolved, so `resolved` is `None`; a comment whose line is gone
/// (`line` null) is outdated.
#[must_use]
pub fn threads_from(list: &[Value], notes: &mut Notes) -> Vec<Thread> {
    let mut threads: Vec<Thread> = Vec::new();
    for v in list {
        let Some(comment) = comment_from(v, notes) else { continue };
        let root_id = comment.in_reply_to.clone().unwrap_or_else(|| comment.id.clone());
        if let Some(thread) = threads.iter_mut().find(|t| t.id == root_id) {
            thread.comments.push(comment);
            continue;
        }
        let anchor = nonempty(v, "path").map(|path| Anchor {
            commit: text(v, "commit_id").unwrap_or_default(),
            path,
            side: if text(v, "side").as_deref() == Some("LEFT") { Side::Old } else { Side::New },
            start_line: v
                .get("start_line")
                .and_then(Value::as_u64)
                .or_else(|| number(v, "line"))
                .or_else(|| number(v, "original_line"))
                .map(|n| u32::try_from(n).unwrap_or(u32::MAX)),
            end_line: number(v, "line")
                .or_else(|| number(v, "original_line"))
                .map(|n| u32::try_from(n).unwrap_or(u32::MAX)),
            context: Vec::new(),
        });
        let origin = nonempty(v, "path").and_then(|path| {
            let line = number(v, "original_line")?;
            Some(Anchor {
                commit: text(v, "original_commit_id")?,
                path,
                side: if text(v, "side").as_deref() == Some("LEFT") { Side::Old } else { Side::New },
                start_line: Some(u32::try_from(number(v, "original_start_line").unwrap_or(line)).unwrap_or(u32::MAX)),
                end_line: Some(u32::try_from(line).unwrap_or(u32::MAX)),
                context: Vec::new(),
            })
        });
        threads.push(Thread {
            id: root_id,
            anchor,
            origin,
            resolved: None,
            outdated: Some(v.get("line").is_some_and(Value::is_null)),
            comments: vec![comment],
        });
    }
    for thread in &mut threads {
        thread.comments.sort_by_key(|c| c.created_at);
    }
    threads
}

/// The state of a check run, a job, a step or a workflow run.
#[must_use]
pub fn check_state(status: Option<&str>, conclusion: Option<&str>) -> CheckState {
    match status {
        Some("queued" | "waiting" | "requested" | "pending") => CheckState::Queued,
        Some("in_progress") => CheckState::InProgress,
        _ => match conclusion {
            Some("success") => CheckState::Success,
            Some("failure" | "startup_failure") => CheckState::Failure,
            Some("skipped") => CheckState::Skipped,
            Some("cancelled") => CheckState::Cancelled,
            Some("timed_out") => CheckState::TimedOut,
            Some("action_required") => CheckState::ActionRequired,
            _ => CheckState::Neutral,
        },
    }
}

fn state_of(v: &Value) -> CheckState {
    check_state(
        v.get("status").and_then(Value::as_str),
        v.get("conclusion").and_then(Value::as_str),
    )
}

/// A check run.
#[must_use]
pub fn check_from(v: &Value) -> Option<Check> {
    Some(Check {
        name: nonempty(v, "name")?,
        state: state_of(v),
        url: nonempty(v, "html_url"),
        started_at: when(v, "started_at"),
        completed_at: when(v, "completed_at"),
        summary: v.get("output").and_then(|o| nonempty(o, "summary")).map(|s| cap_text(&s, 2000).0),
    })
}

/// A workflow run.
#[must_use]
pub fn run_from(v: &Value) -> Option<Run> {
    let created_at = when(v, "created_at")?;
    Some(Run {
        id: id_text(v, "id")?,
        kind: RunKind::Workflow,
        name: text(v, "name").or_else(|| text(v, "display_title")).unwrap_or_default(),
        number: number(v, "run_number"),
        state: state_of(v),
        branch: nonempty(v, "head_branch"),
        sha: nonempty(v, "head_sha"),
        event: text(v, "event").unwrap_or_default(),
        actor: v.get("actor").and_then(user_from),
        created_at,
        started_at: when(v, "run_started_at"),
        updated_at: when(v, "updated_at").unwrap_or(created_at),
        url: nonempty(v, "html_url"),
        stages: Vec::new(),
        // The title of the commit or pull request the run is for: the model has no field for it.
        extra: nonempty(v, "display_title")
            .map(|t| (String::from("display_title"), Value::String(t)))
            .into_iter()
            .collect(),
    })
}

/// A job with its steps.
#[must_use]
pub fn job_from(v: &Value) -> Option<Job> {
    Some(Job {
        id: id_text(v, "id")?,
        name: nonempty(v, "name")?,
        state: state_of(v),
        started_at: when(v, "started_at"),
        completed_at: when(v, "completed_at"),
        url: nonempty(v, "html_url"),
        runner: nonempty(v, "runner_name"),
        steps: v
            .get("steps")
            .and_then(Value::as_array)
            .map(|list| {
                list.iter()
                    .filter_map(|s| {
                        Some(Step {
                            name: nonempty(s, "name")?,
                            state: state_of(s),
                            number: count(s, "number"),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default(),
        stage: None,
    })
}

/// A file of a pull request.
#[must_use]
pub fn changed_file_from(v: &Value, notes: &mut Notes) -> Option<ChangedFile> {
    let status = match text(v, "status")?.as_str() {
        "added" => FileStatus::Added,
        "removed" => FileStatus::Removed,
        "renamed" => FileStatus::Renamed,
        "copied" => FileStatus::Copied,
        _ => FileStatus::Modified,
    };
    Some(ChangedFile {
        path: nonempty(v, "filename")?,
        old_path: nonempty(v, "previous_filename"),
        status,
        additions: count(v, "additions"),
        deletions: count(v, "deletions"),
        patch: text(v, "patch").map(|p| capped(notes, "a diff", &p, MAX_PATCH)),
    })
}

// ---------------------------------------------------------------- the provider

/// Where a signed address of an upload is.
const SIGNED_UPLOADS: &str = "https://private-user-images.githubusercontent.com/";

/// GitHub (github.com or an Enterprise host) through one [`Session`].
pub struct GithubProvider {
    session: Session,
    host: String,
    notes: Notes,
    /// Entries of a page of items, comments and releases.
    page_size: u32,
    /// The release files of the pages that were read: the place in the API and the version, by address.
    assets: BTreeMap<String, (String, String)>,
}

impl GithubProvider {
    /// A provider that asks through `session`; `host` is the name the account is known by.
    #[must_use]
    pub fn new(session: Session, host: &str) -> Self {
        GithubProvider {
            session,
            host: host.to_string(),
            notes: Notes::default(),
            page_size: PER_PAGE,
            assets: BTreeMap::new(),
        }
    }

    /// The session (for the rate state the source strip shows).
    #[must_use]
    pub fn session(&self) -> &Session {
        &self.session
    }

    /// The session and the notes, for the writes of [`crate::write`].
    pub(crate) fn parts_mut(&mut self) -> (&mut Session, &mut Notes) {
        (&mut self.session, &mut self.notes)
    }

    /// The name the account is known by.
    pub(crate) fn host(&self) -> &str {
        &self.host
    }

    pub(crate) fn base(repo: &RepoPath) -> String {
        format!("repos/{}/{}", encode_path(&repo.owner), encode_component(&repo.name))
    }

    /// The `contents` path of a folder or file at `rev`: `repos/o/n/contents/<path>?ref=<rev>`.
    fn contents(repo: &RepoPath, rev: &str, path: &str) -> String {
        let path = path.trim_matches('/');
        let slash = if path.is_empty() { "" } else { "/" };
        format!(
            "{}/contents{slash}{}?ref={}",
            Self::base(repo),
            encode_path(path),
            encode_component(rev)
        )
    }

    /// One page of a list as JSON array items, and whether another follows.
    fn page_of(&mut self, path: &str) -> Result<(Vec<Value>, bool), ForgeError> {
        let reply = self.session.get(&ApiRequest::get(path).listing())?;
        let has_next = reply.header("link").is_some_and(|h| link::parse(h).next.is_some());
        let value: Value = json(&reply)?;
        match value {
            Value::Array(items) => Ok((items, has_next)),
            _ => Err(ForgeError::Parse(String::from("a list is no array"))),
        }
    }

    fn object_at(&mut self, path: &str) -> Result<Value, ForgeError> {
        let reply = self.session.get(&ApiRequest::get(path).listing())?;
        json(&reply)
    }
}

fn state_param(state: StateFilter) -> &'static str {
    match state {
        StateFilter::Open => "open",
        StateFilter::Closed => "closed",
        StateFilter::All => "all",
    }
}

impl Provider for GithubProvider {
    fn repo(&mut self, repo: &RepoPath) -> Result<Repo, ForgeError> {
        let value = self.object_at(&Self::base(repo))?;
        repo_from(&value, &self.host, &mut self.notes)
    }

    fn refs(&mut self, repo: &RepoPath) -> Result<Vec<RefEntry>, ForgeError> {
        let base = Self::base(repo);
        let mut out = Vec::new();
        for (path, kind) in [("branches", RefKind::Branch), ("tags", RefKind::Tag)] {
            let pages = self
                .session
                .get_pages(&ApiRequest::get(&format!("{base}/{path}?per_page=100")))?;
            out.extend(pages.items.iter().filter_map(|v| ref_from(v, kind)));
        }
        Ok(out)
    }

    fn tree(&mut self, repo: &RepoPath, rev: &str, path: &str) -> Result<Vec<TreeEntry>, ForgeError> {
        let value = self.object_at(&Self::contents(repo, rev, path))?;
        match value {
            Value::Array(list) => Ok(list.iter().filter_map(tree_entry_from).collect()),
            _ => Err(ForgeError::Parse(String::from("the path is a file, not a folder"))),
        }
    }

    fn file(&mut self, repo: &RepoPath, rev: &str, path: &str) -> Result<FileContent, ForgeError> {
        let request = ApiRequest::get(&Self::contents(repo, rev, path))
        .with_header("Accept", "application/vnd.github.raw+json")
        .listing();
        let reply = self.session.get(&request)?;
        let size = reply.body.len() as u64;
        let truncated = reply.body.len() > MAX_FILE_VIEW;
        let mut bytes = reply.body;
        if truncated {
            self.notes.add("file bytes", MAX_FILE_VIEW as u64, size);
            bytes.truncate(MAX_FILE_VIEW);
        }
        Ok(FileContent {
            path: path.to_string(),
            bytes,
            size,
            truncated,
        })
    }

    fn languages(&mut self, repo: &RepoPath) -> Result<Vec<(String, u64)>, ForgeError> {
        let value = self.object_at(&format!("{}/languages", Self::base(repo)))?;
        let mut out: Vec<(String, u64)> = value
            .as_object()
            .map(|o| {
                o.iter()
                    .filter_map(|(k, v)| v.as_u64().map(|n| (k.clone(), n)))
                    .collect()
            })
            .unwrap_or_default();
        out.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        Ok(out)
    }

    fn releases(&mut self, repo: &RepoPath, page: u32) -> Result<Page<Release>, ForgeError> {
        let size = self.page_size;
        let (items, has_next) = self.page_of(&format!(
            "{}/releases?per_page={size}&page={}",
            Self::base(repo),
            page.max(1)
        ))?;
        for a in items.iter().filter_map(|v| v.get("assets").and_then(Value::as_array)).flatten() {
            if let (Some(url), Some(id)) = (nonempty(a, "browser_download_url"), id_text(a, "id")) {
                if self.assets.len() >= crate::files::MAX_FILES {
                    self.assets.clear();
                }
                let version = nonempty(a, "digest").unwrap_or_else(|| format!("id:{id}"));
                // The entry names its own place in the API. After the repository was renamed that is
                // not under the name that was asked for, and a download leaves the token behind when
                // it is sent on.
                let path = nonempty(a, "url")
                    .and_then(|u| self.session.root().relative_of(&u))
                    .filter(|p| p.starts_with("repos/") && p.ends_with(&format!("/releases/assets/{id}")))
                    .unwrap_or_else(|| format!("{}/releases/assets/{id}", Self::base(repo)));
                self.assets.insert(url, (path, version));
            }
        }
        let items = items.iter().filter_map(|v| release_from(v, &mut self.notes)).collect();
        Ok(Page { items, has_next })
    }

    fn commits(
        &mut self,
        repo: &RepoPath,
        rev: &str,
        path: Option<&str>,
        page: u32,
    ) -> Result<Page<Commit>, ForgeError> {
        let mut request = format!(
            "{}/commits?sha={}&per_page={PER_PAGE}&page={}",
            Self::base(repo),
            encode_component(rev),
            page.max(1)
        );
        if let Some(path) = path.filter(|p| !p.is_empty()) {
            request.push_str(&format!("&path={}", encode_component(path)));
        }
        let (items, has_next) = self.page_of(&request)?;
        let items = items.iter().filter_map(|v| commit_from(v, &mut self.notes)).collect();
        Ok(Page { items, has_next })
    }

    fn commit(&mut self, repo: &RepoPath, sha: &str) -> Result<CommitDetail, ForgeError> {
        let value = self.object_at(&format!("{}/commits/{}", Self::base(repo), encode_component(sha)))?;
        let commit = commit_from(&value, &mut self.notes)
            .ok_or_else(|| ForgeError::Parse(String::from("the host sent no sha for the commit")))?;
        let listed = value.get("files").and_then(Value::as_array);
        let files: Vec<ChangedFile> = listed
            .map(|l| l.iter().filter_map(|v| changed_file_from(v, &mut self.notes)).collect())
            .unwrap_or_default();
        let files_cut = listed.is_some_and(|l| l.len() >= MAX_COMMIT_FILES);
        Ok(CommitDetail { commit, files, files_cut })
    }

    fn change_commits(&mut self, repo: &RepoPath, number: u64, page: u32) -> Result<Page<Commit>, ForgeError> {
        let (items, has_next) = self.page_of(&format!(
            "{}/pulls/{number}/commits?per_page={PER_PAGE}&page={}",
            Self::base(repo),
            page.max(1)
        ))?;
        let items = items.iter().filter_map(|v| commit_from(v, &mut self.notes)).collect();
        Ok(Page { items, has_next })
    }

    fn commit_count(&mut self, repo: &RepoPath, rev: &str) -> Result<Option<u64>, ForgeError> {
        let reply = self.session.get(&ApiRequest::get(&format!(
            "{}/commits?sha={}&per_page=1&page=1",
            Self::base(repo),
            encode_component(rev)
        )))?;
        let shown = json::<Value>(&reply)?.as_array().map_or(0, Vec::len) as u64;
        let last = reply
            .header("link")
            .and_then(|h| link::parse(h).last)
            .and_then(|url| page_number(&url));
        Ok(Some(last.unwrap_or(shown)))
    }

    fn items(
        &mut self,
        repo: &RepoPath,
        kind: ItemKind,
        filter: &ItemFilter,
        page: u32,
    ) -> Result<Page<Item>, ForgeError> {
        let direction = if filter.ascending { "asc" } else { "desc" };
        let size = self.page_size;
        let base = Self::base(repo);
        let page = page.max(1);
        let request = match kind {
            ItemKind::Issue => {
                let sort = match filter.sort {
                    SortBy::Updated => "updated",
                    SortBy::Created => "created",
                    SortBy::Comments => "comments",
                };
                let mut r = format!(
                    "{base}/issues?state={}&sort={sort}&direction={direction}&per_page={size}&page={page}",
                    state_param(filter.state)
                );
                if !filter.labels.is_empty() {
                    let labels: Vec<String> = filter.labels.iter().map(|l| encode_component(l)).collect();
                    r.push_str(&format!("&labels={}", labels.join(",")));
                }
                if let Some(who) = &filter.assignee {
                    r.push_str(&format!("&assignee={}", encode_component(who)));
                }
                if let Some(who) = &filter.author {
                    r.push_str(&format!("&creator={}", encode_component(who)));
                }
                r
            }
            ItemKind::Change => {
                let sort = match filter.sort {
                    SortBy::Updated => "updated",
                    SortBy::Created => "created",
                    SortBy::Comments => "popularity",
                };
                format!(
                    "{base}/pulls?state={}&sort={sort}&direction={direction}&per_page={size}&page={page}",
                    state_param(filter.state)
                )
            }
        };
        let (raw, has_next) = self.page_of(&request)?;
        let mut items = Vec::new();
        for v in &raw {
            // An entry the host sent in a shape we do not know is left out and counted.
            let Ok(item) = item_from(v, kind, &mut self.notes) else {
                self.notes.add("unreadable items", 0, 1);
                continue;
            };
            // The issues list holds pull requests: an issue view does not show them.
            if kind == ItemKind::Issue && item.kind == ItemKind::Change {
                continue;
            }
            // The pulls list has no label, author or assignee filter: apply them here.
            if kind == ItemKind::Change && !matches_filter(&item, filter) {
                continue;
            }
            items.push(item);
        }
        Ok(Page { items, has_next })
    }

    fn item(&mut self, repo: &RepoPath, kind: ItemKind, number: u64) -> Result<Item, ForgeError> {
        let segment = match kind {
            ItemKind::Issue => "issues",
            ItemKind::Change => "pulls",
        };
        let value = self.object_at(&format!("{}/{segment}/{number}", Self::base(repo)))?;
        item_from(&value, kind, &mut self.notes)
    }

    fn comments(
        &mut self,
        repo: &RepoPath,
        _kind: ItemKind,
        number: u64,
        page: u32,
    ) -> Result<Page<Comment>, ForgeError> {
        // The conversation of a pull request is its issue's comments.
        let size = self.page_size;
        let (items, has_next) = self.page_of(&format!(
            "{}/issues/{number}/comments?per_page={size}&page={}",
            Self::base(repo),
            page.max(1)
        ))?;
        let items = items.iter().filter_map(|v| comment_from(v, &mut self.notes)).collect();
        Ok(Page { items, has_next })
    }

    fn change_files(
        &mut self,
        repo: &RepoPath,
        number: u64,
        page: u32,
    ) -> Result<Page<ChangedFile>, ForgeError> {
        let (items, has_next) = self.page_of(&format!(
            "{}/pulls/{number}/files?per_page=100&page={}",
            Self::base(repo),
            page.max(1)
        ))?;
        let items = items.iter().filter_map(|v| changed_file_from(v, &mut self.notes)).collect();
        Ok(Page { items, has_next })
    }

    fn reviews(&mut self, repo: &RepoPath, number: u64) -> Result<Vec<Review>, ForgeError> {
        let pages = self.session.get_pages(&ApiRequest::get(&format!(
            "{}/pulls/{number}/reviews?per_page=100",
            Self::base(repo)
        )))?;
        Ok(pages.items.iter().filter_map(|v| review_from(v, &mut self.notes)).collect())
    }

    fn threads(&mut self, repo: &RepoPath, number: u64) -> Result<Vec<Thread>, ForgeError> {
        let pages = self.session.get_pages(&ApiRequest::get(&format!(
            "{}/pulls/{number}/comments?per_page=100",
            Self::base(repo)
        )))?;
        let mut threads = threads_from(&pages.items, &mut self.notes);
        // REST does not say whether a thread is resolved. GraphQL does, for a signed-in door; where
        // it cannot be asked the threads keep what REST said.
        if !threads.is_empty() {
            if let Ok(nodes) = crate::github_write::review_threads(&mut self.session, repo, number) {
                crate::github_write::overlay_threads(&mut threads, &nodes);
            }
        }
        Ok(threads)
    }

    fn checks(&mut self, repo: &RepoPath, sha: &str) -> Result<Vec<Check>, ForgeError> {
        let value = self.object_at(&format!(
            "{}/commits/{}/check-runs?per_page=100",
            Self::base(repo),
            encode_component(sha)
        ))?;
        Ok(value
            .get("check_runs")
            .and_then(Value::as_array)
            .map(|l| l.iter().filter_map(check_from).collect())
            .unwrap_or_default())
    }

    fn runs(
        &mut self,
        repo: &RepoPath,
        branch: Option<&str>,
        page: u32,
    ) -> Result<Page<Run>, ForgeError> {
        let mut request = format!(
            "{}/actions/runs?per_page={PER_PAGE}&page={}",
            Self::base(repo),
            page.max(1)
        );
        if let Some(branch) = branch.filter(|b| !b.is_empty()) {
            request.push_str(&format!("&branch={}", encode_component(branch)));
        }
        let reply = self.session.get(&ApiRequest::get(&request))?;
        let has_next = reply.header("link").is_some_and(|h| link::parse(h).next.is_some());
        let value: Value = json(&reply)?;
        let items = value
            .get("workflow_runs")
            .and_then(Value::as_array)
            .map(|l| l.iter().filter_map(run_from).collect())
            .unwrap_or_default();
        Ok(Page { items, has_next })
    }

    fn run_jobs(&mut self, repo: &RepoPath, run_id: &str) -> Result<Vec<Job>, ForgeError> {
        if run_id.is_empty() || !run_id.bytes().all(|b| b.is_ascii_digit()) {
            return Err(ForgeError::Limit(String::from("a run id is a number")));
        }
        let value = self.object_at(&format!(
            "{}/actions/runs/{run_id}/jobs?per_page=100",
            Self::base(repo)
        ))?;
        Ok(value
            .get("jobs")
            .and_then(Value::as_array)
            .map(|l| l.iter().filter_map(job_from).collect())
            .unwrap_or_default())
    }

    fn job_log(&mut self, repo: &RepoPath, job_id: &str) -> Result<JobLog, ForgeError> {
        if job_id.is_empty() || !job_id.bytes().all(|b| b.is_ascii_digit()) {
            return Err(ForgeError::Limit(String::from("a job id is a number")));
        }
        let request = ApiRequest::get(&format!("{}/actions/jobs/{job_id}/logs", Self::base(repo)))
            .with_header("Accept", "application/vnd.github+json")
            .download();
        let reply = self.session.get(&request)?;
        let size = reply.body.len() as u64;
        let truncated = reply.body.len() > MAX_LOG_VIEW;
        let mut bytes = reply.body;
        if truncated {
            self.notes.add("log bytes", MAX_LOG_VIEW as u64, size);
            bytes.truncate(MAX_LOG_VIEW);
        }
        Ok(JobLog {
            text: String::from_utf8_lossy(&bytes).into_owned(),
            truncated,
        })
    }

    fn commented_since(&mut self, repo: &RepoPath, since_ms: i64, page: u32) -> Result<Page<(u64, i64)>, ForgeError> {
        // The conversations and the comments on code: two lists of one shape, read side by side until
        // both end.
        let since = encode_component(&crate::time::format_iso8601_ms(since_ms.max(0)));
        let base = Self::base(repo);
        let mut out = Page::default();
        for (list, key) in [("issues", "issue_url"), ("pulls", "pull_request_url")] {
            let (items, has_next) =
                self.page_of(&format!("{base}/{list}/comments?since={since}&per_page=100&page={}", page.max(1)))?;
            out.has_next |= has_next;
            out.items.extend(
                items
                    .iter()
                    .filter_map(|v| Some((crate::extras::number_in_url(&nonempty(v, key)?)?, when(v, "updated_at")?))),
            );
        }
        Ok(out)
    }

    fn set_page_size(&mut self, entries: u32) {
        self.page_size = entries.clamp(1, 100);
    }

    fn api_file(
        &mut self,
        _repo: &RepoPath,
        url: &str,
        from: u64,
        to: u64,
    ) -> Option<Result<ApiReply, ForgeError>> {
        // The address of a private repository's file wants a browser; the API takes the token and
        // answers with a redirect to a signed address, which the door follows without it.
        let path = self.assets.get(url)?.0.clone();
        Some(self.session.send(&crate::transport::part_request(&path, from, to)))
    }

    fn signed_upload(&mut self, repo: &RepoPath, on: &UploadOn, url: &str) -> Result<Option<String>, ForgeError> {
        // The token opens no upload of a private repository. The texts asked for as HTML carry the
        // same picture under an address that is signed for a few minutes; both hold its uuid.
        let Some(uuid) = url
            .split(['?', '#'])
            .next()
            .and_then(|u| u.rsplit('/').next())
            .filter(|u| u.len() == 36 && u.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-'))
        else {
            return Ok(None);
        };
        let base = Self::base(repo);
        let html = "application/vnd.github.html+json";
        let find = |v: &Value| -> Option<String> {
            let body = text(v, "body_html")?;
            body.match_indices(SIGNED_UPLOADS).find_map(|(at, _)| {
                let link = body.get(at..)?.split(['"', '\'', ' ', '<', '>']).next()?;
                link.contains(uuid).then(|| link.replace("&amp;", "&"))
            })
        };
        let first = match on {
            UploadOn::Item(number) => format!("{base}/issues/{number}"),
            UploadOn::Release(tag) => format!("{base}/releases/tags/{}", encode_component(tag)),
        };
        let first = self.session.send(&ApiRequest::get(&first).with_header("Accept", html).listing())?;
        if let Some(found) = find(&json::<Value>(&first)?) {
            return Ok(Some(found));
        }
        let UploadOn::Item(number) = on else {
            return Ok(None);
        };
        for list in [format!("{base}/issues/{number}/comments"), format!("{base}/pulls/{number}/comments")] {
            for page in 1..=crate::limits::MAX_PAGES {
                let request = ApiRequest::get(&format!("{list}?per_page=100&page={page}")).with_header("Accept", html);
                let reply = match self.session.send(&request.listing()) {
                    Ok(reply) => reply,
                    // An issue has no review comments.
                    Err(ForgeError::NotFound) => break,
                    Err(e) => return Err(e),
                };
                let Value::Array(entries) = json::<Value>(&reply)? else {
                    break;
                };
                if let Some(found) = entries.iter().find_map(find) {
                    return Ok(Some(found));
                }
                if !reply.header("link").is_some_and(|h| link::parse(h).next.is_some()) {
                    break;
                }
            }
        }
        Ok(None)
    }

    fn file_version(&self, url: &str) -> Option<String> {
        self.assets.get(url).map(|(_, version)| version.clone())
    }

    fn notes(&self) -> Notes {
        let mut all = self.notes.clone();
        all.0.extend(self.session.notes().0.iter().cloned());
        all
    }

    fn rate(&self) -> RateState {
        self.session.rate().clone()
    }

    fn writer(&mut self) -> Option<&mut dyn crate::write::Writer> {
        Some(self)
    }

    fn extras(&mut self) -> Option<&mut dyn crate::extras::Extras> {
        Some(self)
    }

    fn ssh_keys(&mut self) -> Option<&mut dyn crate::ssh_keys::SshKeys> {
        Some(self)
    }
}

/// The `page` parameter of a list URL (`...?per_page=1&page=412`).
#[must_use]
pub fn page_number(url: &str) -> Option<u64> {
    let query = url.split_once('?')?.1;
    query
        .split('&')
        .find_map(|pair| pair.strip_prefix("page="))
        .and_then(|n| n.parse().ok())
}

/// The filters the pulls list cannot apply itself.
pub(crate) fn matches_filter(item: &Item, filter: &ItemFilter) -> bool {
    let has_labels = filter
        .labels
        .iter()
        .all(|wanted| item.labels.iter().any(|l| l.name.eq_ignore_ascii_case(wanted)));
    let by_author = filter.author.as_ref().is_none_or(|who| {
        item.author.as_ref().is_some_and(|a| a.login.eq_ignore_ascii_case(who))
    });
    let by_assignee = filter.assignee.as_ref().is_none_or(|who| {
        item.assignees.iter().any(|a| a.login.eq_ignore_ascii_case(who))
    });
    has_labels && by_author && by_assignee
}

/// Builds a [`Stage`] list for a GitHub run: one implicit stage holding all jobs.
#[must_use]
pub fn single_stage(jobs: Vec<Job>) -> Vec<Stage> {
    if jobs.is_empty() {
        Vec::new()
    } else {
        vec![Stage {
            name: String::new(),
            jobs,
        }]
    }
}

#[cfg(test)]
#[path = "github_test.rs"]
mod github_test;

#[cfg(test)]
#[path = "github_commit_test.rs"]
mod github_commit_test;
