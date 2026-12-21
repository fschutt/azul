//! The GitLab REST API (v4) as a [`Provider`]: the paths it asks and the mapping of what comes back
//! to the neutral model, next to [`crate::github`]. The mapping functions are plain functions of
//! JSON; the provider only chooses the path and the page.
//!
//! Facts used (GitLab REST, read from its documentation, 2026-12-09, not guessed):
//! - A project is named by its numeric id or by its full path as ONE URL-encoded segment
//!   (`acme%2Fpayments-api`; a project in a subgroup is `group%2Fsub%2Fproject`).
//! - Lists take `per_page` and `page`. The `Link` header says whether a `next` follows.
//! - Issues and merge requests have an `iid` that counts per project and per kind: issue `#12` and
//!   merge request `!12` are two items. A merge request is `opened`, `closed`, `merged` or
//!   `locked`; the `closed` filter does not hold merged ones.
//! - The notes of an item are its conversation, system notes included (`system: true`). The
//!   discussions of a merge request group notes; a discussion whose first note is a `DiffNote` is a
//!   code thread, with a `position` of base, start and head commit, paths and lines. A resolvable
//!   note has `resolved`.
//! - Approvals: `approved_by[]` with the user and `approved_at`; `approvals_required` is only
//!   there on the paid editions.
//! - Commits have no user, only names; the commits API sends no total count (no `X-Total`).
//! - A diff entry has `old_path`, `new_path`, `new_file`, `renamed_file`, `deleted_file` and the
//!   hunks in `diff`, no counts of added or removed lines.
//! - The trace of a job is text with ANSI colours and `section_start:` / `section_end:` markers.
//!
//! What GitLab cannot say stays `None` (never a made-up value): the number of commits of a merge
//! request, the lines added and removed, the programming language of a project, whether a code
//! thread is outdated, who reacted. A list cannot be sorted by the number of comments; that sort
//! falls back to the time of the last update.

use std::collections::BTreeMap;

use serde_json::Value;

use crate::error::ForgeError;
use crate::filelinks::{self, FileUse};
use crate::github::{capped, count, flag, id_text, nonempty, number, parse_err, text, when};
use crate::http::{json, RateState, Session};
use crate::limits::{cap_text, Notes, MAX_BODY_LEN, MAX_TITLE_LEN};
use crate::link;
use crate::model::{
    display_ref, Anchor, Approvals, Asset, BranchEnd, ChangeInfo, Check, CheckState, Comment,
    Commit, ForgeKind, Item, ItemKind, ItemState, Job, Label, MergeMethod, MergeState, Milestone,
    Permissions, Reactions, RefEntry, RefKind, Release, Repo, Review, ReviewState, Run, RunKind,
    Side, Thread, TreeEntry, TreeKind, User,
};
use crate::provider::{
    ChangedFile, CommitDetail, FileContent, FileStatus, ItemFilter, JobLog, Page, Provider,
    RepoPath, SortBy, StateFilter, MAX_COMMIT_FILES,
};
use crate::transport::{ApiReply, ApiRequest, TransportKind};
use crate::urlenc::encode_component;

/// Items per page of a list the views show.
pub const PER_PAGE: u32 = 30;
/// A file longer than this is cut when it is read for a view (2 MiB).
pub const MAX_FILE_VIEW: usize = 2 * 1024 * 1024;
/// The most bytes of a job's log one view keeps.
pub const MAX_LOG_VIEW: usize = 1024 * 1024;
/// A diff longer than this is cut per file (256 KiB).
pub const MAX_PATCH: usize = 256 * 1024;
/// Pages of commits of one merge request that are read (100 each).
pub const MAX_CHANGE_COMMIT_PAGES: u32 = 10;
/// Pages of files of one commit that are read (100 each; the views show at most
/// [`MAX_COMMIT_FILES`]).
const COMMIT_FILE_PAGES: u32 = 3;

// ---------------------------------------------------------------- small readers of JSON

fn array<'a>(v: &'a Value, key: &str) -> &'a [Value] {
    v.get(key)
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice)
}

fn present<'a>(v: &'a Value, key: &str) -> Option<&'a Value> {
    v.get(key).filter(|x| !x.is_null())
}

fn level(v: &Value) -> u64 {
    ["project_access", "group_access"]
        .iter()
        .filter_map(|k| v.get(k).and_then(|a| number(a, "access_level")))
        .max()
        .unwrap_or(0)
}

// ---------------------------------------------------------------- mapping

/// A user or bot (`username`, `id`, `name`, `avatar_url`). `None` for a ghost (null).
#[must_use]
pub fn user_from(v: &Value) -> Option<User> {
    let login = nonempty(v, "username")?;
    // Project and group access tokens are users named `project_<id>_bot_<random>`.
    let named_bot =
        (login.starts_with("project_") || login.starts_with("group_")) && login.contains("_bot");
    Some(User {
        bot: flag(v, "bot") || named_bot,
        login,
        id: id_text(v, "id"),
        name: nonempty(v, "name"),
        avatar_url: nonempty(v, "avatar_url"),
    })
}

fn users_from(v: &Value, key: &str) -> Vec<User> {
    array(v, key).iter().filter_map(user_from).collect()
}

fn label_from(v: &Value) -> Option<Label> {
    match v {
        Value::String(name) if !name.is_empty() => Some(Label {
            name: name.clone(),
            ..Label::default()
        }),
        Value::Object(_) => Some(Label {
            name: nonempty(v, "name")?,
            color: nonempty(v, "color").map(|c| c.trim_start_matches('#').to_string()),
            description: nonempty(v, "description"),
        }),
        _ => None,
    }
}

/// GitLab keeps up and down votes as counts on the item.
fn reactions_from(v: &Value) -> Reactions {
    let mut counts = BTreeMap::new();
    for (key, name) in [("upvotes", "+1"), ("downvotes", "-1")] {
        let n = count(v, key);
        if n > 0 {
            counts.insert(name.to_string(), n);
        }
    }
    Reactions { counts }
}

