//! [`Extras`] for GitLab: the to-do list is the inbox, scoped search, the artifacts of a
//! pipeline's jobs, protected branches, releases.

use serde_json::{json, Value};

use crate::error::ForgeError;
use crate::extras::{
    check_query, document, list_page, Artifact, Extras, Installation, NewRelease, Notification,
    Protection, ProtectionRule, SearchHit, SearchPage, SearchScope, SubjectKind, PER_PAGE,
};
use crate::github::{flag, id_text, nonempty, number, parse_err, text, when};
use crate::gitlab::{release_from, GitlabProvider};
use crate::model::{ItemState, Release};
use crate::provider::{Page, RepoPath};
use crate::transport::{ApiMethod, ApiRequest};
use crate::urlenc::encode_component;
use crate::write::{bare_request, check_numeric_id, check_ref, json_request};

/// One to-do entry.
#[must_use]
pub fn todo_from(v: &Value) -> Option<Notification> {
    let target = v.get("target");
    let kind = match text(v, "target_type").as_deref() {
        Some("Issue") => SubjectKind::Issue,
        Some("MergeRequest") => SubjectKind::Change,
        Some("Commit") => SubjectKind::Commit,
        _ => SubjectKind::Other,
    };
    let created = when(v, "created_at");
    Some(Notification {
        id: id_text(v, "id")?,
        repo: v.get("project").and_then(|p| nonempty(p, "path_with_namespace")).unwrap_or_default(),
        title: target.and_then(|t| text(t, "title")).unwrap_or_default(),
        kind,
        number: matches!(kind, SubjectKind::Issue | SubjectKind::Change)
            .then(|| target.and_then(|t| number(t, "iid")))
            .flatten(),
        reason: text(v, "action_name").unwrap_or_default(),
        unread: text(v, "state").as_deref() != Some("done"),
        updated_at: when(v, "updated_at").or(created)?,
        url: text(v, "target_url").unwrap_or_default(),
    })
}

fn hit_from(v: &Value, scope: SearchScope, known_repo: &str) -> Option<SearchHit> {
    if scope == SearchScope::Code {
        return Some(SearchHit {
            scope,
            repo: known_repo.to_string(),
            title: nonempty(v, "basename").or_else(|| nonempty(v, "filename"))?,
            number: None,
            state: None,
            path: nonempty(v, "path").or_else(|| nonempty(v, "filename")),
            snippet: text(v, "data").and_then(|d| d.lines().find(|l| !l.trim().is_empty()).map(str::to_string)),
            url: String::new(),
        });
    }
    let reference = v.get("references").and_then(|r| text(r, "full")).unwrap_or_default();
    let repo = if known_repo.is_empty() {
        reference.split(['#', '!']).next().unwrap_or_default().to_string()
    } else {
        known_repo.to_string()
    };
    let state = match text(v, "state").as_deref() {
        Some("merged") => ItemState::Merged,
        Some("closed") => ItemState::Closed,
        _ => ItemState::Open,
    };
    Some(SearchHit {
        scope,
        repo,
        title: text(v, "title").unwrap_or_default(),
        number: number(v, "iid"),
        state: Some(state),
        path: None,
        snippet: None,
        url: text(v, "web_url").unwrap_or_default(),
    })
}

/// The rules of a protected branch.
#[must_use]
pub fn rules_from(v: &Value) -> Vec<ProtectionRule> {
    let levels = |key: &str| -> Vec<u64> {
        v.get(key)
            .and_then(Value::as_array)
            .map(|l| l.iter().filter_map(|a| number(a, "access_level")).collect())
            .unwrap_or_default()
    };
    let mut rules = Vec::new();
    if v.get("allow_force_push").and_then(Value::as_bool) == Some(false) {
        rules.push(ProtectionRule::BlocksForcePush);
    }
    if flag(v, "code_owner_approval_required") {
        rules.push(ProtectionRule::CodeOwnerReview);
    }
    let push = levels("push_access_levels");
    if !push.is_empty() && !push.contains(&30) {
        rules.push(ProtectionRule::PushRestricted);
    }
    let merge = levels("merge_access_levels");
    if !merge.is_empty() && !merge.contains(&30) {
        rules.push(ProtectionRule::MergeRestricted);
    }
    rules
}

impl Extras for GitlabProvider {
    fn notifications(&mut self, all: bool, page: u32) -> Result<Page<Notification>, ForgeError> {
        // GitLab keeps the open and the done entries apart: `all` asks for the done ones.
        let state = if all { "done" } else { "pending" };
        let (session, _) = self.parts_mut();
        let (items, has_next) =
            list_page(session, &format!("todos?state={state}&per_page={PER_PAGE}&page={}", page.max(1)))?;
        Ok(Page { items: items.iter().filter_map(todo_from).collect(), has_next })
    }

    fn mark_notification_done(&mut self, id: &str) -> Result<(), ForgeError> {
        check_numeric_id("the to-do id", id)?;
        let (session, _) = self.parts_mut();
        session.send(&bare_request(ApiMethod::Post, &format!("todos/{id}/mark_as_done"))).map(|_| ())
    }

