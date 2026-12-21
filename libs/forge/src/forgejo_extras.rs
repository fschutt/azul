//! The inbox, search, artifacts, branch protection and releases of Forgejo and Gitea
//! ([`crate::extras::Extras`]). The API searches issues and pull requests, not code, and has no
//! apps that are installed on an account; both are refused with a reason.

use serde_json::{json, Value};

use crate::error::ForgeError;
use crate::extras::{
    check_query, document, number_in_url, Artifact, Extras, Installation, NewRelease,
    Notification, Protection, ProtectionRule, SearchHit, SearchPage, SearchScope, SubjectKind, PER_PAGE,
};
use crate::forgejo::{lacks, ForgejoProvider};
use crate::github::{flag, id_text, nonempty, number, parse_err, release_from, text, when};
use crate::http::json;
use crate::model::{ItemState, Release};
use crate::provider::{Page, RepoPath};
use crate::transport::{ApiMethod, ApiRequest};
use crate::urlenc::{encode_component, encode_path};
use crate::write::{check_branch, check_numeric_id, check_ref};

fn notification_from(v: &Value) -> Option<Notification> {
    let subject = v.get("subject")?;
    let kind = match text(subject, "type").as_deref() {
        Some("Issue") => SubjectKind::Issue,
        Some("Pull") => SubjectKind::Change,
        Some("Commit") => SubjectKind::Commit,
        _ => SubjectKind::Other,
    };
    Some(Notification {
        id: id_text(v, "id")?,
        repo: v.get("repository").and_then(|r| nonempty(r, "full_name")).unwrap_or_default(),
        title: text(subject, "title").unwrap_or_default(),
        kind,
        number: match kind {
            SubjectKind::Issue | SubjectKind::Change => {
                nonempty(subject, "url").and_then(|u| number_in_url(&u))
            }
            _ => None,
        },
        // The server does not say why.
        reason: String::new(),
        unread: flag(v, "unread"),
        updated_at: when(v, "updated_at").unwrap_or(0),
        url: nonempty(subject, "html_url").unwrap_or_default(),
    })
}

fn hit_from(v: &Value, scope: SearchScope) -> Option<SearchHit> {
    let merged = v.get("pull_request").is_some_and(|p| flag(p, "merged"));
    Some(SearchHit {
        scope,
        repo: v.get("repository").and_then(|r| nonempty(r, "full_name")).unwrap_or_default(),
        title: text(v, "title")?,
        number: number(v, "number"),
        state: Some(match text(v, "state").as_deref() {
            _ if merged => ItemState::Merged,
            Some("closed") => ItemState::Closed,
            _ => ItemState::Open,
        }),
        path: None,
        snippet: None,
        url: nonempty(v, "html_url").unwrap_or_default(),
    })
}

/// The rules of a branch (`branches/<name>`) and, when the account may read it, of its protection.
fn rules_from(branch: &Value, rule: Option<&Value>) -> Vec<ProtectionRule> {
    let mut out = Vec::new();
    let approvals = number(branch, "required_approvals").unwrap_or(0);
    if approvals > 0 {
        out.push(ProtectionRule::RequiresReviews {
            count: Some(u32::try_from(approvals).unwrap_or(u32::MAX)),
        });
    }
    if flag(branch, "enable_status_check") {
        let names = branch
            .get("status_check_contexts")
            .and_then(Value::as_array)
            .map(|l| l.iter().filter_map(Value::as_str).map(str::to_string).collect())
            .unwrap_or_default();
        out.push(ProtectionRule::RequiresChecks { names });
    }
    // A protected branch refuses a forced push and its deletion.
    out.push(ProtectionRule::BlocksForcePush);
    out.push(ProtectionRule::BlocksDeletion);
    if let Some(rule) = rule {
        if flag(rule, "require_signed_commits") {
            out.push(ProtectionRule::SignedCommits);
        }
        if !flag(rule, "enable_push") || flag(rule, "enable_push_whitelist") {
            out.push(ProtectionRule::PushRestricted);
        }
        if flag(rule, "enable_merge_whitelist") {
            out.push(ProtectionRule::MergeRestricted);
        }
    }
    out
}

impl Extras for ForgejoProvider {
    fn notifications(&mut self, all: bool, page: u32) -> Result<Page<Notification>, ForgeError> {
        let path = format!("notifications?all={all}&limit={PER_PAGE}&page={}", page.max(1));
        let (items, has_next) = self.page_of(&path)?;
        Ok(Page {
            items: items.iter().filter_map(notification_from).collect(),
            has_next,
        })
    }