/// A project.
///
/// # Errors
///
/// [`ForgeError::Parse`] for an answer with no path.
pub fn repo_from(v: &Value, host: &str, notes: &mut Notes) -> Result<Repo, ForgeError> {
    let full = nonempty(v, "path_with_namespace");
    let name = nonempty(v, "path")
        .or_else(|| {
            full.as_deref()
                .and_then(|f| f.rsplit_once('/').map(|(_, n)| n.to_string()))
        })
        .ok_or_else(|| parse_err("project path"))?;
    let owner = v
        .get("namespace")
        .and_then(|n| nonempty(n, "full_path"))
        .or_else(|| {
            full.as_deref()
                .and_then(|f| f.rsplit_once('/').map(|(o, _)| o.to_string()))
        })
        .ok_or_else(|| parse_err("project namespace"))?;
    let access = v.get("permissions").map_or(0, level);
    Ok(Repo {
        host: host.to_string(),
        owner,
        name,
        description: capped(
            notes,
            "a description",
            &text(v, "description").unwrap_or_default(),
            MAX_TITLE_LEN,
        ),
        default_branch: text(v, "default_branch").unwrap_or_default(),
        // `internal` is visible to every signed-in user and to nobody else: not public.
        private: text(v, "visibility").is_some_and(|s| s != "public"),
        archived: flag(v, "archived"),
        fork: present(v, "forked_from_project").is_some(),
        url: text(v, "web_url").unwrap_or_default(),
        clone_https: text(v, "http_url_to_repo").unwrap_or_default(),
        clone_ssh: text(v, "ssh_url_to_repo").unwrap_or_default(),
        stars: count(v, "star_count"),
        forks: count(v, "forks_count"),
        open_issues: count(v, "open_issues_count"),
        topics: array(v, "topics")
            .iter()
            .filter_map(|t| t.as_str().map(str::to_string))
            .collect(),
        license: v
            .get("license")
            .and_then(|l| nonempty(l, "name").or_else(|| nonempty(l, "nickname"))),
        // A project has no main language in the project record.
        language: None,
        updated_at: when(v, "last_activity_at"),
        permissions: Permissions {
            admin: access >= 40,
            push: access >= 30,
            pull: true,
        },
    })
}

/// A branch or tag of `branches` / `tags`.
#[must_use]
pub fn ref_from(v: &Value, kind: RefKind) -> Option<RefEntry> {
    Some(RefEntry {
        name: nonempty(v, "name")?,
        kind,
        sha: v
            .get("commit")
            .and_then(|c| nonempty(c, "id"))
            .unwrap_or_default(),
        protected: flag(v, "protected"),
    })
}

/// An entry of a folder listing.
#[must_use]
pub fn tree_entry_from(v: &Value) -> Option<TreeEntry> {
    let kind = match text(v, "type")?.as_str() {
        "tree" => TreeKind::Dir,
        "blob" if text(v, "mode").as_deref() == Some("120000") => TreeKind::Symlink,
        "blob" => TreeKind::File,
        "commit" => TreeKind::Submodule,
        _ => return None,
    };
    Some(TreeEntry {
        path: nonempty(v, "path")?,
        kind,
        sha: text(v, "id").unwrap_or_default(),
        // The folder listing has no sizes.
        size: None,
    })
}

/// A commit of `commits`.
pub fn commit_from(v: &Value, notes: &mut Notes) -> Option<Commit> {
    let sha = nonempty(v, "id")?;
    let message = text(v, "message")
        .or_else(|| text(v, "title"))
        .unwrap_or_default();
    Some(Commit {
        sha,
        message: capped(notes, "a commit message", &message, MAX_BODY_LEN),
        // GitLab names the author of a commit, it does not link an account.
        author: None,
        author_name: text(v, "author_name").unwrap_or_default(),
        committed_at: when(v, "committed_date")
            .or_else(|| when(v, "authored_date"))
            .or_else(|| when(v, "created_at"))
            .unwrap_or(0),
        parents: array(v, "parent_ids")
            .iter()
            .filter_map(|p| p.as_str().map(str::to_string))
            .collect(),
        url: text(v, "web_url").unwrap_or_default(),
    })
}

/// A release.
#[must_use]
pub fn release_from(v: &Value, notes: &mut Notes) -> Option<Release> {
    let assets = v
        .get("assets")
        .map(|a| array(a, "links"))
        .unwrap_or_default();
    Some(Release {
        tag: nonempty(v, "tag_name")?,
        name: text(v, "name").unwrap_or_default(),
        body: capped(
            notes,
            "release notes",
            &text(v, "description").unwrap_or_default(),
            MAX_BODY_LEN,
        ),
        draft: false,
        prerelease: flag(v, "upcoming_release"),
        created_at: when(v, "created_at"),
        published_at: when(v, "released_at"),
        url: v
            .get("_links")
            .and_then(|l| text(l, "self"))
            .unwrap_or_default(),
        assets: assets
            .iter()
            .filter_map(|a| {
                Some(Asset {
                    name: nonempty(a, "name")?,
                    // A release link has no size.
                    size: 0,
                    url: nonempty(a, "direct_asset_url")
                        .or_else(|| nonempty(a, "url"))
                        .unwrap_or_default(),
                })
            })
            .collect(),
    })
}

fn merge_state(v: &Value) -> MergeState {
    if flag(v, "draft") || flag(v, "work_in_progress") {
        return MergeState::Draft;
    }
    match text(v, "detailed_merge_status").as_deref() {
        Some("mergeable") => MergeState::Clean,
        Some("conflict") => MergeState::Conflicts,
        Some("need_rebase") => MergeState::Behind,
        Some("ci_must_pass" | "status_checks_must_pass") => MergeState::ChecksFailing,
        Some("draft_status") => MergeState::Draft,
        Some(
            "not_approved"
            | "requested_changes"
            | "discussions_not_resolved"
            | "ci_still_running"
            | "merge_request_blocked"
            | "not_open"
            | "locked_paths"
            | "locked_lfs_files"
            | "title_regex"
            | "jira_association_missing",
        ) => MergeState::Blocked,
        Some(_) => MergeState::Unknown,
        None => match text(v, "merge_status").as_deref() {
            Some("can_be_merged") => MergeState::Clean,
            Some("cannot_be_merged") => MergeState::Conflicts,
            _ => MergeState::Unknown,
        },
    }
}

