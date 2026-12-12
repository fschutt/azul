//! [`Writer`] for GitHub: REST where it can, GraphQL for what REST cannot do (mark ready for
//! review, back to draft, auto-merge, resolve a thread). Every write is sent once.

use serde_json::{json, Value};

use crate::error::ForgeError;
use crate::github::{comment_from, item_from, parse_err};
use crate::http::{json, Session};
use crate::model::{Comment, Item, ItemKind, MergeMethod, ReviewState, Side, Thread};
use crate::provider::{Provider, RepoPath};
use crate::transport::{ApiMethod, ApiRequest};
use crate::urlenc::encode_path;
use crate::write::{
    bare_request, check_branch, check_numeric_id, check_text, json_request, ItemEdit, MergeOutcome,
    MergeRequest, NewChange, NewIssue, NewReview, Openness, Rerun, Writer, MAX_NAME_LEN,
    MAX_WRITE_BODY,
};
use crate::github::GithubProvider;

fn event_of(state: ReviewState) -> &'static str {
    match state {
        ReviewState::Approved => "APPROVE",
        ReviewState::ChangesRequested => "REQUEST_CHANGES",
        _ => "COMMENT",
    }
}

fn side_of(side: Side) -> &'static str {
    match side {
        Side::Old => "LEFT",
        Side::New => "RIGHT",
    }
}

fn merge_word(method: MergeMethod) -> Result<&'static str, ForgeError> {
    match method {
        MergeMethod::Merge => Ok("merge"),
        MergeMethod::Squash => Ok("squash"),
        MergeMethod::Rebase => Ok("rebase"),
        MergeMethod::FastForward => Err(ForgeError::Limit(String::from(
            "GitHub has no fast-forward merge; choose merge, squash or rebase",
        ))),
    }
}

/// One GraphQL call; an `errors` array is a refusal, whatever the status.
fn graphql(session: &mut Session, query: &str, variables: &Value) -> Result<Value, ForgeError> {
    let body = serde_json::to_vec(&json!({ "query": query, "variables": variables }))
        .map_err(|_| ForgeError::Parse(String::from("a request body could not be written")))?;
    let reply = session.send(&ApiRequest::graphql(body))?;
    let value: Value = json(&reply)?;
    if let Some(first) = value
        .get("errors")
        .and_then(Value::as_array)
        .and_then(|errors| errors.first())
    {
        let message = first
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("the host refused the call");
        return Err(ForgeError::Status {
            status: 200,
            message: message.chars().take(crate::limits::MAX_MESSAGE_LEN).collect(),
        });
    }
    Ok(value)
}

/// The review threads of a pull request with the two things REST does not say.
const THREADS_QUERY: &str = "query($owner: String!, $name: String!, $number: Int!, $after: String) { repository(owner: $owner, name: $name) { pullRequest(number: $number) { reviewThreads(first: 100, after: $after) { pageInfo { hasNextPage endCursor } nodes { id isResolved isOutdated comments(first: 1) { nodes { databaseId } } } } } } }";

/// Pages of threads that are followed (100 threads each).
const MAX_THREAD_PAGES: usize = 10;

/// The review threads of a pull request as GraphQL nodes (`id`, `isResolved`, `isOutdated`, the
/// first comment's `databaseId`).
///
/// # Errors
///
/// The door's or host's error; a GraphQL `errors` array.
pub(crate) fn review_threads(session: &mut Session, repo: &RepoPath, number: u64) -> Result<Vec<Value>, ForgeError> {
    let mut nodes = Vec::new();
    let mut after = Value::Null;
    for _ in 0..MAX_THREAD_PAGES {
        let variables = json!({ "owner": repo.owner, "name": repo.name, "number": number, "after": after });
        let value = graphql(session, THREADS_QUERY, &variables)?;
        let threads = value
            .pointer("/data/repository/pullRequest/reviewThreads")
            .ok_or_else(|| parse_err("review threads"))?;
        if let Some(list) = threads.get("nodes").and_then(Value::as_array) {
            nodes.extend(list.iter().cloned());
        }
        let more = threads.pointer("/pageInfo/hasNextPage").and_then(Value::as_bool) == Some(true);
        match threads.pointer("/pageInfo/endCursor").and_then(Value::as_str) {
            Some(cursor) if more => after = json!(cursor),
            _ => break,
        }
    }
    Ok(nodes)
}

/// Sets `resolved` and `outdated` of the threads GraphQL knows, matched by the id of their first
/// comment. A thread GraphQL does not list keeps what REST said.
pub(crate) fn overlay_threads(threads: &mut [Thread], nodes: &[Value]) {
    for node in nodes {
        let Some(first) = node
            .pointer("/comments/nodes/0/databaseId")
            .and_then(Value::as_u64)
            .map(|n| n.to_string())
        else {
            continue;
        };
        if let Some(thread) = threads.iter_mut().find(|t| t.id == first) {
            if let Some(resolved) = node.get("isResolved").and_then(Value::as_bool) {
                thread.resolved = Some(resolved);
            }
            if let Some(outdated) = node.get("isOutdated").and_then(Value::as_bool) {
                thread.outdated = Some(outdated);
            }
        }
    }
}

