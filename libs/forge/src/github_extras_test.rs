//! The GitHub extras: the exact paths, and the mapping of the shapes the host sends.

use std::sync::Arc;

use super::*;
use crate::http::Session;
use crate::testkit::{api_reply, ScriptedApi};
use crate::transport::{ApiReply, ApiRequest, ApiRoot, ApiTransport, TransportKind};

struct Shared(Arc<ScriptedApi>);

impl ApiTransport for Shared {
    fn kind(&self) -> TransportKind {
        TransportKind::Http
    }
    fn send(&self, request: &ApiRequest) -> Result<ApiReply, ForgeError> {
        self.0.send(request)
    }
}

fn provider() -> (GithubProvider, Arc<ScriptedApi>) {
    let api = Arc::new(ScriptedApi::new(TransportKind::Http));
    let session = Session::new(Box::new(Shared(api.clone())), ApiRoot::github_com());
    (GithubProvider::new(session, "github.com"), api)
}

fn reply(api: &ScriptedApi, status: u16, body: &Value) {
    api.push(Ok(api_reply(status, &[], &body.to_string())));
}

fn repo() -> RepoPath {
    RepoPath::new("acme", "payments-api")
}

fn paths(api: &ScriptedApi) -> Vec<(ApiMethod, String)> {
    api.requests().into_iter().map(|r| (r.method, r.path)).collect()
}

fn inbox() -> Value {
    json!([
        {"id": "1001", "unread": true, "reason": "review_requested", "updated_at": "2026-12-09T12:00:00Z",
         "subject": {"title": "Add login", "url": "https://api.github.com/repos/acme/payments-api/pulls/7", "type": "PullRequest"},
         "repository": {"full_name": "acme/payments-api"}},
        {"id": "1002", "unread": false, "reason": "mention", "updated_at": "2026-12-08T12:00:00Z",
         "subject": {"title": "Crash", "url": "https://api.github.com/repos/acme/payments-api/issues/412", "type": "Issue"},
         "repository": {"full_name": "acme/payments-api"}},
        {"id": "1003", "unread": true, "reason": "subscribed", "updated_at": "2026-12-07T12:00:00Z",
         "subject": {"title": "v1.0", "url": "https://api.github.com/repos/acme/payments-api/releases/55", "type": "Release"},
         "repository": {"full_name": "acme/payments-api"}},
        {"id": "1004", "unread": true, "reason": "ci_activity", "updated_at": "2026-12-06T12:00:00Z",
         "subject": {"title": "CI", "url": "https://api.github.com/repos/acme/payments-api/check-suites/9", "type": "CheckSuite"},
         "repository": {"full_name": "acme/payments-api"}},
        {"reason": "no id", "subject": {}}
    ])
}

#[test]
fn the_inbox_maps_each_subject_to_a_kind_a_number_and_a_website_address() {
    let (mut p, api) = provider();
    api.push(Ok(api_reply(200, &[("link", "<https://api.github.com/notifications?page=2>; rel=\"next\"")], &inbox().to_string())));
    let page = p.notifications(false, 1).expect("page");
    assert!(page.has_next);
    assert_eq!(page.items.len(), 4, "an entry without an id is left out");
    let first = &page.items[0];
    assert_eq!((first.kind, first.number, first.unread), (SubjectKind::Change, Some(7), true));
    assert_eq!(first.url, "https://github.com/acme/payments-api/pull/7");
    assert_eq!(page.items[1].url, "https://github.com/acme/payments-api/issues/412");
    assert_eq!((page.items[2].kind, page.items[2].number), (SubjectKind::Release, None));
    assert_eq!(page.items[2].url, "https://github.com/acme/payments-api/releases");
    assert_eq!(page.items[3].kind, SubjectKind::Other);
    assert_eq!(paths(&api), vec![(ApiMethod::Get, String::from("notifications?all=false&per_page=30&page=1"))]);
}

#[test]
fn read_entries_are_asked_for_with_all_and_a_page_below_one_is_page_one() {
    let (mut p, api) = provider();
    reply(&api, 200, &json!([]));
    p.notifications(true, 0).expect("page");
    assert_eq!(api.requests()[0].path, "notifications?all=true&per_page=30&page=1");
}