/// `changes_count` is text, and `"1000+"` when there are more.
fn changed_files_of(v: &Value) -> Option<u32> {
    let raw = match v.get("changes_count")? {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => return None,
    };
    let digits: String = raw.chars().take_while(char::is_ascii_digit).collect();
    digits.parse().ok()
}

fn change_from(v: &Value) -> ChangeInfo {
    let refs = v.get("diff_refs").cloned().unwrap_or(Value::Null);
    let source_project = id_text(v, "source_project_id");
    let target_project = id_text(v, "target_project_id");
    // A branch of another project is a fork: the project's id is all the list says of it.
    let head_repo = match (&source_project, &target_project) {
        (Some(s), Some(t)) if s != t => Some(format!("project {s}")),
        _ => None,
    };
    let merged_by = v
        .get("merge_user")
        .filter(|u| !u.is_null())
        .or_else(|| v.get("merged_by"))
        .and_then(user_from);
    let auto = flag(v, "merge_when_pipeline_succeeds") || flag(v, "auto_merge_enabled");
    ChangeInfo {
        draft: flag(v, "draft") || flag(v, "work_in_progress"),
        head: BranchEnd {
            name: text(v, "source_branch").unwrap_or_default(),
            sha: text(v, "sha")
                .or_else(|| text(&refs, "head_sha"))
                .unwrap_or_default(),
            repo: head_repo,
        },
        base: BranchEnd {
            name: text(v, "target_branch").unwrap_or_default(),
            sha: text(&refs, "base_sha").unwrap_or_default(),
            repo: None,
        },
        mergeable: if text(v, "state").as_deref() == Some("opened")
            && v.get("has_conflicts").is_some()
        {
            Some(!flag(v, "has_conflicts"))
        } else {
            None
        },
        merge_state: merge_state(v),
        // GitLab sends no counts of added and removed lines, and no commit count, with a merge
        // request.
        additions: None,
        deletions: None,
        changed_files: changed_files_of(v),
        commits: None,
        requested_reviewers: users_from(v, "reviewers"),
        reviews: Vec::new(),
        approvals: Approvals::default(),
        auto_merge: auto.then(|| {
            if flag(v, "squash") {
                MergeMethod::Squash
            } else {
                MergeMethod::Merge
            }
        }),
        merged_by,
    }
}

/// An issue or a merge request: the shape of the list and of the single item.
///
/// # Errors
///
/// [`ForgeError::Parse`] for an entry with no `iid` or no dates.
pub fn item_from(v: &Value, kind: ItemKind, notes: &mut Notes) -> Result<Item, ForgeError> {
    let iid = number(v, "iid").ok_or_else(|| parse_err("item number"))?;
    let state = match text(v, "state").as_deref() {
        Some("merged") => ItemState::Merged,
        Some("closed") => ItemState::Closed,
        _ => ItemState::Open,
    };
    let created_at = when(v, "created_at").ok_or_else(|| parse_err("creation date"))?;
    let mut extra = BTreeMap::new();
    if let Some(issue_type) = nonempty(v, "issue_type").filter(|t| t != "issue") {
        extra.insert(String::from("issue_type"), Value::String(issue_type));
    }
    let assignees = {
        let list = users_from(v, "assignees");
        if list.is_empty() {
            v.get("assignee").and_then(user_from).into_iter().collect()
        } else {
            list
        }
    };
    Ok(Item {
        kind,
        number: iid,
        display_ref: display_ref(ForgeKind::Gitlab, kind, iid),
        title: capped(
            notes,
            "a title",
            &text(v, "title").unwrap_or_default(),
            MAX_TITLE_LEN,
        ),
        state,
        author: v.get("author").and_then(user_from),
        labels: array(v, "labels").iter().filter_map(label_from).collect(),
        assignees,
        milestone: present(v, "milestone").map(|m| Milestone {
            title: text(m, "title").unwrap_or_default(),
            number: number(m, "iid"),
            // A bare date reads as midnight UTC.
            due_on: when(m, "due_date"),
            open: text(m, "state").as_deref() != Some("closed"),
        }),
        created_at,
        updated_at: when(v, "updated_at").unwrap_or(created_at),
        closed_at: when(v, "closed_at").or_else(|| when(v, "merged_at")),
        body: capped(
            notes,
            "a text",
            &text(v, "description").unwrap_or_default(),
            MAX_BODY_LEN,
        ),
        comment_count: count(v, "user_notes_count"),
        locked: flag(v, "discussion_locked"),
        url: text(v, "web_url").unwrap_or_default(),
        reactions: reactions_from(v),
        change: (kind == ItemKind::Change).then(|| change_from(v)),
        extra,
    })
}

/// A note of an item or a merge request discussion.
#[must_use]
pub fn comment_from(v: &Value, notes: &mut Notes) -> Option<Comment> {
    let created_at = when(v, "created_at")?;
    Some(Comment {
        id: id_text(v, "id")?,
        author: v.get("author").and_then(user_from),
        body: capped(
            notes,
            "a comment",
            &text(v, "body").unwrap_or_default(),
            MAX_BODY_LEN,
        ),
        created_at,
        updated_at: when(v, "updated_at").unwrap_or(created_at),
        reactions: Reactions::default(),
        in_reply_to: None,
        url: None,
        extra: BTreeMap::new(),
    })
}

/// Whether a note is part of the conversation: written by a person, and no comment on code (those
/// are the threads of a merge request).
fn is_conversation(v: &Value) -> bool {
    !flag(v, "system") && text(v, "type").as_deref() != Some("DiffNote")
}

/// An approval as a review. The time comes from `approved_at`.
#[must_use]
pub fn approval_from(v: &Value) -> Option<Review> {
    let user = v.get("user").and_then(user_from)?;
    let id = format!("approval-{}", user.id.as_deref().unwrap_or(&user.login));
    Some(Review::from_approval(
        &id,
        user,
        when(v, "approved_at"),
        v.clone(),
    ))
}