    fn mark_notification_done(&mut self, id: &str) -> Result<(), ForgeError> {
        check_numeric_id("the notification id", id)?;
        self.send_bare(ApiMethod::Patch, &format!("notifications/threads/{id}"))
    }

    fn mark_all_notifications_done(&mut self) -> Result<(), ForgeError> {
        self.send_bare(ApiMethod::Put, "notifications?all=true")
    }

    fn search(
        &mut self,
        repo: Option<&RepoPath>,
        scope: SearchScope,
        query: &str,
        page: u32,
    ) -> Result<SearchPage, ForgeError> {
        check_query(query)?;
        let kind = match scope {
            SearchScope::Issues => "issues",
            SearchScope::Changes => "pulls",
            SearchScope::Code => return Err(lacks("searching code")),
        };
        let place = match repo {
            Some(repo) => format!("{}/issues", Self::base(repo)),
            None => String::from("repos/issues/search"),
        };
        let path = format!(
            "{place}?state=all&type={kind}&q={}&limit={PER_PAGE}&page={}",
            encode_component(query),
            page.max(1)
        );
        let reply = self.parts_mut().0.get(&ApiRequest::get(&path).listing())?;
        let Value::Array(items) = json::<Value>(&reply)? else {
            return Err(parse_err("search results"));
        };
        Ok(SearchPage {
            hits: items.iter().filter_map(|v| hit_from(v, scope)).collect(),
            total: reply.header("x-total-count").and_then(|n| n.trim().parse().ok()),
            has_next: reply.header("link").is_some_and(|h| crate::link::parse(h).next.is_some()),
            host_limit_reached: false,
        })
    }

    fn run_artifacts(&mut self, repo: &RepoPath, run_id: &str) -> Result<Vec<Artifact>, ForgeError> {
        check_numeric_id("the run id", run_id)?;
        let base = Self::base(repo);
        let value = document(self.parts_mut().0, &format!("{base}/actions/runs/{run_id}/artifacts"))?;
        let list = value
            .get("artifacts")
            .and_then(Value::as_array)
            .or_else(|| value.as_array())
            .map_or(&[][..], Vec::as_slice);
        Ok(list
            .iter()
            .filter_map(|v| {
                let id = id_text(v, "id")?;
                Some(Artifact {
                    name: nonempty(v, "name")?,
                    size: number(v, "size_in_bytes").unwrap_or(0),
                    expired: flag(v, "expired"),
                    created_at: when(v, "created_at").filter(|t| *t > 0),
                    expires_at: when(v, "expires_at").filter(|t| *t > 0),
                    download_path: format!("{base}/actions/artifacts/{id}/zip"),
                    id,
                })
            })
            .collect())
    }

    fn protection(&mut self, repo: &RepoPath, branch: &str) -> Result<Protection, ForgeError> {
        check_branch(branch)?;
        let base = Self::base(repo);
        let value = document(self.parts_mut().0, &format!("{base}/branches/{}", encode_path(branch)))?;
        if !flag(&value, "protected") {
            return Ok(Protection::default());
        }
        // The full rule is for the repository's admins; without it the branch says enough.
        let rule = nonempty(&value, "effective_branch_protection_name").and_then(|name| {
            document(self.parts_mut().0, &format!("{base}/branch_protections/{}", encode_component(&name))).ok()
        });
        Ok(Protection {
            protected: true,
            rules: rules_from(&value, rule.as_ref()),
        })
    }

    fn create_release(&mut self, repo: &RepoPath, new: &NewRelease) -> Result<Release, ForgeError> {
        new.validate()?;
        let mut body = json!({
            "tag_name": new.tag, "name": new.name, "body": new.body,
            "draft": new.draft, "prerelease": new.prerelease,
        });
        if let Some(target) = &new.target {
            body["target_commitish"] = json!(target);
        }
        let value = self.send_json(ApiMethod::Post, &format!("{}/releases", Self::base(repo)), &body)?;
        release_from(&value, self.parts_mut().1).ok_or_else(|| parse_err("release"))
    }

    fn delete_release(&mut self, repo: &RepoPath, tag: &str) -> Result<(), ForgeError> {
        check_ref("the tag", tag)?;
        let base = Self::base(repo);
        let release = document(self.parts_mut().0, &format!("{base}/releases/tags/{}", encode_path(tag)))?;
        let id = id_text(&release, "id").ok_or_else(|| parse_err("release id"))?;
        self.send_bare(ApiMethod::Delete, &format!("{base}/releases/{id}"))
    }

    fn installations(&mut self) -> Result<Vec<Installation>, ForgeError> {
        Err(lacks("installed apps"))
    }
}
