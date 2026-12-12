//! [`Extras`] for GitHub: the inbox (`notifications`), search, the artifacts of a run, the rules of
//! a branch (the `rules/branches` endpoint reads for anyone who may read the repository), releases,
//! and the installations of a GitHub App.

use serde_json::{json, Value};

use crate::error::ForgeError;
use crate::extras::{
    check_query, document, list_page, number_in_url, Artifact, Extras, Installation, NewRelease,
    Notification, Protection, ProtectionRule, SearchHit, SearchPage, SearchScope, SubjectKind,
    PER_PAGE, SEARCH_RESULT_CAP,
};
use crate::github::{flag, id_text, nonempty, number, parse_err, release_from, text, when, GithubProvider};
use crate::model::{ItemState, Release};
use crate::provider::{Page, RepoPath};
use crate::transport::ApiMethod;
use crate::urlenc::{encode_component, encode_path};
use crate::write::{bare_request, check_numeric_id, check_ref, json_request};

/// One inbox entry. `host` builds the website address, which the inbox does not carry.
#[must_use]
pub fn notification_from(v: &Value, host: &str) -> Option<Notification> {
    let subject = v.get("subject")?;
    let repo = v.get("repository").and_then(|r| nonempty(r, "full_name")).unwrap_or_default();
    let api_url = text(subject, "url").unwrap_or_default();
    let kind = match text(subject, "type").as_deref() {
        Some("Issue") => SubjectKind::Issue,
        Some("PullRequest") => SubjectKind::Change,
        Some("Release") => SubjectKind::Release,
        Some("Commit") => SubjectKind::Commit,
        _ => SubjectKind::Other,
    };
    let last = api_url.rsplit('/').next().unwrap_or_default();
    let url = match kind {
        SubjectKind::Issue => format!("https://{host}/{repo}/issues/{last}"),
        SubjectKind::Change => format!("https://{host}/{repo}/pull/{last}"),
        SubjectKind::Commit => format!("https://{host}/{repo}/commit/{last}"),
        SubjectKind::Release => format!("https://{host}/{repo}/releases"),
        SubjectKind::Other => format!("https://{host}/{repo}"),
    };
    Some(Notification {
        id: id_text(v, "id")?,
        repo,
        title: text(subject, "title").unwrap_or_default(),
        kind,
        number: matches!(kind, SubjectKind::Issue | SubjectKind::Change).then(|| number_in_url(&api_url)).flatten(),
        reason: text(v, "reason").unwrap_or_default(),
        unread: flag(v, "unread"),
        updated_at: when(v, "updated_at")?,
        url,
    })
}

fn hit_from(v: &Value, scope: SearchScope) -> Option<SearchHit> {
    let repo = match scope {
        SearchScope::Code => v.get("repository").and_then(|r| nonempty(r, "full_name")),
        _ => text(v, "repository_url")
            .and_then(|u| u.split_once("/repos/").map(|(_, rest)| rest.to_string())),
    }
    .unwrap_or_default();
    let url = text(v, "html_url").unwrap_or_default();
    if scope == SearchScope::Code {
        return Some(SearchHit {
            scope,
            repo,
            title: nonempty(v, "name")?,
            number: None,
            state: None,
            path: nonempty(v, "path"),
            snippet: v
                .get("text_matches")
                .and_then(Value::as_array)
                .and_then(|m| m.first())
                .and_then(|m| text(m, "fragment"))
                .and_then(|f| f.lines().find(|l| !l.trim().is_empty()).map(str::to_string)),
            url,
        });
    }
    let merged = v.get("pull_request").and_then(|p| nonempty(p, "merged_at")).is_some();
    let state = match text(v, "state").as_deref() {
        _ if merged => ItemState::Merged,
        Some("closed") => ItemState::Closed,
        _ => ItemState::Open,
    };
    Some(SearchHit {
        scope,
        repo,
        title: text(v, "title").unwrap_or_default(),
        number: number(v, "number"),
        state: Some(state),
        path: None,
        snippet: None,
        url,
    })
}