/// A reviewer who asked for changes (GitLab's reviewer state `requested_changes`), when the host
/// says so. The record stays in `extra`.
#[must_use]
pub fn requested_changes_from(v: &Value) -> Option<Review> {
    if text(v, "state").as_deref() != Some("requested_changes") {
        return None;
    }
    let user = user_from(v)?;
    let mut extra = BTreeMap::new();
    extra.insert(String::from("gitlab_reviewer"), v.clone());
    Some(Review {
        id: format!(
            "requested-changes-{}",
            user.id.as_deref().unwrap_or(&user.login)
        ),
        author: Some(user),
        state: ReviewState::ChangesRequested,
        body: String::new(),
        submitted_at: None,
        commit: None,
        extra,
    })
}

fn line_of(v: &Value, side: Side) -> Option<u32> {
    let key = if side == Side::New {
        "new_line"
    } else {
        "old_line"
    };
    number(v, key).map(|n| u32::try_from(n).unwrap_or(u32::MAX))
}

/// A diff note's `position` as an anchor.
#[must_use]
pub fn anchor_from(p: &Value) -> Option<Anchor> {
    let path = nonempty(p, "new_path").or_else(|| nonempty(p, "old_path"))?;
    // A line that exists in the new file is a new line; a removed line has only the old number.
    let side = if number(p, "new_line").is_some() {
        Side::New
    } else {
        Side::Old
    };
    let end = line_of(p, side);
    let start = p
        .get("line_range")
        .and_then(|r| r.get("start"))
        .and_then(|s| line_of(s, side))
        .or(end);
    Some(Anchor {
        commit: text(p, "head_sha").unwrap_or_default(),
        path,
        side,
        start_line: start,
        end_line: end,
        context: Vec::new(),
    })
}

/// The discussions of a merge request: the ones whose first note is on code become threads. A
/// thread is resolved when every resolvable note in it is. GitLab does not say whether a thread
/// is outdated.
#[must_use]
pub fn threads_from(list: &[Value], notes: &mut Notes) -> Vec<Thread> {
    let mut threads = Vec::new();
    for d in list {
        let all = array(d, "notes");
        let Some(first) = all.first() else { continue };
        let position = present(first, "position");
        if text(first, "type").as_deref() != Some("DiffNote") && position.is_none() {
            continue;
        }
        let Some(id) = id_text(d, "id") else { continue };
        let anchor = position.and_then(anchor_from);
        let origin = present(first, "original_position")
            .and_then(anchor_from)
            .or_else(|| anchor.clone());
        let resolvable: Vec<&Value> = all.iter().filter(|n| flag(n, "resolvable")).collect();
        let resolved =
            (!resolvable.is_empty()).then(|| resolvable.iter().all(|n| flag(n, "resolved")));
        let mut comments: Vec<Comment> = all
            .iter()
            .filter(|n| !flag(n, "system"))
            .filter_map(|n| comment_from(n, notes))
            .collect();
        comments.sort_by_key(|c| c.created_at);
        threads.push(Thread {
            id,
            anchor,
            origin,
            resolved,
            outdated: None,
            comments,
        });
    }
    threads
}

/// The state of a commit status, a job or a pipeline.
#[must_use]
pub fn check_state(status: &str) -> CheckState {
    match status {
        "created"
        | "pending"
        | "waiting_for_resource"
        | "preparing"
        | "waiting_for_callback"
        | "scheduled" => CheckState::Queued,
        "running" | "canceling" => CheckState::InProgress,
        "success" => CheckState::Success,
        "failed" => CheckState::Failure,
        "canceled" | "cancelled" => CheckState::Cancelled,
        "skipped" => CheckState::Skipped,
        "manual" => CheckState::ActionRequired,
        _ => CheckState::Neutral,
    }
}

fn state_of(v: &Value) -> CheckState {
    text(v, "status").map_or(CheckState::Neutral, |s| check_state(&s))
}

/// A commit status (a job of a pipeline, or an external status).
#[must_use]
pub fn check_from(v: &Value) -> Option<Check> {
    Some(Check {
        name: nonempty(v, "name")?,
        state: state_of(v),
        url: nonempty(v, "target_url"),
        started_at: when(v, "started_at"),
        completed_at: when(v, "finished_at"),
        summary: nonempty(v, "description").map(|s| cap_text(&s, 2000).0),
    })
}

/// A pipeline.
#[must_use]
pub fn run_from(v: &Value) -> Option<Run> {
    let created_at = when(v, "created_at")?;
    let reference = nonempty(v, "ref");
    Some(Run {
        id: id_text(v, "id")?,
        kind: RunKind::Pipeline,
        // The name the project gave it (`workflow:name`), else the branch or tag it ran for.
        name: nonempty(v, "name")
            .or_else(|| reference.clone())
            .unwrap_or_default(),
        number: number(v, "iid"),
        state: state_of(v),
        branch: reference,
        sha: nonempty(v, "sha"),
        event: text(v, "source").unwrap_or_default(),
        actor: v.get("user").and_then(user_from),
        created_at,
        started_at: when(v, "started_at"),
        updated_at: when(v, "updated_at").unwrap_or(created_at),
        url: nonempty(v, "web_url"),
        stages: Vec::new(),
        extra: BTreeMap::new(),
    })
}

/// A job. GitLab jobs have no steps; the stage is kept.
#[must_use]
pub fn job_from(v: &Value) -> Option<Job> {
    Some(Job {
        id: id_text(v, "id")?,
        name: nonempty(v, "name")?,
        state: state_of(v),
        started_at: when(v, "started_at"),
        completed_at: when(v, "finished_at"),
        url: nonempty(v, "web_url"),
        runner: v.get("runner").and_then(|r| nonempty(r, "description")),
        steps: Vec::new(),
        stage: nonempty(v, "stage"),
    })
}

/// The lines added and removed in the hunks of a diff.
fn count_lines(diff: &str) -> (u32, u32) {
    let (mut added, mut removed) = (0u32, 0u32);
    for line in diff.lines() {
        if line.starts_with('+') {
            added = added.saturating_add(1);
        } else if line.starts_with('-') {
            removed = removed.saturating_add(1);
        }
    }
    (added, removed)
}

