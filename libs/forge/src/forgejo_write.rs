//! The writes of Forgejo and Gitea ([`crate::write::Writer`]). A call is checked first and sent
//! once. Differences from GitHub:
//!
//! - Labels: the list of an item is replaced by its own call, which takes names. A new issue gets
//!   its labels right after it was made.
//! - A draft is the `WIP: ` in front of the title.
//! - A review comment names one line, in the new file or in the old one, and how many lines before
//!   it belong to it.
//! - The API cannot resolve a discussion, and cannot run only the failed jobs again.

use serde_json::{json, Value};

use crate::error::ForgeError;
use crate::extras::document;
use crate::forgejo::{item_from, lacks, plain, ForgejoProvider};
use crate::github::{comment_from, parse_err, text};
use crate::http::json;
use crate::model::{Comment, Item, ItemKind, MergeMethod, ReviewState, Side};
use crate::provider::{Provider, RepoPath};
use crate::transport::ApiMethod;
use crate::urlenc::encode_path;
use crate::write::{
    bare_request, check_branch, check_names, check_numeric_id, check_text, json_request, ItemEdit,
    MergeOutcome, MergeRequest, NewChange, NewIssue, NewReview, Openness, Rerun, Writer, MAX_WRITE_BODY,
};

/// What the server reads as "draft" at the start of a title (its default words).
static DRAFT_WORDS: [&str; 2] = ["WIP:", "[WIP]"];

/// The title without its draft word; `None` when it has none.
fn without_draft(title: &str) -> Option<&str> {
    DRAFT_WORDS.iter().find_map(|w| {
        title
            .get(..w.len())
            .filter(|start| start.eq_ignore_ascii_case(w))
            .and_then(|_| title.get(w.len()..))
            .map(str::trim_start)
    })
}

impl ForgejoProvider {
    pub(crate) fn send_json(&mut self, method: ApiMethod, path: &str, body: &Value) -> Result<Value, ForgeError> {
        let request = json_request(method, path, body)?;
        let (session, _) = self.parts_mut();
        let reply = session.send(&request)?;
        if reply.body.is_empty() {
            return Ok(Value::Null);
        }
        json(&reply)
    }

    pub(crate) fn send_bare(&mut self, method: ApiMethod, path: &str) -> Result<(), ForgeError> {
        let (session, _) = self.parts_mut();
        session.send(&bare_request(method, path)).map(|_| ())
    }

    fn set_labels(&mut self, repo: &RepoPath, number: u64, labels: &[String]) -> Result<(), ForgeError> {
        self.send_json(
            ApiMethod::Put,
            &format!("{}/issues/{number}/labels", Self::base(repo)),
            &json!({ "labels": labels }),
        )
        .map(|_| ())
    }

    fn comment_of(&mut self, value: Value) -> Result<Comment, ForgeError> {
        let (_, notes) = self.parts_mut();
        comment_from(&plain(value), notes).ok_or_else(|| parse_err("comment"))
    }
}

impl Writer for ForgejoProvider {
    fn create_issue(&mut self, repo: &RepoPath, new: &NewIssue) -> Result<Item, ForgeError> {
        new.validate()?;
        let mut body = json!({ "title": new.title, "body": new.body, "assignees": new.assignees });
        if let Some(milestone) = new.milestone {
            body["milestone"] = json!(milestone);
        }
        let value = self.send_json(ApiMethod::Post, &format!("{}/issues", Self::base(repo)), &body)?;
        let (_, notes) = self.parts_mut();
        let made = item_from(value, ItemKind::Issue, notes)?;
        if new.labels.is_empty() {
            return Ok(made);
        }
        // The issue is there whatever happens now: a refused label must not read as "not made",
        // or the person sends it a second time.
        if self.set_labels(repo, made.number, &new.labels).is_err() {
            let (_, notes) = self.parts_mut();
            notes.add("labels of a new issue", 0, new.labels.len() as u64);
            return Ok(made);
        }
        let number = made.number;
        Ok(Provider::item(self, repo, ItemKind::Issue, number).unwrap_or(made))
    }