#[test]
fn an_entry_is_marked_read_and_the_whole_inbox_too() {
    let (mut p, api) = provider();
    api.push(Ok(api_reply(205, &[], "")));
    api.push(Ok(api_reply(205, &[], "")));
    p.mark_notification_done("1001").expect("read");
    p.mark_all_notifications_done().expect("all");
    assert_eq!(
        paths(&api),
        vec![
            (ApiMethod::Patch, String::from("notifications/threads/1001")),
            (ApiMethod::Put, String::from("notifications")),
        ]
    );
    assert_eq!(api.requests()[1].body.as_deref(), Some(br#"{"read":true}"#.as_slice()));
    assert!(p.mark_notification_done("1/../2").is_err());
    assert_eq!(api.requests().len(), 2);
}

#[test]
fn issue_search_adds_its_qualifiers_and_encodes_the_query() {
    let (mut p, api) = provider();
    reply(&api, 200, &json!({"total_count": 2, "items": [
        {"number": 412, "title": "Crash", "state": "open", "html_url": "https://github.com/acme/payments-api/issues/412",
         "repository_url": "https://api.github.com/repos/acme/payments-api"},
        {"number": 7, "title": "Add login", "state": "closed", "html_url": "https://github.com/acme/payments-api/pull/7",
         "repository_url": "https://api.github.com/repos/acme/payments-api", "pull_request": {"merged_at": "2026-12-01T00:00:00Z"}}
    ]}));
    let page = p.search(Some(&repo()), SearchScope::Issues, "retry budget", 1).expect("page");
    assert_eq!(page.total, Some(2));
    assert_eq!(page.hits[0].number, Some(412));
    assert_eq!(page.hits[0].state, Some(ItemState::Open));
    assert_eq!(page.hits[0].repo, "acme/payments-api");
    assert_eq!(page.hits[1].state, Some(ItemState::Merged));
    assert_eq!(
        api.requests()[0].path,
        "search/issues?q=retry%20budget%20is%3Aissue%20repo%3Aacme%2Fpayments-api&per_page=30&page=1"
    );
}

#[test]
fn change_search_asks_for_pull_requests_and_code_search_has_its_own_endpoint() {
    let (mut p, api) = provider();
    reply(&api, 200, &json!({"total_count": 0, "items": []}));
    reply(&api, 200, &json!({"total_count": 1, "items": [
        {"name": "client.go", "path": "internal/client.go", "html_url": "https://github.com/acme/payments-api/blob/main/internal/client.go",
         "repository": {"full_name": "acme/payments-api"},
         "text_matches": [{"fragment": "\n\nfunc (c *Client) Do() {\n  retry()"}]}
    ]}));
    p.search(None, SearchScope::Changes, "login", 2).expect("page");
    let code = p.search(Some(&repo()), SearchScope::Code, "Client", 1).expect("page");
    let requested = paths(&api);
    assert_eq!(requested[0].1, "search/issues?q=login%20is%3Apr&per_page=30&page=2");
    assert_eq!(requested[1].1, "search/code?q=Client%20repo%3Aacme%2Fpayments-api&per_page=30&page=1");
    assert_eq!(code.hits[0].path.as_deref(), Some("internal/client.go"));
    assert_eq!(code.hits[0].snippet.as_deref(), Some("func (c *Client) Do() {"));
}

#[test]
fn a_search_past_the_hosts_thousand_says_so() {
    let (mut p, api) = provider();
    reply(&api, 200, &json!({"total_count": 54321, "items": []}));
    let page = p.search(None, SearchScope::Issues, "x", 34).expect("page");
    assert!(page.host_limit_reached);
    reply(&api, 200, &json!({"total_count": 54321, "items": []}));
    assert!(!p.search(None, SearchScope::Issues, "x", 2).expect("page").host_limit_reached);
}

#[test]
fn a_bad_query_sends_nothing() {
    let (mut p, api) = provider();
    assert!(p.search(None, SearchScope::Issues, "  ", 1).is_err());
    assert!(p.search(None, SearchScope::Issues, &"x".repeat(300), 1).is_err());
    assert!(api.requests().is_empty());
}

#[test]
fn the_artifacts_of_a_run_come_with_a_download_path_of_our_own_making() {
    let (mut p, api) = provider();
    reply(&api, 200, &json!({"total_count": 2, "artifacts": [
        {"id": 11, "name": "coverage", "size_in_bytes": 2048, "expired": false, "created_at": "2026-12-09T12:00:00Z",
         "expires_at": "2027-03-09T12:00:00Z", "archive_download_url": "https://evil.example/x"},
        {"id": 12, "name": "old", "size_in_bytes": 1, "expired": true}
    ]}));
    let list = p.run_artifacts(&repo(), "9001").expect("artifacts");
    assert_eq!(list.len(), 2);
    assert_eq!((list[0].name.as_str(), list[0].size, list[0].expired), ("coverage", 2048, false));
    assert_eq!(list[0].download_path, "repos/acme/payments-api/actions/artifacts/11/zip");
    assert!(list[1].expired);
    assert_eq!(api.requests()[0].path, "repos/acme/payments-api/actions/runs/9001/artifacts?per_page=100");
    assert!(p.run_artifacts(&repo(), "9001/..").is_err());
}

#[test]
fn rules_become_neutral_rules() {
    let rules = rules_from(
        json!([
            {"type": "pull_request", "parameters": {"required_approving_review_count": 2, "require_code_owner_review": true}},
            {"type": "required_status_checks", "parameters": {"required_status_checks": [{"context": "build"}, {"context": "test"}]}},
            {"type": "non_fast_forward"}, {"type": "deletion"}, {"type": "required_linear_history"},
            {"type": "required_signatures"}, {"type": "update"}, {"type": "workflows"}, {"nothing": 1}
        ])
        .as_array()
        .expect("array"),
    );
    assert_eq!(
        rules,
        vec![
            ProtectionRule::RequiresReviews { count: Some(2) },
            ProtectionRule::CodeOwnerReview,
            ProtectionRule::RequiresChecks { names: vec![String::from("build"), String::from("test")] },
            ProtectionRule::BlocksForcePush,
            ProtectionRule::BlocksDeletion,
            ProtectionRule::LinearHistory,
            ProtectionRule::SignedCommits,
            ProtectionRule::PushRestricted,
            ProtectionRule::Other(String::from("workflows")),
        ]
    );
}

#[test]
fn protection_reads_the_branch_then_its_rules() {
    let (mut p, api) = provider();
    reply(&api, 200, &json!({"name": "feature/x", "protected": true}));
    reply(&api, 200, &json!([{"type": "deletion"}]));
    let found = p.protection(&repo(), "feature/x").expect("protection");
    assert!(found.protected);
    assert_eq!(found.rules, vec![ProtectionRule::BlocksDeletion]);
    assert_eq!(
        paths(&api),
        vec![
            (ApiMethod::Get, String::from("repos/acme/payments-api/branches/feature/x")),
            (ApiMethod::Get, String::from("repos/acme/payments-api/rules/branches/feature/x")),
        ]
    );
}

#[test]
fn a_host_without_the_rules_endpoint_leaves_the_branchs_own_answer() {
    let (mut p, api) = provider();
    reply(&api, 200, &json!({"name": "main", "protected": true, "protection": {"enabled": true, "required_status_checks": {"contexts": ["build"]}}}));
    reply(&api, 404, &json!({"message": "Not Found"}));
    let found = p.protection(&repo(), "main").expect("protection");
    assert_eq!(found.rules, vec![ProtectionRule::RequiresChecks { names: vec![String::from("build")] }]);
}

#[test]
fn an_unprotected_branch_is_ok_and_not_protected() {
    let (mut p, api) = provider();
    reply(&api, 200, &json!({"name": "dev", "protected": false}));
    reply(&api, 200, &json!([]));
    assert_eq!(p.protection(&repo(), "dev").expect("protection"), Protection { protected: false, rules: Vec::new() });
    assert!(p.protection(&repo(), "a..b").is_err());
}

#[test]
fn a_release_is_published_with_only_what_was_given() {
    let (mut p, api) = provider();
    reply(&api, 201, &json!({"tag_name": "v1.2.0", "name": "One two", "body": "Notes", "draft": true, "prerelease": false,
        "html_url": "https://github.com/acme/payments-api/releases/tag/v1.2.0", "created_at": "2026-12-09T12:00:00Z"}));
    let made = p
        .create_release(
            &repo(),
            &NewRelease { tag: String::from("v1.2.0"), name: String::from("One two"), body: String::from("Notes"), draft: true, prerelease: false, target: Some(String::from("main")) },
        )
        .expect("release");
    assert_eq!((made.tag.as_str(), made.draft), ("v1.2.0", true));
    let body: Value = serde_json::from_slice(api.requests()[0].body.as_deref().expect("body")).expect("json");
    assert_eq!(body, json!({"tag_name": "v1.2.0", "body": "Notes", "draft": true, "prerelease": false, "name": "One two", "target_commitish": "main"}));
    assert_eq!((api.requests()[0].method, api.requests()[0].path.as_str()), (ApiMethod::Post, "repos/acme/payments-api/releases"));
}

#[test]
fn a_release_is_deleted_by_the_id_of_its_tag() {
    let (mut p, api) = provider();
    reply(&api, 200, &json!({"id": 55, "tag_name": "v1.2.0"}));
    api.push(Ok(api_reply(204, &[], "")));
    p.delete_release(&repo(), "v1.2.0").expect("deleted");
    assert_eq!(
        paths(&api),
        vec![
            (ApiMethod::Get, String::from("repos/acme/payments-api/releases/tags/v1.2.0")),
            (ApiMethod::Delete, String::from("repos/acme/payments-api/releases/55")),
        ]
    );
}

#[test]
fn the_installations_of_a_github_app_are_listed() {
    let (mut p, api) = provider();
    reply(&api, 200, &json!({"total_count": 2, "installations": [
        {"id": 1, "account": {"login": "ada"}, "repository_selection": "all"},
        {"id": 2, "account": {"login": "acme"}, "repository_selection": "selected"},
        {"id": 3}
    ]}));
    let list = p.installations().expect("installations");
    assert_eq!(
        list,
        vec![
            Installation { id: String::from("1"), account: String::from("ada"), all_repositories: true },
            Installation { id: String::from("2"), account: String::from("acme"), all_repositories: false },
        ]
    );
    assert_eq!(api.requests()[0].path, "user/installations?per_page=100");
}