impl GithubProvider {
    fn send_json(&mut self, method: ApiMethod, path: &str, body: &Value) -> Result<Value, ForgeError> {
        let request = json_request(method, path, body)?;
        let (session, _) = self.parts_mut();
        let reply = session.send(&request)?;
        if reply.body.is_empty() {
            return Ok(Value::Null);
        }
        json(&reply)
    }

    fn send_bare(&mut self, method: ApiMethod, path: &str) -> Result<(), ForgeError> {
        let (session, _) = self.parts_mut();
        session.send(&bare_request(method, path)).map(|_| ())
    }

    /// The GraphQL id of a pull request (`node_id`) and whether it is a draft now.
    fn node_of(&mut self, repo: &RepoPath, number: u64) -> Result<(String, bool), ForgeError> {
        let path = format!("{}/pulls/{number}", Self::base(repo));
        let (session, _) = self.parts_mut();
        let reply = session.get(&ApiRequest::get(&path))?;
        let value: Value = json(&reply)?;
        let id = value
            .get("node_id")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty() && id.len() <= MAX_NAME_LEN)
            .ok_or_else(|| parse_err("pull request id"))?;
        Ok((id.to_string(), value.get("draft").and_then(Value::as_bool).unwrap_or(false)))
    }
}

impl Writer for GithubProvider {
    fn create_issue(&mut self, repo: &RepoPath, new: &NewIssue) -> Result<Item, ForgeError> {
        new.validate()?;
        let mut body = json!({ "title": new.title, "body": new.body });
        if !new.labels.is_empty() {
            body["labels"] = json!(new.labels);
        }
        if !new.assignees.is_empty() {
            body["assignees"] = json!(new.assignees);
        }
        if let Some(milestone) = new.milestone {
            body["milestone"] = json!(milestone);
        }
        let value = self.send_json(ApiMethod::Post, &format!("{}/issues", Self::base(repo)), &body)?;
        let (_, notes) = self.parts_mut();
        item_from(&value, ItemKind::Issue, notes)
    }