    fn create_change(&mut self, repo: &RepoPath, new: &NewChange) -> Result<Item, ForgeError> {
        new.validate()?;
        let title = if new.draft && without_draft(&new.title).is_none() {
            format!("WIP: {}", new.title)
        } else {
            new.title.clone()
        };
        let body = json!({ "title": title, "body": new.body, "head": new.head, "base": new.base });
        let value = self.send_json(ApiMethod::Post, &format!("{}/pulls", Self::base(repo)), &body)?;
        let (_, notes) = self.parts_mut();
        item_from(value, ItemKind::Change, notes)
    }

    fn edit_item(
        &mut self,
        repo: &RepoPath,
        kind: ItemKind,
        number: u64,
        edit: &ItemEdit,
    ) -> Result<Item, ForgeError> {
        edit.validate()?;
        let mut body = serde_json::Map::new();
        if let Some(title) = &edit.title {
            body.insert(String::from("title"), json!(title));
        }
        if let Some(text) = &edit.body {
            body.insert(String::from("body"), json!(text));
        }
        if let Some(state) = edit.state {
            let word = match state {
                Openness::Open => "open",
                Openness::Closed => "closed",
            };
            body.insert(String::from("state"), json!(word));
        }
        if let Some(assignees) = &edit.assignees {
            body.insert(String::from("assignees"), json!(assignees));
        }
        if let Some(milestone) = edit.milestone {
            // 0 takes the milestone away.
            body.insert(String::from("milestone"), json!(milestone.unwrap_or(0)));
        }
        if !body.is_empty() {
            self.send_json(
                ApiMethod::Patch,
                &format!("{}/issues/{number}", Self::base(repo)),
                &Value::Object(body),
            )?;
        }
        if let Some(labels) = &edit.labels {
            self.set_labels(repo, number, labels)?;
        }
        Provider::item(self, repo, kind, number)
    }

    fn comment(&mut self, repo: &RepoPath, _kind: ItemKind, number: u64, body: &str) -> Result<Comment, ForgeError> {
        check_text("the comment", body, MAX_WRITE_BODY, true)?;
        let value = self.send_json(
            ApiMethod::Post,
            &format!("{}/issues/{number}/comments", Self::base(repo)),
            &json!({ "body": body }),
        )?;
        self.comment_of(value)
    }

    fn edit_comment(
        &mut self,
        repo: &RepoPath,
        _kind: ItemKind,
        _number: u64,
        comment_id: &str,
        body: &str,
    ) -> Result<Comment, ForgeError> {
        check_numeric_id("the comment id", comment_id)?;
        check_text("the comment", body, MAX_WRITE_BODY, true)?;
        let value = self.send_json(
            ApiMethod::Patch,
            &format!("{}/issues/comments/{comment_id}", Self::base(repo)),
            &json!({ "body": body }),
        )?;
        self.comment_of(value)
    }

    fn delete_comment(
        &mut self,
        repo: &RepoPath,
        _kind: ItemKind,
        _number: u64,
        comment_id: &str,
    ) -> Result<(), ForgeError> {
        check_numeric_id("the comment id", comment_id)?;
        self.send_bare(
            ApiMethod::Delete,
            &format!("{}/issues/comments/{comment_id}", Self::base(repo)),
        )
    }

    fn submit_review(&mut self, repo: &RepoPath, number: u64, review: &NewReview) -> Result<(), ForgeError> {
        review.validate()?;
        let event = match review.verdict {
            ReviewState::Approved => "APPROVED",
            ReviewState::ChangesRequested => "REQUEST_CHANGES",
            _ => "COMMENT",
        };
        let comments: Vec<Value> = review
            .comments
            .iter()
            .map(|c| {
                let (new, old) = match c.side {
                    Side::New => (c.line, 0),
                    Side::Old => (0, c.line),
                };
                let more = c.start_line.map_or(0, |s| c.line.saturating_sub(s));
                let mut entry = json!({
                    "path": c.path, "body": c.body, "new_position": new, "old_position": old,
                });
                if more > 0 {
                    entry["extra_lines_count"] = json!(more);
                }
                entry
            })
            .collect();
        let mut body = json!({ "event": event, "body": review.body, "comments": comments });
        if let Some(sha) = &review.commit_sha {
            body["commit_id"] = json!(sha);
        }
        self.send_json(ApiMethod::Post, &format!("{}/pulls/{number}/reviews", Self::base(repo)), &body)
            .map(|_| ())
    }

