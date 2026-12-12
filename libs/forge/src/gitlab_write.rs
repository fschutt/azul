//! [`Writer`] for GitLab: its REST API (v4). A merge request has no review object, so a review is
//! its parts sent one after the other: the comments on code (discussions), the summary (a note),
//! the approval last. The parts are not one transaction; a refusal in the middle leaves the earlier
//! parts written, and the error says which part stopped.

use serde_json::{json, Value};

use crate::error::ForgeError;
use crate::github::parse_err;
use crate::gitlab::{comment_from, item_from, GitlabProvider};
use crate::http::json;
use crate::model::{Comment, Item, ItemKind, MergeMethod, ReviewState, Side};
use crate::provider::{Provider, RepoPath};
use crate::transport::{ApiMethod, ApiRequest};
use crate::urlenc::encode_component;
use crate::write::{
    bare_request, check_branch, check_names, check_numeric_id, check_text, json_request, ItemEdit,
    MergeOutcome, MergeRequest, NewChange, NewIssue, NewReview, Openness, Rerun, Writer,
    MAX_NAMES, MAX_NAME_LEN, MAX_WRITE_BODY,
};

fn segment(kind: ItemKind) -> &'static str {
    match kind {
        ItemKind::Issue => "issues",
        ItemKind::Change => "merge_requests",
    }
}

/// The title without a draft marker GitLab knows (`Draft:`, `[Draft]`, `(Draft)`).
#[must_use]
pub fn strip_draft(title: &str) -> String {
    let mut rest = title.trim_start();
    loop {
        let lower = rest.to_ascii_lowercase();
        let cut = ["draft:", "[draft]", "(draft)"]
            .iter()
            .find(|marker| lower.starts_with(**marker))
            .map(|marker| marker.len());
        match cut {
            Some(n) => rest = rest[n..].trim_start(),
            None => return rest.to_string(),
        }
    }
}

/// The commit text of a merge: GitLab has one message field, so a title goes on the first line.
fn commit_text(title: Option<&str>, message: Option<&str>) -> Option<String> {
    match (title, message) {
        (Some(t), Some(m)) => Some(format!("{t}\n\n{m}")),
        (Some(t), None) => Some(t.to_string()),
        (None, Some(m)) => Some(m.to_string()),
        (None, None) => None,
    }
}

impl GitlabProvider {
    fn send_json(&mut self, method: ApiMethod, path: &str, body: &Value) -> Result<Value, ForgeError> {
        let request = json_request(method, path, body)?;
        let (session, _) = self.parts_mut();
        let reply = session.send(&request)?;
        if reply.body.is_empty() {
            return Ok(Value::Null);
        }
        json(&reply)
    }

    fn send_bare(&mut self, method: ApiMethod, path: &str) -> Result<Value, ForgeError> {
        let (session, _) = self.parts_mut();
        let reply = session.send(&bare_request(method, path))?;
        if reply.body.is_empty() {
            return Ok(Value::Null);
        }
        json(&reply)
    }

    fn object(&mut self, path: &str) -> Result<Value, ForgeError> {
        let (session, _) = self.parts_mut();
        let reply = session.get(&ApiRequest::get(path))?;
        json(&reply)
    }

    /// The numeric id of a login: GitLab's assignee and reviewer fields take ids.
    fn user_id(&mut self, login: &str) -> Result<u64, ForgeError> {
        let found = self.object(&format!("users?username={}", encode_component(login)))?;
        found
            .as_array()
            .and_then(|list| list.first())
            .and_then(|user| user.get("id"))
            .and_then(Value::as_u64)
            .ok_or_else(|| ForgeError::Limit(format!("there is no user named {login} on this host")))
    }

    fn user_ids(&mut self, logins: &[String]) -> Result<Vec<u64>, ForgeError> {
        check_names("people", logins, crate::limits::MAX_LOGIN_LEN)?;
        logins.iter().take(MAX_NAMES).map(|login| self.user_id(login)).collect()
    }
}

impl Writer for GitlabProvider {
    fn create_issue(&mut self, repo: &RepoPath, new: &NewIssue) -> Result<Item, ForgeError> {
        new.validate()?;
        let mut body = json!({ "title": new.title, "description": new.body });
        if !new.labels.is_empty() {
            body["labels"] = json!(new.labels.join(","));
        }
        if !new.assignees.is_empty() {
            body["assignee_ids"] = json!(self.user_ids(&new.assignees)?);
        }
        if let Some(milestone) = new.milestone {
            body["milestone_id"] = json!(milestone);
        }
        let value = self.send_json(ApiMethod::Post, &format!("{}/issues", Self::base(repo)), &body)?;
        let (_, notes) = self.parts_mut();
        item_from(&value, ItemKind::Issue, notes)
    }

