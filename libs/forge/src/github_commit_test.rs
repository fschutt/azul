//! The provider's read of one commit with its files, on a scripted door and on the stand-in.

use std::sync::Arc;

use serde_json::json;

use super::*;
use crate::standin::StandIn;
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

fn scripted() -> (GithubProvider, Arc<ScriptedApi>) {
    let api = Arc::new(ScriptedApi::new(TransportKind::Http));
    let session = Session::new(Box::new(Shared(api.clone())), ApiRoot::github_com());
    (GithubProvider::new(session, "github.com"), api)
}

fn repo() -> RepoPath {
    RepoPath::new("acme", "payments-api")
}

fn commit_body(files: usize) -> serde_json::Value {
    let files: Vec<serde_json::Value> = (0..files)
        .map(|i| json!({"filename": format!("f{i}.go"), "status": "modified", "additions": 1, "deletions": 0, "patch": "@@ -1 +1 @@\n+x\n"}))
        .collect();
    json!({
        "sha": "a3f9c1d0000000000000000000000000000000aa",
        "html_url": "https://github.com/acme/payments-api/commit/a3f9c1d",
        "commit": {
            "message": "fix: retry on 503 from ledger\n\nAfter the second 503 the client waited with no cap.",
            "author": {"name": "mia-k", "date": "2026-12-09T10:00:00Z"},
            "committer": {"name": "mia-k", "date": "2026-12-09T10:00:00Z"},
        },
        "author": {"login": "mia-k", "id": 3, "type": "User"},
        "parents": [{"sha": "7be02f4000000000000000000000000000000bb"}],
        "files": files,
    })
}

#[test]
fn a_commit_asks_for_its_sha_and_maps_message_parents_and_files() {
    let (mut p, api) = scripted();
    api.push(Ok(api_reply(200, &[], &commit_body(2).to_string())));
    let detail = p.commit(&repo(), "a3f9c1d").expect("commit");
    let paths: Vec<String> = api.requests().into_iter().map(|r| r.path).collect();
    assert_eq!(paths, vec!["repos/acme/payments-api/commits/a3f9c1d"]);
    assert!(detail.commit.message.contains("no cap"), "the whole message, not the subject");
    assert_eq!(detail.commit.parents.len(), 1);
    assert_eq!(detail.commit.author.as_ref().map(|u| u.login.as_str()), Some("mia-k"));
    assert_eq!(detail.files.len(), 2);
    assert_eq!(detail.files[0].path, "f0.go");
    assert!(detail.files[0].patch.is_some());
    assert!(!detail.files_cut);
}

#[test]
fn a_commit_that_hit_the_hosts_file_limit_says_so() {
    let (mut p, api) = scripted();
    api.push(Ok(api_reply(200, &[], &commit_body(MAX_COMMIT_FILES).to_string())));
    let detail = p.commit(&repo(), "a3f9c1d").expect("commit");
    assert_eq!(detail.files.len(), MAX_COMMIT_FILES);
    assert!(detail.files_cut);
}

#[test]
fn a_commit_without_files_or_without_a_sha_is_handled() {
    let (mut p, api) = scripted();
    let mut body = commit_body(0);
    body.as_object_mut().map(|o| o.remove("files"));
    api.push(Ok(api_reply(200, &[], &body.to_string())));
    let detail = p.commit(&repo(), "a3f9c1d").expect("commit");
    assert!(detail.files.is_empty() && !detail.files_cut);

    api.push(Ok(api_reply(200, &[], &json!({"commit": {"message": "x"}}).to_string())));
    assert!(matches!(p.commit(&repo(), "x"), Err(ForgeError::Parse(_))));
}

#[test]
fn a_sha_with_odd_characters_is_encoded_in_the_path() {
    let (mut p, api) = scripted();
    api.push(Ok(api_reply(404, &[], "{\"message\": \"Not Found\"}")));
    assert_eq!(p.commit(&repo(), "a/b c"), Err(ForgeError::NotFound));
    let paths: Vec<String> = api.requests().into_iter().map(|r| r.path).collect();
    assert_eq!(paths, vec!["repos/acme/payments-api/commits/a%2Fb%20c"]);
}

fn stand_in() -> GithubProvider {
    let session = Session::new(Box::new(Arc::new(StandIn::payments_api(1_800_000_000_000))), ApiRoot::github_com());
    GithubProvider::new(session, "github.com")
}

#[test]
fn the_stand_in_serves_a_commit_by_short_and_by_full_sha() {
    let mut p = stand_in();
    let by_short = p.commit(&repo(), "a3f9c1d").expect("short");
    assert!(by_short.commit.message.starts_with("fix: retry on 503"));
    assert_eq!(by_short.files.len(), 2);
    assert_eq!(by_short.files[0].path, "internal/client.go");
    let patch = by_short.files[0].patch.as_deref().unwrap_or_default();
    assert!(patch.starts_with("@@ -41,7 +41,10 @@"));
    let by_full = p.commit(&repo(), &by_short.commit.sha).expect("full");
    assert_eq!(by_full, by_short);
    assert_eq!(by_short.commit.parents.len(), 1, "the commit before it");
    // A commit of the pull request is served too; an unknown one is not found.
    assert!(p.commit(&repo(), "4e1b9a2").is_ok());
    assert_eq!(p.commit(&repo(), "0000000"), Err(ForgeError::NotFound));
}