/// The rules of `rules/branches/<branch>` as neutral rules.
#[must_use]
pub fn rules_from(list: &[Value]) -> Vec<ProtectionRule> {
    let mut out = Vec::new();
    for rule in list {
        let parameters = rule.get("parameters");
        let param = |key: &str| parameters.and_then(|p| p.get(key));
        match text(rule, "type").as_deref() {
            Some("pull_request") => {
                let approvals = param("required_approving_review_count")
                    .and_then(Value::as_u64)
                    .map(|n| u32::try_from(n).unwrap_or(u32::MAX));
                out.push(ProtectionRule::RequiresReviews { count: approvals });
                if param("require_code_owner_review").and_then(Value::as_bool) == Some(true) {
                    out.push(ProtectionRule::CodeOwnerReview);
                }
            }
            Some("required_status_checks") => {
                let names = param("required_status_checks")
                    .and_then(Value::as_array)
                    .map(|l| l.iter().filter_map(|c| nonempty(c, "context")).collect())
                    .unwrap_or_default();
                out.push(ProtectionRule::RequiresChecks { names });
            }
            Some("non_fast_forward") => out.push(ProtectionRule::BlocksForcePush),
            Some("deletion") => out.push(ProtectionRule::BlocksDeletion),
            Some("required_linear_history") => out.push(ProtectionRule::LinearHistory),
            Some("required_signatures") => out.push(ProtectionRule::SignedCommits),
            Some("update") => out.push(ProtectionRule::PushRestricted),
            Some(other) => out.push(ProtectionRule::Other(other.chars().take(64).collect())),
            None => {}
        }
    }
    out
}

impl Extras for GithubProvider {
    fn notifications(&mut self, all: bool, page: u32) -> Result<Page<Notification>, ForgeError> {
        let host = self.host().to_string();
        let (session, _) = self.parts_mut();
        let (items, has_next) =
            list_page(session, &format!("notifications?all={all}&per_page={PER_PAGE}&page={}", page.max(1)))?;
        Ok(Page { items: items.iter().filter_map(|v| notification_from(v, &host)).collect(), has_next })
    }

    fn mark_notification_done(&mut self, id: &str) -> Result<(), ForgeError> {
        check_numeric_id("the notification id", id)?;
        let (session, _) = self.parts_mut();
        session.send(&bare_request(ApiMethod::Patch, &format!("notifications/threads/{id}"))).map(|_| ())
    }

    fn mark_all_notifications_done(&mut self) -> Result<(), ForgeError> {
        let request = json_request(ApiMethod::Put, "notifications", &json!({ "read": true }))?;
        let (session, _) = self.parts_mut();
        session.send(&request).map(|_| ())
    }

    fn search(
        &mut self,
        repo: Option<&RepoPath>,
        scope: SearchScope,
        query: &str,
        page: u32,
    ) -> Result<SearchPage, ForgeError> {
        check_query(query)?;
        let (endpoint, kind) = match scope {
            SearchScope::Issues => ("search/issues", " is:issue"),
            SearchScope::Changes => ("search/issues", " is:pr"),
            SearchScope::Code => ("search/code", ""),
        };
        let mut q = format!("{query}{kind}");
        if let Some(repo) = repo {
            q.push_str(&format!(" repo:{}/{}", repo.owner, repo.name));
        }
        let path = format!(
            "{endpoint}?q={}&per_page={PER_PAGE}&page={}",
            encode_component(&q),
            page.max(1)
        );
        let (session, _) = self.parts_mut();
        let reply = session.get(&crate::transport::ApiRequest::get(&path))?;
        let has_next = reply.header("link").is_some_and(|h| crate::link::parse(h).next.is_some());
        let value: Value = crate::http::json(&reply)?;
        let items = value.get("items").and_then(Value::as_array).ok_or_else(|| parse_err("list of results"))?;
        let total = number(&value, "total_count");
        Ok(SearchPage {
            hits: items.iter().filter_map(|v| hit_from(v, scope)).collect(),
            total,
            has_next,
            host_limit_reached: total.is_some_and(|t| t > SEARCH_RESULT_CAP)
                && u64::from(page.max(1)) * u64::from(PER_PAGE) >= SEARCH_RESULT_CAP,
        })
    }