    fn create_change(&mut self, repo: &RepoPath, new: &NewChange) -> Result<Item, ForgeError> {
        new.validate()?;
        if new.head.contains(':') {
            return Err(ForgeError::Limit(String::from(
                "a merge request from a fork is not supported here",
            )));
        }
        let title = if new.draft {
            format!("Draft: {}", strip_draft(&new.title))
        } else {
            new.title.clone()
        };
        let body = json!({
            "source_branch": new.head,
            "target_branch": new.base,
            "title": title,
            "description": new.body,
        });
        let value = self.send_json(
            ApiMethod::Post,
            &format!("{}/merge_requests", Self::base(repo)),
            &body,
        )?;
        let (_, notes) = self.parts_mut();
        item_from(&value, ItemKind::Change, notes)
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
            body.insert(String::from("description"), json!(text));
        }
        match edit.state {
            Some(Openness::Open) => {
                body.insert(String::from("state_event"), json!("reopen"));
            }
            Some(Openness::Closed) => {
                body.insert(String::from("state_event"), json!("close"));
            }
            None => {}
        }
        if let Some(labels) = &edit.labels {
            body.insert(String::from("labels"), json!(labels.join(",")));
        }
        if let Some(assignees) = &edit.assignees {
            let ids = self.user_ids(assignees)?;
            body.insert(String::from("assignee_ids"), json!(ids));
        }
        if let Some(milestone) = edit.milestone {
            // 0 takes the milestone away.
            body.insert(String::from("milestone_id"), json!(milestone.unwrap_or(0)));
        }
        self.send_json(
            ApiMethod::Put,
            &format!("{}/{}/{number}", Self::base(repo), segment(kind)),
            &Value::Object(body),
        )?;
        Provider::item(self, repo, kind, number)
    }

    fn comment(
        &mut self,
        repo: &RepoPath,
        kind: ItemKind,
        number: u64,
        body: &str,
    ) -> Result<Comment, ForgeError> {
        check_text("the comment", body, MAX_WRITE_BODY, true)?;
        let value = self.send_json(
            ApiMethod::Post,
            &format!("{}/{}/{number}/notes", Self::base(repo), segment(kind)),
            &json!({ "body": body }),
        )?;
        let (_, notes) = self.parts_mut();
        comment_from(&value, notes).ok_or_else(|| parse_err("comment"))
    }

    fn edit_comment(
        &mut self,
        repo: &RepoPath,
        kind: ItemKind,
        number: u64,
        comment_id: &str,
        body: &str,
    ) -> Result<Comment, ForgeError> {
        check_numeric_id("the comment id", comment_id)?;
        check_text("the comment", body, MAX_WRITE_BODY, true)?;
        let value = self.send_json(
            ApiMethod::Put,
            &format!("{}/{}/{number}/notes/{comment_id}", Self::base(repo), segment(kind)),
            &json!({ "body": body }),
        )?;
        let (_, notes) = self.parts_mut();
        comment_from(&value, notes).ok_or_else(|| parse_err("comment"))
    }

    fn delete_comment(
        &mut self,
        repo: &RepoPath,
        kind: ItemKind,
        number: u64,
        comment_id: &str,
    ) -> Result<(), ForgeError> {
        check_numeric_id("the comment id", comment_id)?;
        self.send_bare(
            ApiMethod::Delete,
            &format!("{}/{}/{number}/notes/{comment_id}", Self::base(repo), segment(kind)),
        )
        .map(|_| ())
    }

    fn submit_review(&mut self, repo: &RepoPath, number: u64, review: &NewReview) -> Result<(), ForgeError> {
        review.validate()?;
        if review.verdict == ReviewState::ChangesRequested {
            return Err(ForgeError::Limit(String::from(
                "this client cannot ask for changes on a GitLab merge request; comment instead",
            )));
        }
        let base = Self::base(repo);
        if !review.comments.is_empty() {
            let mr = self.object(&format!("{base}/merge_requests/{number}"))?;
            let refs = mr.get("diff_refs").ok_or_else(|| parse_err("diff refs"))?;
            let sha = |name: &str| -> Result<String, ForgeError> {
                refs.get(name)
                    .and_then(Value::as_str)
                    .map(str::to_string)
                    .ok_or_else(|| parse_err("diff refs"))
            };
            let (base_sha, start_sha, head_sha) = (sha("base_sha")?, sha("start_sha")?, sha("head_sha")?);
            for comment in &review.comments {
                let mut position = json!({
                    "position_type": "text",
                    "base_sha": base_sha,
                    "start_sha": start_sha,
                    "head_sha": head_sha,
                    "old_path": comment.path,
                    "new_path": comment.path,
                });
                match comment.side {
                    Side::New => position["new_line"] = json!(comment.line),
                    Side::Old => position["old_line"] = json!(comment.line),
                }
                self.send_json(
                    ApiMethod::Post,
                    &format!("{base}/merge_requests/{number}/discussions"),
                    &json!({ "body": comment.body, "position": position }),
                )?;
            }
        }
        if !review.body.trim().is_empty() {
            self.send_json(
                ApiMethod::Post,
                &format!("{base}/merge_requests/{number}/notes"),
                &json!({ "body": review.body }),
            )?;
        }
        if review.verdict == ReviewState::Approved {
            let body = match &review.commit_sha {
                Some(sha) => json!({ "sha": sha }),
                None => json!({}),
            };
            self.send_json(
                ApiMethod::Post,
                &format!("{base}/merge_requests/{number}/approve"),
                &body,
            )?;
        }
        Ok(())
    }

    fn request_reviewers(&mut self, repo: &RepoPath, number: u64, logins: &[String]) -> Result<(), ForgeError> {
        if logins.is_empty() {
            return Err(ForgeError::Limit(String::from("name at least one reviewer")));
        }
        let new_ids = self.user_ids(logins)?;
        let path = format!("{}/merge_requests/{number}", Self::base(repo));
        let current = self.object(&path)?;
        let mut ids: Vec<u64> = current
            .get("reviewers")
            .and_then(Value::as_array)
            .map(|list| list.iter().filter_map(|u| u.get("id").and_then(Value::as_u64)).collect())
            .unwrap_or_default();
        for id in new_ids {
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
        // The list is replaced, so the ones already asked are sent again.
        self.send_json(ApiMethod::Put, &path, &json!({ "reviewer_ids": ids })).map(|_| ())
    }

    fn merge(&mut self, repo: &RepoPath, number: u64, how: &MergeRequest) -> Result<MergeOutcome, ForgeError> {
        how.validate()?;
        let squash = match how.method {
            MergeMethod::Merge | MergeMethod::FastForward => false,
            MergeMethod::Squash => true,
            MergeMethod::Rebase => {
                return Err(ForgeError::Limit(String::from(
                    "GitLab merges the way the project is set up; choose merge or squash",
                )))
            }
        };
        let mut body = json!({
            "squash": squash,
            "auto_merge": how.when_checks_pass,
            "merge_when_pipeline_succeeds": how.when_checks_pass,
        });
        if let Some(text) = commit_text(how.title.as_deref(), how.message.as_deref()) {
            let key = if squash { "squash_commit_message" } else { "merge_commit_message" };
            body[key] = json!(text);
        }
        if let Some(sha) = &how.expected_head {
            body["sha"] = json!(sha);
        }
        let value = self.send_json(
            ApiMethod::Put,
            &format!("{}/merge_requests/{number}/merge", Self::base(repo)),
            &body,
        )?;
        match value.get("state").and_then(Value::as_str) {
            Some("merged") => Ok(MergeOutcome::Merged {
                sha: value
                    .get("merge_commit_sha")
                    .or_else(|| value.get("squash_commit_sha"))
                    .and_then(Value::as_str)
                    .map(str::to_string),
            }),
            _ if how.when_checks_pass => Ok(MergeOutcome::Queued),
            _ => Err(ForgeError::Status {
                status: 405,
                message: String::from("the merge request was not merged"),
            }),
        }
    }

    fn delete_branch(&mut self, repo: &RepoPath, branch: &str) -> Result<(), ForgeError> {
        check_branch(branch)?;
        self.send_bare(
            ApiMethod::Delete,
            &format!("{}/repository/branches/{}", Self::base(repo), encode_component(branch)),
        )
        .map(|_| ())
    }

    fn set_draft(&mut self, repo: &RepoPath, number: u64, draft: bool) -> Result<(), ForgeError> {
        let path = format!("{}/merge_requests/{number}", Self::base(repo));
        let current = self.object(&path)?;
        let title = current
            .get("title")
            .and_then(Value::as_str)
            .ok_or_else(|| parse_err("title"))?;
        let is_draft = strip_draft(title) != title.trim_start();
        if is_draft == draft {
            return Ok(());
        }
        let plain = strip_draft(title);
        let new_title = if draft { format!("Draft: {plain}") } else { plain };
        check_text("the title", &new_title, crate::write::MAX_WRITE_TITLE, true)?;
        self.send_json(ApiMethod::Put, &path, &json!({ "title": new_title })).map(|_| ())
    }

    fn rerun(&mut self, repo: &RepoPath, run_id: &str, _which: Rerun) -> Result<(), ForgeError> {
        check_numeric_id("the pipeline id", run_id)?;
        // GitLab retries the failed jobs of a pipeline; there is no "all".
        self.send_bare(
            ApiMethod::Post,
            &format!("{}/pipelines/{run_id}/retry", Self::base(repo)),
        )
        .map(|_| ())
    }

    fn cancel_run(&mut self, repo: &RepoPath, run_id: &str) -> Result<(), ForgeError> {
        check_numeric_id("the pipeline id", run_id)?;
        self.send_bare(
            ApiMethod::Post,
            &format!("{}/pipelines/{run_id}/cancel", Self::base(repo)),
        )
        .map(|_| ())
    }

    fn set_thread_resolved(
        &mut self,
        repo: &RepoPath,
        number: u64,
        thread_id: &str,
        resolved: bool,
    ) -> Result<(), ForgeError> {
        if thread_id.is_empty()
            || thread_id.len() > MAX_NAME_LEN
            || !thread_id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        {
            return Err(ForgeError::Limit(String::from("the thread id cannot be right")));
        }
        self.send_json(
            ApiMethod::Put,
            &format!("{}/merge_requests/{number}/discussions/{thread_id}", Self::base(repo)),
            &json!({ "resolved": resolved }),
        )
        .map(|_| ())
    }
}

#[cfg(test)]
#[path = "gitlab_write_test.rs"]
mod gitlab_write_test;
