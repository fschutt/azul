//! The GitLab extras: the exact paths, and the mapping of the shapes the host sends.

use std::sync::Arc;

use super::*;
use crate::http::Session;
use crate::testkit::{api_reply, ScriptedApi};
use crate::transport::{ApiReply, ApiRoot, ApiTransport, TransportKind};

struct Shared(Arc<ScriptedApi>);

impl ApiTransport for Shared {
    fn kind(&self) -> TransportKind {
        TransportKind::Http
    }
    fn send(&self, request: &ApiRequest) -> Result<ApiReply, ForgeError> {
        self.0.send(request)
    }
}

fn provider() -> (GitlabProvider, Arc<ScriptedApi>) {
    let api = Arc::new(ScriptedApi::new(TransportKind::Http));
    let session = Session::new(Box::new(Shared(api.clone())), ApiRoot::gitlab("gitlab.com").expect("root"));
    (GitlabProvider::new(session, "gitlab.com"), api)
}

fn reply(api: &ScriptedApi, status: u16, body: &Value) {
    api.push(Ok(api_reply(status, &[], &body.to_string())));
}

fn repo() -> RepoPath {
    RepoPath::new("acme", "payments-api")
}

const BASE: &str = "projects/acme%2Fpayments-api";

fn paths(api: &ScriptedApi) -> Vec<(ApiMethod, String)> {
    api.requests().into_iter().map(|r| (r.method, r.path)).collect()
}

#[test]
fn the_todo_list_is_the_inbox() {
    let (mut p, api) = provider();
    api.push(Ok(api_reply(
        200,
        &[("x-next-page", "2")],
        &json!([
            {"id": 5, "action_name": "review_requested", "state": "pending", "target_type": "MergeRequest",
             "target": {"iid": 7, "title": "Add login"}, "target_url": "https://gitlab.com/acme/payments-api/-/merge_requests/7",
             "project": {"path_with_namespace": "acme/payments-api"}, "created_at": "2026-12-09T12:00:00Z"},
            {"id": 6, "action_name": "mentioned", "state": "done", "target_type": "Issue",
             "target": {"iid": 412, "title": "Crash"}, "created_at": "2026-12-08T12:00:00Z", "updated_at": "2026-12-08T13:00:00Z",
             "project": {"path_with_namespace": "acme/payments-api"}},
            {"id": 7, "action_name": "build_failed", "state": "pending", "target_type": "Pipeline", "created_at": "2026-12-07T12:00:00Z"},
            {"state": "pending"}
        ])
        .to_string(),
    )));
    let page = p.notifications(false, 1).expect("page");
    assert!(page.has_next);
    assert_eq!(page.items.len(), 3);
    assert_eq!((page.items[0].kind, page.items[0].number, page.items[0].unread), (SubjectKind::Change, Some(7), true));
    assert_eq!(page.items[0].repo, "acme/payments-api");
    assert_eq!((page.items[1].number, page.items[1].unread), (Some(412), false));
    assert_eq!(page.items[2].kind, SubjectKind::Other);
    assert_eq!(paths(&api), vec![(ApiMethod::Get, String::from("todos?state=pending&per_page=30&page=1"))]);
}

#[test]
fn all_asks_for_the_done_list_and_entries_are_marked_done() {
    let (mut p, api) = provider();
    reply(&api, 200, &json!([]));
    p.notifications(true, 3).expect("page");
    api.push(Ok(api_reply(200, &[], "{}")));
    api.push(Ok(api_reply(204, &[], "")));
    p.mark_notification_done("5").expect("done");
    p.mark_all_notifications_done().expect("all");
    assert_eq!(
        paths(&api),
        vec![
            (ApiMethod::Get, String::from("todos?state=done&per_page=30&page=3")),
            (ApiMethod::Post, String::from("todos/5/mark_as_done")),
            (ApiMethod::Post, String::from("todos/mark_as_done")),
        ]
    );
    assert!(p.mark_notification_done("x").is_err());
}

#[test]
fn a_project_search_names_its_scope_and_the_total_comes_from_the_header() {
    let (mut p, api) = provider();
    api.push(Ok(api_reply(
        200,
        &[("x-total", "41"), ("x-next-page", "2")],
        &json!([{"iid": 12, "title": "Crash", "state": "opened", "web_url": "https://gitlab.com/acme/payments-api/-/issues/12"},
                {"iid": 7, "title": "Add login", "state": "merged", "web_url": "u"}])
        .to_string(),
    )));
    let page = p.search(Some(&repo()), SearchScope::Issues, "retry budget", 1).expect("page");
    assert_eq!((page.total, page.has_next), (Some(41), true));
    assert_eq!((page.hits[0].number, page.hits[0].state), (Some(12), Some(ItemState::Open)));
    assert_eq!(page.hits[1].state, Some(ItemState::Merged));
    assert_eq!(page.hits[0].repo, "acme/payments-api");
    assert_eq!(api.requests()[0].path, format!("{BASE}/search?scope=issues&search=retry%20budget&per_page=30&page=1"));
}