    fn run_artifacts(&mut self, repo: &RepoPath, run_id: &str) -> Result<Vec<Artifact>, ForgeError> {
        check_numeric_id("the run id", run_id)?;
        let base = Self::base(repo);
        let (session, _) = self.parts_mut();
        let value = document(session, &format!("{base}/actions/runs/{run_id}/artifacts?per_page=100"))?;
        let list = value.get("artifacts").and_then(Value::as_array).ok_or_else(|| parse_err("list of artifacts"))?;
        Ok(list
            .iter()
            .filter_map(|a| {
                let id = id_text(a, "id")?;
                Some(Artifact {
                    download_path: format!("{base}/actions/artifacts/{id}/zip"),
                    id,
                    name: text(a, "name").unwrap_or_default(),
                    size: number(a, "size_in_bytes").unwrap_or(0),
                    expired: flag(a, "expired"),
                    created_at: when(a, "created_at"),
                    expires_at: when(a, "expires_at"),
                })
            })
            .collect())
    }

    fn protection(&mut self, repo: &RepoPath, branch: &str) -> Result<Protection, ForgeError> {
        check_ref("the branch name", branch)?;
        let base = Self::base(repo);
        let encoded = encode_path(branch);
        let (session, _) = self.parts_mut();
        let info = document(session, &format!("{base}/branches/{encoded}"))?;
        // The rules endpoint answers anyone who may read the repository. A host that does not
        // have it (an older Enterprise) or an account that may not see it leaves the answer of
        // the branch itself.
        let rules = match list_page(session, &format!("{base}/rules/branches/{encoded}")) {
            Ok((list, _)) => rules_from(&list),
            Err(ForgeError::NotFound | ForgeError::Forbidden { .. }) => Vec::new(),
            Err(other) => return Err(other),
        };
        let mut rules = rules;
        let classic_checks: Vec<String> = info
            .get("protection")
            .and_then(|p| p.get("required_status_checks"))
            .and_then(|c| c.get("contexts"))
            .and_then(Value::as_array)
            .map(|l| l.iter().filter_map(|c| c.as_str().map(str::to_string)).collect())
            .unwrap_or_default();
        if !classic_checks.is_empty() && !rules.iter().any(|r| matches!(r, ProtectionRule::RequiresChecks { .. })) {
            rules.push(ProtectionRule::RequiresChecks { names: classic_checks });
        }
        Ok(Protection { protected: flag(&info, "protected") || !rules.is_empty(), rules })
    }

    fn create_release(&mut self, repo: &RepoPath, new: &NewRelease) -> Result<Release, ForgeError> {
        new.validate()?;
        let mut body = json!({
            "tag_name": new.tag,
            "body": new.body,
            "draft": new.draft,
            "prerelease": new.prerelease,
        });
        if !new.name.trim().is_empty() {
            body["name"] = json!(new.name);
        }
        if let Some(target) = &new.target {
            body["target_commitish"] = json!(target);
        }
        let request = json_request(ApiMethod::Post, &format!("{}/releases", Self::base(repo)), &body)?;
        let (session, notes) = self.parts_mut();
        let reply = session.send(&request)?;
        let value: Value = crate::http::json(&reply)?;
        release_from(&value, notes).ok_or_else(|| parse_err("release"))
    }

    fn delete_release(&mut self, repo: &RepoPath, tag: &str) -> Result<(), ForgeError> {
        check_ref("the tag", tag)?;
        let base = Self::base(repo);
        let (session, _) = self.parts_mut();
        let release = document(session, &format!("{base}/releases/tags/{}", encode_path(tag)))?;
        let id = number(&release, "id").ok_or_else(|| parse_err("release id"))?;
        session.send(&bare_request(ApiMethod::Delete, &format!("{base}/releases/{id}"))).map(|_| ())
    }

    fn installations(&mut self) -> Result<Vec<Installation>, ForgeError> {
        let (session, _) = self.parts_mut();
        let value = document(session, "user/installations?per_page=100")?;
        let list = value
            .get("installations")
            .and_then(Value::as_array)
            .ok_or_else(|| parse_err("list of installations"))?;
        Ok(list
            .iter()
            .filter_map(|i| {
                Some(Installation {
                    id: id_text(i, "id")?,
                    account: i.get("account").and_then(|a| nonempty(a, "login"))?,
                    all_repositories: text(i, "repository_selection").as_deref() == Some("all"),
                })
            })
            .collect())
    }
}

#[cfg(test)]
#[path = "github_extras_test.rs"]
mod github_extras_test;