    fn mark_all_notifications_done(&mut self) -> Result<(), ForgeError> {
        let (session, _) = self.parts_mut();
        session.send(&bare_request(ApiMethod::Post, "todos/mark_as_done")).map(|_| ())
    }

    fn search(
        &mut self,
        repo: Option<&RepoPath>,
        scope: SearchScope,
        query: &str,
        page: u32,
    ) -> Result<SearchPage, ForgeError> {
        check_query(query)?;
        let word = match scope {
            SearchScope::Issues => "issues",
            SearchScope::Changes => "merge_requests",
            SearchScope::Code => "blobs",
        };
        let (prefix, known) = match repo {
            Some(repo) => (format!("{}/", Self::base(repo)), format!("{}/{}", repo.owner, repo.name)),
            None => (String::new(), String::new()),
        };
        let path = format!(
            "{prefix}search?scope={word}&search={}&per_page={PER_PAGE}&page={}",
            encode_component(query),
            page.max(1)
        );
        let (session, _) = self.parts_mut();
        let reply = session.get(&ApiRequest::get(&path))?;
        let has_next = reply.header("x-next-page").is_some_and(|n| !n.trim().is_empty())
            || reply.header("link").is_some_and(|h| crate::link::parse(h).next.is_some());
        let total = reply.header("x-total").and_then(|t| t.trim().parse().ok());
        let items = match crate::http::json::<Value>(&reply)? {
            Value::Array(items) => items,
            _ => return Err(parse_err("list of results")),
        };
        Ok(SearchPage {
            hits: items.iter().filter_map(|v| hit_from(v, scope, &known)).collect(),
            total,
            has_next,
            host_limit_reached: false,
        })
    }

    fn run_artifacts(&mut self, repo: &RepoPath, run_id: &str) -> Result<Vec<Artifact>, ForgeError> {
        check_numeric_id("the pipeline id", run_id)?;
        let base = Self::base(repo);
        let (session, _) = self.parts_mut();
        let (jobs, _) = list_page(session, &format!("{base}/pipelines/{run_id}/jobs?per_page=100"))?;
        Ok(jobs
            .iter()
            .filter_map(|job| {
                let file = job.get("artifacts_file").filter(|f| !f.is_null())?;
                let id = id_text(job, "id")?;
                let job_name = text(job, "name").unwrap_or_default();
                let filename = nonempty(file, "filename").unwrap_or_else(|| String::from("artifacts.zip"));
                Some(Artifact {
                    download_path: format!("{base}/jobs/{id}/artifacts"),
                    id,
                    name: format!("{job_name}: {filename}"),
                    size: number(file, "size").unwrap_or(0),
                    expired: false,
                    created_at: when(job, "finished_at"),
                    expires_at: when(job, "artifacts_expire_at"),
                })
            })
            .collect())
    }

    fn protection(&mut self, repo: &RepoPath, branch: &str) -> Result<Protection, ForgeError> {
        check_ref("the branch name", branch)?;
        let path = format!("{}/protected_branches/{}", Self::base(repo), encode_component(branch));
        let (session, _) = self.parts_mut();
        match document(session, &path) {
            Ok(v) => Ok(Protection { protected: true, rules: rules_from(&v) }),
            Err(ForgeError::NotFound) => Ok(Protection::default()),
            Err(other) => Err(other),
        }
    }

    fn create_release(&mut self, repo: &RepoPath, new: &NewRelease) -> Result<Release, ForgeError> {
        new.validate()?;
        if new.draft || new.prerelease {
            return Err(ForgeError::Limit(String::from(
                "GitLab has no draft or pre-release; publish a plain release",
            )));
        }
        let mut body = json!({ "tag_name": new.tag, "description": new.body });
        if !new.name.trim().is_empty() {
            body["name"] = json!(new.name);
        }
        if let Some(target) = &new.target {
            body["ref"] = json!(target);
        }
        let request = json_request(ApiMethod::Post, &format!("{}/releases", Self::base(repo)), &body)?;
        let (session, notes) = self.parts_mut();
        let reply = session.send(&request)?;
        let value: Value = crate::http::json(&reply)?;
        release_from(&value, notes).ok_or_else(|| parse_err("release"))
    }

    fn delete_release(&mut self, repo: &RepoPath, tag: &str) -> Result<(), ForgeError> {
        check_ref("the tag", tag)?;
        let path = format!("{}/releases/{}", Self::base(repo), encode_component(tag));
        let (session, _) = self.parts_mut();
        session.send(&bare_request(ApiMethod::Delete, &path)).map(|_| ())
    }

    fn installations(&mut self) -> Result<Vec<Installation>, ForgeError> {
        Err(ForgeError::Limit(String::from("GitLab has no app installations")))
    }
}

#[cfg(test)]
#[path = "gitlab_extras_test.rs"]
mod gitlab_extras_test;