    fn create_change(&mut self, repo: &RepoPath, new: &NewChange) -> Result<Item, ForgeError> {
        new.validate()?;
        let body = json!({
            "title": new.title,
            "body": new.body,
            "head": new.head,
            "base": new.base,
            "draft": new.draft,
        });
        let value = self.send_json(ApiMethod::Post, &format!("{}/pulls", Self::base(repo)), &body)?;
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
            body.insert(String::from("body"), json!(text));
        }
        match edit.state {
            Some(Openness::Open) => {
                body.insert(String::from("state"), json!("open"));
            }
            Some(Openness::Closed) => {
                body.insert(String::from("state"), json!("closed"));
            }
            None => {}
        }
        if let Some(labels) = &edit.labels {
            body.insert(String::from("labels"), json!(labels));
        }
        if let Some(assignees) = &edit.assignees {
            body.insert(String::from("assignees"), json!(assignees));
        }
        if let Some(milestone) = edit.milestone {
            body.insert(String::from("milestone"), json!(milestone));
        }
        // A pull request is an issue to this endpoint: title, text, state, labels, assignees and
        // milestone all go through it.
        self.send_json(
            ApiMethod::Patch,
            &format!("{}/issues/{number}", Self::base(repo)),
            &Value::Object(body),
        )?;
        Provider::item(self, repo, kind, number)
    }

    fn comment(
        &mut self,
        repo: &RepoPath,
        _kind: ItemKind,
        number: u64,
        body: &str,
    ) -> Result<Comment, ForgeError> {
        check_text("the comment", body, MAX_WRITE_BODY, true)?;
        let value = self.send_json(
            ApiMethod::Post,
            &format!("{}/issues/{number}/comments", Self::base(repo)),
            &json!({ "body": body }),
        )?;
        let (_, notes) = self.parts_mut();
        comment_from(&value, notes).ok_or_else(|| parse_err("comment"))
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
        let (_, notes) = self.parts_mut();
        comment_from(&value, notes).ok_or_else(|| parse_err("comment"))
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
        let mut body = json!({
            "event": event_of(review.verdict),
            "body": review.body,
        });
        if let Some(sha) = &review.commit_sha {
            body["commit_id"] = json!(sha);
        }
        if !review.comments.is_empty() {
            let comments: Vec<Value> = review
                .comments
                .iter()
                .map(|c| {
                    let mut entry = json!({
                        "path": c.path,
                        "line": c.line,
                        "side": side_of(c.side),
                        "body": c.body,
                    });
                    if let Some(start) = c.start_line.filter(|s| *s < c.line) {
                        entry["start_line"] = json!(start);
                        entry["start_side"] = json!(side_of(c.side));
                    }
                    entry
                })
                .collect();
            body["comments"] = json!(comments);
        }
        self.send_json(
            ApiMethod::Post,
            &format!("{}/pulls/{number}/reviews", Self::base(repo)),
            &body,
        )
        .map(|_| ())
    }

    fn request_reviewers(&mut self, repo: &RepoPath, number: u64, logins: &[String]) -> Result<(), ForgeError> {
        crate::write::check_names("reviewers", logins, crate::limits::MAX_LOGIN_LEN)?;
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
        let word = merge_word(how.method)?;
        if how.when_checks_pass {
            let (id, _) = self.node_of(repo, number)?;
            let (session, _) = self.parts_mut();
            graphql(
                session,
                "mutation($id: ID!, $method: PullRequestMergeMethod!) { enablePullRequestAutoMerge(input: {pullRequestId: $id, mergeMethod: $method}) { pullRequest { autoMergeRequest { enabledAt } } } }",
                &json!({ "id": id, "method": word.to_ascii_uppercase() }),
            )?;
            return Ok(MergeOutcome::Queued);
        }
        let mut body = json!({ "merge_method": word });
        if let Some(title) = &how.title {
            body["commit_title"] = json!(title);
        }
        if let Some(message) = &how.message {
            body["commit_message"] = json!(message);
        }
        if let Some(sha) = &how.expected_head {
            body["sha"] = json!(sha);
        }
        let value = self.send_json(
            ApiMethod::Put,
            &format!("{}/pulls/{number}/merge", Self::base(repo)),
            &body,
        )?;
        if value.get("merged").and_then(Value::as_bool) == Some(false) {
            return Err(ForgeError::Status {
                status: 405,
                message: value
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("the pull request was not merged")
                    .chars()
                    .take(crate::limits::MAX_MESSAGE_LEN)
                    .collect(),
            });
        }
        Ok(MergeOutcome::Merged {
            sha: value.get("sha").and_then(Value::as_str).map(str::to_string),
        })
    }

    fn delete_branch(&mut self, repo: &RepoPath, branch: &str) -> Result<(), ForgeError> {
        check_branch(branch)?;
        self.send_bare(
            ApiMethod::Delete,
            &format!("{}/git/refs/heads/{}", Self::base(repo), encode_path(branch)),
        )
    }

    fn set_draft(&mut self, repo: &RepoPath, number: u64, draft: bool) -> Result<(), ForgeError> {
        let (id, is_draft) = self.node_of(repo, number)?;
        if is_draft == draft {
            return Ok(());
        }
        let query = if draft {
            "mutation($id: ID!) { convertPullRequestToDraft(input: {pullRequestId: $id}) { pullRequest { isDraft } } }"
        } else {
            "mutation($id: ID!) { markPullRequestReadyForReview(input: {pullRequestId: $id}) { pullRequest { isDraft } } }"
        };
        let (session, _) = self.parts_mut();
        graphql(session, query, &json!({ "id": id })).map(|_| ())
    }

    fn rerun(&mut self, repo: &RepoPath, run_id: &str, which: Rerun) -> Result<(), ForgeError> {
        check_numeric_id("the run id", run_id)?;
        let tail = match which {
            Rerun::All => "rerun",
            Rerun::Failed => "rerun-failed-jobs",
        };
        self.send_bare(
            ApiMethod::Post,
            &format!("{}/actions/runs/{run_id}/{tail}", Self::base(repo)),
        )
    }

    fn cancel_run(&mut self, repo: &RepoPath, run_id: &str) -> Result<(), ForgeError> {
        check_numeric_id("the run id", run_id)?;
        self.send_bare(
            ApiMethod::Post,
            &format!("{}/actions/runs/{run_id}/cancel", Self::base(repo)),
        )
    }

    fn set_thread_resolved(
        &mut self,
        repo: &RepoPath,
        number: u64,
        thread_id: &str,
        resolved: bool,
    ) -> Result<(), ForgeError> {
        let bad = || ForgeError::Limit(String::from("the thread id cannot be right"));
        if thread_id.is_empty()
            || thread_id.len() > MAX_NAME_LEN
            || !thread_id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        {
            return Err(bad());
        }
        let (session, _) = self.parts_mut();
        // The neutral thread id is the id of its first comment (digits); GraphQL names the thread
        // by its own id (`PRRT_...`), found through that comment.
        let node_id = if thread_id.bytes().all(|b| b.is_ascii_digit()) {
            let nodes = review_threads(session, repo, number)?;
            nodes
                .iter()
                .find(|n| {
                    n.pointer("/comments/nodes/0/databaseId").and_then(Value::as_u64).map(|d| d.to_string()).as_deref()
                        == Some(thread_id)
                })
                .and_then(|n| n.get("id").and_then(Value::as_str).map(str::to_string))
                .ok_or(ForgeError::NotFound)?
        } else {
            thread_id.to_string()
        };
        let query = if resolved {
            "mutation($id: ID!) { resolveReviewThread(input: {threadId: $id}) { thread { isResolved } } }"
        } else {
            "mutation($id: ID!) { unresolveReviewThread(input: {threadId: $id}) { thread { isResolved } } }"
        };
        graphql(session, query, &json!({ "id": node_id })).map(|_| ())
    }
}

#[cfg(test)]
#[path = "github_write_test.rs"]
mod github_write_test;