/// A file of a diff.
#[must_use]
pub fn changed_file_from(v: &Value, notes: &mut Notes) -> Option<ChangedFile> {
    let path = nonempty(v, "new_path").or_else(|| nonempty(v, "old_path"))?;
    let renamed = flag(v, "renamed_file");
    let status = if flag(v, "new_file") {
        FileStatus::Added
    } else if flag(v, "deleted_file") {
        FileStatus::Removed
    } else if renamed {
        FileStatus::Renamed
    } else {
        FileStatus::Modified
    };
    // A diff the host left out (`collapsed`, `too_large`) has no hunks to show or to count.
    let left_out = flag(v, "collapsed") || flag(v, "too_large");
    let diff = text(v, "diff").filter(|d| !d.is_empty() && !left_out);
    let (additions, deletions) = diff.as_deref().map_or((0, 0), count_lines);
    Some(ChangedFile {
        old_path: nonempty(v, "old_path").filter(|old| renamed && *old != path),
        path,
        status,
        additions,
        deletions,
        patch: diff.map(|d| capped(notes, "a diff", &d, MAX_PATCH)),
    })
}

/// A job's trace as the log viewer reads a log: no colours, and a section is a group.
///
/// GitLab writes `section_start:<time>:<name>` then a carriage return and an erase-line escape,
/// then the title; `section_end:<time>:<name>` closes it. The viewer folds `##[group]` and
/// `##[endgroup]` lines, so the sections become those.
#[must_use]
pub fn clean_trace(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for piece in raw.lines() {
        // A line can hold several carriage-return rewrites; the last text stands, but section
        // markers must be seen first.
        let mut markers = Vec::new();
        let mut shown = String::new();
        for part in piece.split('\r') {
            let part = strip_escapes(part);
            if let Some(rest) = part.strip_prefix("section_start:") {
                // `<time>:<name>`, and the name can carry options (`name[collapsed=true]`).
                let name = rest.split_once(':').map_or("", |(_, n)| n);
                let name = name.split('[').next().unwrap_or_default();
                markers.push(format!("##[group]{name}"));
            } else if part.starts_with("section_end:") {
                markers.push(String::from("##[endgroup]"));
            } else if !part.is_empty() {
                shown = part;
            }
        }
        // The title of a section follows its marker on the same line.
        match (markers.as_slice(), shown.is_empty()) {
            ([], _) => {
                out.push_str(&shown);
                out.push('\n');
            }
            ([group, ..], false) if group.starts_with("##[group]") => {
                out.push_str("##[group]");
                out.push_str(&shown);
                out.push('\n');
            }
            _ => {
                for marker in &markers {
                    out.push_str(marker);
                    out.push('\n');
                }
                if !shown.is_empty() {
                    out.push_str(&shown);
                    out.push('\n');
                }
            }
        }
    }
    out
}

/// `text` without ANSI escape sequences (`ESC [ ... letter`).
fn strip_escapes(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\u{1b}' {
            out.push(c);
            continue;
        }
        if chars.peek() == Some(&'[') {
            chars.next();
            for next in chars.by_ref() {
                if next.is_ascii_alphabetic() {
                    break;
                }
            }
        }
    }
    out
}

// ---------------------------------------------------------------- the provider

/// GitLab (gitlab.com or a self-hosted instance) through one [`Session`].
pub struct GitlabProvider {
    session: Session,
    host: String,
    notes: Notes,
    /// Entries of a page of items, comments and releases.
    page_size: u32,
    /// The number of the project asked for last ([`Self::project_id`]).
    project: Option<(RepoPath, String)>,
    /// The id of each release link of the pages that were read, by address.
    assets: BTreeMap<String, String>,
    /// The address a release link was made with, by the one the website gives it. The website answers
    /// with a page to click on when that is another host.
    behind: BTreeMap<String, String>,
}