    fn request_reviewers(&mut self, repo: &RepoPath, number: u64, logins: &[String]) -> Result<(), ForgeError> {
        check_names("reviewers", logins, crate::limits::MAX_LOGIN_LEN)?;
        if logins.is_empty() {
            return Err(ForgeError::Limit(String::from("name at least one reviewer")));
        }
        self.send_json(
            ApiMethod::Post,
            &format!("{}/pulls/{number}/requested_reviewers", Self::base(repo)),
            &json!({ "reviewers": logins }),
        )
        .map(|_| ())
    }

    fn merge(&mut self, repo: &RepoPath, number: u64, how: &MergeRequest) -> Result<MergeOutcome, ForgeError> {
        how.validate()?;
        let word = match how.method {
            MergeMethod::Merge => "merge",
            MergeMethod::Squash => "squash",
            MergeMethod::Rebase => "rebase",
            MergeMethod::FastForward => "fast-forward-only",
        };
        let mut body = json!({ "Do": word });
        if let Some(title) = &how.title {
            body["MergeTitleField"] = json!(title);
        }
        if let Some(message) = &how.message {
            body["MergeMessageField"] = json!(message);
        }
        if let Some(sha) = &how.expected_head {
            body["head_commit_id"] = json!(sha);
        }
        if how.when_checks_pass {
            body["merge_when_checks_succeed"] = json!(true);
        }
        self.send_json(ApiMethod::Post, &format!("{}/pulls/{number}/merge", Self::base(repo)), &body)?;
        // The answer is empty: the pull request says whether it is merged or waits for its checks.
        let after = document(self.parts_mut().0, &format!("{}/pulls/{number}", Self::base(repo)))?;
        if after.get("merged").and_then(Value::as_bool) == Some(true) || !how.when_checks_pass {
            return Ok(MergeOutcome::Merged {
                sha: text(&after, "merge_commit_sha").filter(|s| !s.is_empty()),
            });
        }
        Ok(MergeOutcome::Queued)
    }

    fn delete_branch(&mut self, repo: &RepoPath, branch: &str) -> Result<(), ForgeError> {
        check_branch(branch)?;
        self.send_bare(
            ApiMethod::Delete,
            &format!("{}/branches/{}", Self::base(repo), encode_path(branch)),
        )
    }

    fn set_draft(&mut self, repo: &RepoPath, number: u64, draft: bool) -> Result<(), ForgeError> {
        let path = format!("{}/pulls/{number}", Self::base(repo));
        let now = document(self.parts_mut().0, &path)?;
        let title = text(&now, "title").ok_or_else(|| parse_err("title"))?;
        let wanted = match (without_draft(&title), draft) {
            (Some(_), true) | (None, false) => return Ok(()),
            (Some(rest), false) => rest.to_string(),
            (None, true) => format!("WIP: {title}"),
        };
        if wanted.is_empty() {
            return Err(ForgeError::Limit(String::from("the pull request has no title besides WIP")));
        }
        self.send_json(ApiMethod::Patch, &path, &json!({ "title": wanted })).map(|_| ())
    }

    fn rerun(&mut self, repo: &RepoPath, run_id: &str, which: Rerun) -> Result<(), ForgeError> {
        check_numeric_id("the run id", run_id)?;
        if which == Rerun::Failed {
            return Err(lacks("running only the failed jobs again"));
        }
        self.send_bare(ApiMethod::Post, &format!("{}/actions/runs/{run_id}/rerun", Self::base(repo)))
    }

    fn cancel_run(&mut self, repo: &RepoPath, run_id: &str) -> Result<(), ForgeError> {
        check_numeric_id("the run id", run_id)?;
        self.send_bare(ApiMethod::Post, &format!("{}/actions/runs/{run_id}/cancel", Self::base(repo)))
    }

    fn set_thread_resolved(
        &mut self,
        _repo: &RepoPath,
        _number: u64,
        _thread_id: &str,
        _resolved: bool,
    ) -> Result<(), ForgeError> {
        Err(lacks("resolving a discussion"))
    }
}

#[cfg(test)]
#[path = "forgejo_write_test.rs"]
mod forgejo_write_test;