#[test]
fn a_search_across_the_host_reads_the_project_from_the_reference() {
    let (mut p, api) = provider();
    reply(&api, 200, &json!([{"iid": 3, "title": "t", "state": "opened", "references": {"full": "group/sub/proj!3"}}]));
    let page = p.search(None, SearchScope::Changes, "x", 1).expect("page");
    assert_eq!(page.hits[0].repo, "group/sub/proj");
    assert_eq!(api.requests()[0].path, "search?scope=merge_requests&search=x&per_page=30&page=1");
}

#[test]
fn a_code_search_returns_files_and_the_first_line_that_matched() {
    let (mut p, api) = provider();
    reply(&api, 200, &json!([{"basename": "client", "filename": "internal/client.go", "path": "internal/client.go", "startline": 40, "data": "\nfunc Do() {\n"}]));
    let page = p.search(Some(&repo()), SearchScope::Code, "Do", 1).expect("page");
    assert_eq!(page.hits[0].path.as_deref(), Some("internal/client.go"));
    assert_eq!(page.hits[0].snippet.as_deref(), Some("func Do() {"));
    assert!(api.requests()[0].path.contains("scope=blobs"));
}

#[test]
fn a_bad_query_sends_nothing() {
    let (mut p, api) = provider();
    assert!(p.search(None, SearchScope::Issues, "", 1).is_err());
    assert!(api.requests().is_empty());
}

#[test]
fn the_artifacts_of_a_pipeline_are_those_of_its_jobs() {
    let (mut p, api) = provider();
    reply(&api, 200, &json!([
        {"id": 31, "name": "build", "finished_at": "2026-12-09T12:00:00Z", "artifacts_expire_at": "2027-01-09T12:00:00Z",
         "artifacts_file": {"filename": "artifacts.zip", "size": 4096}},
        {"id": 32, "name": "lint", "artifacts_file": null},
        {"id": 33, "name": "test"}
    ]));
    let list = p.run_artifacts(&repo(), "900").expect("artifacts");
    assert_eq!(list.len(), 1);
    assert_eq!((list[0].name.as_str(), list[0].size), ("build: artifacts.zip", 4096));
    assert_eq!(list[0].download_path, format!("{BASE}/jobs/31/artifacts"));
    assert!(list[0].expires_at.is_some());
    assert_eq!(api.requests()[0].path, format!("{BASE}/pipelines/900/jobs?per_page=100"));
}

#[test]
fn a_protected_branch_gives_its_rules() {
    let (mut p, api) = provider();
    reply(&api, 200, &json!({"name": "main", "allow_force_push": false, "code_owner_approval_required": true,
        "push_access_levels": [{"access_level": 40}], "merge_access_levels": [{"access_level": 30}, {"access_level": 40}]}));
    let found = p.protection(&repo(), "main").expect("protection");
    assert!(found.protected);
    assert_eq!(
        found.rules,
        vec![ProtectionRule::BlocksForcePush, ProtectionRule::CodeOwnerReview, ProtectionRule::PushRestricted]
    );
    assert_eq!(api.requests()[0].path, format!("{BASE}/protected_branches/main"));
}

#[test]
fn a_branch_with_a_slash_is_one_path_segment_and_a_missing_protection_is_none() {
    let (mut p, api) = provider();
    reply(&api, 404, &json!({"message": "404 Not found"}));
    assert_eq!(p.protection(&repo(), "feature/x").expect("protection"), Protection::default());
    assert_eq!(api.requests()[0].path, format!("{BASE}/protected_branches/feature%2Fx"));
}

#[test]
fn a_release_is_published_without_drafts_and_deleted_by_tag() {
    let (mut p, api) = provider();
    reply(&api, 201, &json!({"tag_name": "v1.2.0", "name": "One two", "description": "Notes", "created_at": "2026-12-09T12:00:00Z",
        "_links": {"self": "https://gitlab.com/acme/payments-api/-/releases/v1.2.0"}}));
    let made = p
        .create_release(&repo(), &NewRelease { tag: String::from("v1.2.0"), name: String::from("One two"), body: String::from("Notes"), target: Some(String::from("main")), ..NewRelease::default() })
        .expect("release");
    assert_eq!(made.tag, "v1.2.0");
    let body: Value = serde_json::from_slice(api.requests()[0].body.as_deref().expect("body")).expect("json");
    assert_eq!(body, json!({"tag_name": "v1.2.0", "description": "Notes", "name": "One two", "ref": "main"}));
    api.push(Ok(api_reply(200, &[], "{}")));
    p.delete_release(&repo(), "v1.2.0").expect("deleted");
    assert_eq!(paths(&api)[1], (ApiMethod::Delete, format!("{BASE}/releases/v1.2.0")));
}

#[test]
fn drafts_and_prereleases_are_refused_before_sending() {
    let (mut p, api) = provider();
    let draft = NewRelease { tag: String::from("v1"), draft: true, ..NewRelease::default() };
    let pre = NewRelease { tag: String::from("v1"), prerelease: true, ..NewRelease::default() };
    assert!(matches!(p.create_release(&repo(), &draft), Err(ForgeError::Limit(_))));
    assert!(matches!(p.create_release(&repo(), &pre), Err(ForgeError::Limit(_))));
    assert!(api.requests().is_empty());
}

#[test]
fn gitlab_has_no_app_installations() {
    let (mut p, api) = provider();
    assert!(matches!(p.installations(), Err(ForgeError::Limit(_))));
    assert!(api.requests().is_empty());
}