impl GitlabProvider {
    /// A provider that asks through `session`; `host` is the name the account is known by.
    #[must_use]
    pub fn new(session: Session, host: &str) -> Self {
        GitlabProvider {
            session,
            host: host.to_string(),
            notes: Notes::default(),
            page_size: PER_PAGE,
            project: None,
            assets: BTreeMap::new(),
            behind: BTreeMap::new(),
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

    /// `projects/<owner%2Fname>`: the project path is one segment, the slashes encoded.
    /// The API path of an upload or a package file of THIS project; `None` for any other address.
    /// Anybody can write a link: one that names another project, or another call of the API, must
    /// not be opened with the person's token and end in a copy that others read.
    fn file_path(&mut self, repo: &RepoPath, url: &str) -> Option<String> {
        let host = self.host.clone();
        let place = filelinks::place_of(ForgeKind::Gitlab, &host, repo, url, FileUse::Attachment);
        if let Some(place) = place {
            // `<project>/uploads/<secret>/<name>` and `-/project/<id>/uploads/<secret>/<name>`.
            let (_, tail) = place.path.split_once("/uploads/")?;
            let (secret, name) = tail.split_once('/')?;
            let known = secret.len() >= 32 && secret.bytes().all(|b| b.is_ascii_hexdigit()) && !name.contains('/');
            return known.then(|| format!("{}/uploads/{secret}/{name}", Self::base(repo)));
        }
        let path = self.session.root().relative_of(url.split('#').next()?)?;
        let (project, tail) = path.strip_prefix("projects/")?.split_once('/')?;
        // `glab` follows a redirect wherever it leads, and a release link leads where a maintainer says.
        let sent_on = tail.starts_with("releases/") && self.session.kind() == TransportKind::Cli;
        let kept = !sent_on && ["packages/generic/", "jobs/", "releases/"].iter().any(|k| tail.starts_with(k));
        // As a server or a proxy before it reads the path: `.%2e` is `..` too.
        let climbs = tail.split(['/', '?']).any(|part| {
            let seen = crate::urlenc::decode(part);
            seen.contains('\\') || seen.split('/').any(|x| x == "." || x == "..")
        });
        if !kept || climbs {
            return None;
        }
        let own = project.eq_ignore_ascii_case(&encode_component(&repo.full()))
            || self.project_id(repo).is_some_and(|id| id == project);
        own.then_some(path)
    }

    /// The number of the project, asked once.
    fn project_id(&mut self, repo: &RepoPath) -> Option<String> {
        if let Some((known, id)) = &self.project {
            if known == repo {
                return Some(id.clone());
            }
        }
        let reply = self.session.get(&ApiRequest::get(&Self::base(repo))).ok()?;
        let id = id_text(&json::<Value>(&reply).ok()?, "id")?;
        self.project = Some((repo.clone(), id.clone()));
        Some(id)
    }

    pub(crate) fn base(repo: &RepoPath) -> String {
        format!(
            "projects/{}",
            encode_component(&format!("{}/{}", repo.owner, repo.name))
        )
    }

    /// One page of a list as JSON array items, and whether another follows.
    fn page_of(&mut self, path: &str) -> Result<(Vec<Value>, bool), ForgeError> {
        let reply = self.session.get(&ApiRequest::get(path).listing())?;
        let has_next = reply
            .header("link")
            .is_some_and(|h| link::parse(h).next.is_some())
            || reply
                .header("x-next-page")
                .is_some_and(|n| !n.trim().is_empty());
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

    fn all_of(&mut self, path: &str) -> Result<Vec<Value>, ForgeError> {
        Ok(self.session.get_pages(&ApiRequest::get(path).listing())?.items)
    }

    fn items_page(
        &mut self,
        repo: &RepoPath,
        kind: ItemKind,
        filter: &ItemFilter,
        state: &str,
        page: u32,
    ) -> Result<(Vec<Item>, bool), ForgeError> {
        let segment = match kind {
            ItemKind::Issue => "issues",
            ItemKind::Change => "merge_requests",
        };
        // GitLab cannot sort by the number of comments: that sort reads as the last update.
        let order = match filter.sort {
            SortBy::Created => "created_at",
            SortBy::Updated | SortBy::Comments => "updated_at",
        };
        let direction = if filter.ascending { "asc" } else { "desc" };
        let size = self.page_size;
        let mut request = format!(
            "{}/{segment}?state={state}&order_by={order}&sort={direction}&per_page={size}&page={}&with_labels_details=true",
            Self::base(repo),
            page.max(1)
        );
        if !filter.labels.is_empty() {
            let labels: Vec<String> = filter.labels.iter().map(|l| encode_component(l)).collect();
            request.push_str(&format!("&labels={}", labels.join(",")));
        }
        if let Some(who) = &filter.assignee {
            request.push_str(&format!("&assignee_username={}", encode_component(who)));
        }
        if let Some(who) = &filter.author {
            request.push_str(&format!("&author_username={}", encode_component(who)));
        }
        let (raw, has_next) = self.page_of(&request)?;
        let mut items = Vec::new();
        for v in &raw {
            match item_from(v, kind, &mut self.notes) {
                Ok(item) => items.push(item),
                // An entry in a shape we do not know is left out and counted.
                Err(_) => self.notes.add("unreadable items", 0, 1),
            }
        }
        Ok((items, has_next))
    }

    fn approvals(&mut self, repo: &RepoPath, iid: u64) -> Result<Value, ForgeError> {
        self.object_at(&format!(
            "{}/merge_requests/{iid}/approvals",
            Self::base(repo)
        ))
    }
}

/// The state value GitLab's issue and merge request lists take.
fn state_param(state: StateFilter) -> &'static str {
    match state {
        StateFilter::Open => "opened",
        StateFilter::Closed => "closed",
        StateFilter::All => "all",
    }
}

fn digits(id: &str) -> bool {
    !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit())
}

fn page_number(url: &str) -> Option<u64> {
    crate::github::page_number(url)
}

impl Provider for GitlabProvider {
    fn repo(&mut self, repo: &RepoPath) -> Result<Repo, ForgeError> {
        let value = self.object_at(&Self::base(repo))?;
        repo_from(&value, &self.host, &mut self.notes)
    }

    fn refs(&mut self, repo: &RepoPath) -> Result<Vec<RefEntry>, ForgeError> {
        let base = Self::base(repo);
        let mut out = Vec::new();
        for (path, kind) in [("branches", RefKind::Branch), ("tags", RefKind::Tag)] {
            let list = self.all_of(&format!("{base}/repository/{path}?per_page=100"))?;
            out.extend(list.iter().filter_map(|v| ref_from(v, kind)));
        }
        Ok(out)
    }

    fn tree(
        &mut self,
        repo: &RepoPath,
        rev: &str,
        path: &str,
    ) -> Result<Vec<TreeEntry>, ForgeError> {
        let mut request = format!(
            "{}/repository/tree?ref={}&per_page=100",
            Self::base(repo),
            encode_component(rev)
        );
        let path = path.trim_matches('/');
        if !path.is_empty() {
            request.push_str(&format!("&path={}", encode_component(path)));
        }
        let list = self.all_of(&request)?;
        Ok(list.iter().filter_map(tree_entry_from).collect())
    }

    fn file(&mut self, repo: &RepoPath, rev: &str, path: &str) -> Result<FileContent, ForgeError> {
        let request = ApiRequest::get(&format!(
            "{}/repository/files/{}/raw?ref={}",
            Self::base(repo),
            encode_component(path.trim_matches('/')),
            encode_component(rev)
        ))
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

    /// GitLab sends percentages (`"Go": 82.0`), not bytes. They are returned as hundredths of a
    /// percent, so the shares of the Code tab come out the same as on GitHub.
    fn languages(&mut self, repo: &RepoPath) -> Result<Vec<(String, u64)>, ForgeError> {
        let value = self.object_at(&format!("{}/languages", Self::base(repo)))?;
        let mut out: Vec<(String, u64)> = value
            .as_object()
            .map(|o| {
                o.iter()
                    .filter_map(|(k, v)| {
                        let percent = v.as_f64().filter(|p| p.is_finite() && *p >= 0.0)?;
                        // At most 100 percent and not negative, so the cast keeps whole hundredths.
                        let hundredths = (percent.min(100.0) * 100.0).round() as u64;
                        Some((k.clone(), hundredths))
                    })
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
        for a in items.iter().filter_map(|v| v.get("assets")).flat_map(|a| array(a, "links")) {
            let url = nonempty(a, "direct_asset_url").or_else(|| nonempty(a, "url"));
            if let (Some(url), Some(id)) = (url, id_text(a, "id")) {
                if self.assets.len() >= crate::files::MAX_FILES {
                    self.assets.clear();
                }
                if let Some(real) = nonempty(a, "url").filter(|real| *real != url) {
                    self.behind.insert(url.clone(), real);
                }
                self.assets.insert(url, format!("id:{id}"));
            }
        }
        let items = items
            .iter()
            .filter_map(|v| release_from(v, &mut self.notes))
            .collect();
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
            "{}/repository/commits?ref_name={}&per_page={PER_PAGE}&page={}",
            Self::base(repo),
            encode_component(rev),
            page.max(1)
        );
        if let Some(path) = path.filter(|p| !p.is_empty()) {
            request.push_str(&format!("&path={}", encode_component(path)));
        }
        let (items, has_next) = self.page_of(&request)?;
        let items = items
            .iter()
            .filter_map(|v| commit_from(v, &mut self.notes))
            .collect();
        Ok(Page { items, has_next })
    }

    fn commit(&mut self, repo: &RepoPath, sha: &str) -> Result<CommitDetail, ForgeError> {
        let base = Self::base(repo);
        let sha = encode_component(sha);
        let value = self.object_at(&format!("{base}/repository/commits/{sha}"))?;
        let commit = commit_from(&value, &mut self.notes)
            .ok_or_else(|| ForgeError::Parse(String::from("the host sent no id for the commit")))?;
        let mut files: Vec<ChangedFile> = Vec::new();
        for page in 1..=COMMIT_FILE_PAGES {
            let (list, has_next) = self.page_of(&format!(
                "{base}/repository/commits/{sha}/diff?per_page=100&page={page}"
            ))?;
            files.extend(
                list.iter()
                    .filter_map(|v| changed_file_from(v, &mut self.notes)),
            );
            if !has_next || files.len() >= MAX_COMMIT_FILES {
                break;
            }
        }
        let files_cut = files.len() >= MAX_COMMIT_FILES;
        files.truncate(MAX_COMMIT_FILES);
        Ok(CommitDetail {
            commit,
            files,
            files_cut,
        })
    }

    /// GitLab lists the commits of a merge request newest first, GitHub oldest first. The list is
    /// read whole (at most [`MAX_CHANGE_COMMIT_PAGES`] pages of 100) and turned around, and it is
    /// all of page 1.
    fn change_commits(
        &mut self,
        repo: &RepoPath,
        number: u64,
        page: u32,
    ) -> Result<Page<Commit>, ForgeError> {
        if page > 1 {
            return Ok(Page::default());
        }
        let base = Self::base(repo);
        let mut items: Vec<Commit> = Vec::new();
        for p in 1..=MAX_CHANGE_COMMIT_PAGES {
            let (list, has_next) = self.page_of(&format!(
                "{base}/merge_requests/{number}/commits?per_page=100&page={p}"
            ))?;
            items.extend(list.iter().filter_map(|v| commit_from(v, &mut self.notes)));
            if !has_next {
                break;
            }
            if p == MAX_CHANGE_COMMIT_PAGES {
                self.notes
                    .add("pages of commits", u64::from(p), u64::from(p) + 1);
            }
        }
        items.reverse();
        Ok(Page {
            items,
            has_next: false,
        })
    }

    /// The count, when the host says: `X-Total` where it is sent, else the last page of a list of
    /// one commit per page, else the one commit of a list that has no second page. `None` when
    /// the host gives neither (GitLab sends no total for commits).
    fn commit_count(&mut self, repo: &RepoPath, rev: &str) -> Result<Option<u64>, ForgeError> {
        let reply = self.session.get(&ApiRequest::get(&format!(
            "{}/repository/commits?ref_name={}&per_page=1&page=1",
            Self::base(repo),
            encode_component(rev)
        )))?;
        if let Some(total) = reply
            .header("x-total")
            .and_then(|t| t.trim().parse::<u64>().ok())
        {
            return Ok(Some(total));
        }
        let links = reply.header("link").map(link::parse);
        if let Some(last) = links
            .as_ref()
            .and_then(|l| l.last.as_deref())
            .and_then(page_number)
        {
            return Ok(Some(last));
        }
        let shown = json::<Value>(&reply)?.as_array().map_or(0, Vec::len) as u64;
        let more = links.is_some_and(|l| l.next.is_some())
            || reply
                .header("x-next-page")
                .is_some_and(|n| !n.trim().is_empty());
        Ok((!more).then_some(shown))
    }

    fn items(
        &mut self,
        repo: &RepoPath,
        kind: ItemKind,
        filter: &ItemFilter,
        page: u32,
    ) -> Result<Page<Item>, ForgeError> {
        // The `closed` filter of a merge request does not hold the merged ones. A list of both asks
        // twice and puts the two answers in the order the filter names.
        if kind == ItemKind::Change && filter.state == StateFilter::Closed {
            let (mut items, closed_more) = self.items_page(repo, kind, filter, "closed", page)?;
            let (merged, merged_more) = self.items_page(repo, kind, filter, "merged", page)?;
            items.extend(merged);
            match filter.sort {
                SortBy::Created => items.sort_by_key(|i| (i.created_at, i.number)),
                SortBy::Updated | SortBy::Comments => {
                    items.sort_by_key(|i| (i.updated_at, i.number))
                }
            }
            if !filter.ascending {
                items.reverse();
            }
            return Ok(Page {
                items,
                has_next: closed_more || merged_more,
            });
        }
        let (items, has_next) =
            self.items_page(repo, kind, filter, state_param(filter.state), page)?;
        Ok(Page { items, has_next })
    }

    fn item(&mut self, repo: &RepoPath, kind: ItemKind, number: u64) -> Result<Item, ForgeError> {
        let segment = match kind {
            ItemKind::Issue => "issues",
            ItemKind::Change => "merge_requests",
        };
        let value = self.object_at(&format!("{}/{segment}/{number}", Self::base(repo)))?;
        let mut item = item_from(&value, kind, &mut self.notes)?;
        if let Some(change) = item.change.as_mut() {
            // The count and the rule come from the approvals. Where they cannot be read the merge
            // box says "no approval yet" and the notes say why.
            match self.approvals(repo, number) {
                Ok(approvals) => {
                    let by: Vec<User> = array(&approvals, "approved_by")
                        .iter()
                        .filter_map(|a| a.get("user").and_then(user_from))
                        .collect();
                    change.approvals = Approvals {
                        count: u32::try_from(by.len()).unwrap_or(u32::MAX),
                        required: number_opt(&approvals, "approvals_required").filter(|n| *n > 0),
                        by,
                    };
                }
                Err(_) => self.notes.add("approvals", 0, 1),
            }
        }
        Ok(item)
    }

    fn comments(
        &mut self,
        repo: &RepoPath,
        kind: ItemKind,
        number: u64,
        page: u32,
    ) -> Result<Page<Comment>, ForgeError> {
        let segment = match kind {
            ItemKind::Issue => "issues",
            ItemKind::Change => "merge_requests",
        };
        let size = self.page_size;
        let (items, has_next) = self.page_of(&format!(
            "{}/{segment}/{number}/notes?sort=asc&order_by=created_at&per_page={size}&page={}",
            Self::base(repo),
            page.max(1)
        ))?;
        let items = items
            .iter()
            .filter(|v| is_conversation(v))
            .filter_map(|v| comment_from(v, &mut self.notes))
            .collect();
        Ok(Page { items, has_next })
    }

    fn change_files(
        &mut self,
        repo: &RepoPath,
        number: u64,
        page: u32,
    ) -> Result<Page<ChangedFile>, ForgeError> {
        let (items, has_next) = self.page_of(&format!(
            "{}/merge_requests/{number}/diffs?per_page=100&page={}",
            Self::base(repo),
            page.max(1)
        ))?;
        let items = items
            .iter()
            .filter_map(|v| changed_file_from(v, &mut self.notes))
            .collect();
        Ok(Page { items, has_next })
    }

    /// The approvals as reviews, and a reviewer's request for changes where the host says so.
    fn reviews(&mut self, repo: &RepoPath, number: u64) -> Result<Vec<Review>, ForgeError> {
        let approvals = self.approvals(repo, number)?;
        let mut out: Vec<Review> = array(&approvals, "approved_by")
            .iter()
            .filter_map(approval_from)
            .collect();
        let merge_request =
            self.object_at(&format!("{}/merge_requests/{number}", Self::base(repo)))?;
        out.extend(
            array(&merge_request, "reviewers")
                .iter()
                .filter_map(requested_changes_from),
        );
        out.sort_by_key(|r| r.submitted_at.unwrap_or(i64::MAX));
        Ok(out)
    }

    fn threads(&mut self, repo: &RepoPath, number: u64) -> Result<Vec<Thread>, ForgeError> {
        let list = self.all_of(&format!(
            "{}/merge_requests/{number}/discussions?per_page=100",
            Self::base(repo)
        ))?;
        Ok(threads_from(&list, &mut self.notes))
    }

    fn checks(&mut self, repo: &RepoPath, sha: &str) -> Result<Vec<Check>, ForgeError> {
        let list = self.all_of(&format!(
            "{}/repository/commits/{}/statuses?per_page=100",
            Self::base(repo),
            encode_component(sha)
        ))?;
        Ok(list.iter().filter_map(check_from).collect())
    }

    fn runs(
        &mut self,
        repo: &RepoPath,
        branch: Option<&str>,
        page: u32,
    ) -> Result<Page<Run>, ForgeError> {
        let mut request = format!(
            "{}/pipelines?order_by=id&sort=desc&per_page={PER_PAGE}&page={}",
            Self::base(repo),
            page.max(1)
        );
        if let Some(branch) = branch.filter(|b| !b.is_empty()) {
            request.push_str(&format!("&ref={}", encode_component(branch)));
        }
        let (items, has_next) = self.page_of(&request)?;
        Ok(Page {
            items: items.iter().filter_map(run_from).collect(),
            has_next,
        })
    }

    fn run_jobs(&mut self, repo: &RepoPath, run_id: &str) -> Result<Vec<Job>, ForgeError> {
        if !digits(run_id) {
            return Err(ForgeError::Limit(String::from("a run id is a number")));
        }
        let list = self.all_of(&format!(
            "{}/pipelines/{run_id}/jobs?per_page=100",
            Self::base(repo)
        ))?;
        let mut jobs: Vec<Job> = list.iter().filter_map(job_from).collect();
        // The ids grow in the order the stages ran.
        jobs.sort_by_key(|j| j.id.parse::<u64>().unwrap_or(u64::MAX));
        Ok(jobs)
    }

    fn job_log(&mut self, repo: &RepoPath, job_id: &str) -> Result<JobLog, ForgeError> {
        if !digits(job_id) {
            return Err(ForgeError::Limit(String::from("a job id is a number")));
        }
        let request =
            ApiRequest::get(&format!("{}/jobs/{job_id}/trace", Self::base(repo))).download();
        let reply = self.session.get(&request)?;
        let size = reply.body.len() as u64;
        let truncated = reply.body.len() > MAX_LOG_VIEW;
        let mut bytes = reply.body;
        if truncated {
            self.notes.add("log bytes", MAX_LOG_VIEW as u64, size);
            bytes.truncate(MAX_LOG_VIEW);
        }
        Ok(JobLog {
            text: clean_trace(&String::from_utf8_lossy(&bytes)),
            truncated,
        })
    }

    fn set_page_size(&mut self, entries: u32) {
        self.page_size = entries.clamp(1, 100);
    }

    fn file_home(&self, url: &str) -> Option<String> {
        self.behind.get(url).cloned()
    }

    fn file_version(&self, url: &str) -> Option<String> {
        self.assets.get(url).cloned()
    }

    fn api_file(
        &mut self,
        repo: &RepoPath,
        url: &str,
        from: u64,
        to: u64,
    ) -> Option<Result<ApiReply, ForgeError>> {
        let path = self.file_path(repo, url)?;
        Some(self.session.send(&crate::transport::part_request(&path, from, to)))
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

fn number_opt(v: &Value, key: &str) -> Option<u32> {
    number(v, key).map(|n| u32::try_from(n).unwrap_or(u32::MAX))
}

#[cfg(test)]
#[path = "gitlab_test.rs"]
mod gitlab_test;
