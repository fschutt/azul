//! Public keys only: what is let through, what is refused without repeating it, and the exact
//! calls for both hosts.

use std::sync::Arc;

use super::*;
use crate::http::Session;
use crate::testkit::{api_reply, ScriptedApi};
use crate::transport::{ApiReply, ApiRequest, ApiRoot, ApiTransport, TransportKind};

const ED25519: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6UOoqKLsabgH5C9okWi0dh2l9GKJl laptop";

struct Shared(Arc<ScriptedApi>);

impl ApiTransport for Shared {
    fn kind(&self) -> TransportKind {
        TransportKind::Http
    }
    fn send(&self, request: &ApiRequest) -> Result<ApiReply, ForgeError> {
        self.0.send(request)
    }
}

fn github() -> (GithubProvider, Arc<ScriptedApi>) {
    let api = Arc::new(ScriptedApi::new(TransportKind::Http));
    let session = Session::new(Box::new(Shared(api.clone())), ApiRoot::github_com());
    (GithubProvider::new(session, "github.com"), api)
}

fn gitlab() -> (GitlabProvider, Arc<ScriptedApi>) {
    let api = Arc::new(ScriptedApi::new(TransportKind::Http));
    let session = Session::new(Box::new(Shared(api.clone())), ApiRoot::gitlab("gitlab.com").expect("root"));
    (GitlabProvider::new(session, "gitlab.com"), api)
}

#[test]
fn a_public_key_of_a_known_kind_is_let_through_trimmed() {
    assert_eq!(check_public_key(&format!("  {ED25519}\n")).expect("key"), ED25519);
    assert!(check_public_key("ssh-rsa AAAAB3NzaC1yc2EAAAADAQABAAABgQC+/x0= me@host").is_ok());
}

/// A `ssh-mldsa44-ed25519` public key as `ssh-keygen -t mldsa44-ed25519` (OpenSSH 10.6) writes it:
/// the test key of OpenSSH's `regress/unittests/sshkey/testdata`, not a key of anyone.
const MLDSA44_ED25519: &str = include_str!("../../workspace-core/testdata/openssh_mldsa44_ed25519_1.pub");

#[test]
fn a_post_quantum_hybrid_key_is_let_through_and_sent_to_gitlab_as_it_is() {
    let line = MLDSA44_ED25519.trim();
    assert!(line.starts_with("ssh-mldsa44-ed25519 AAAAE3NzaC1tbGRzYTQ0LWVkMjU1MTk"), "{line:.60}");
    assert_eq!(check_public_key(MLDSA44_ED25519).expect("key"), line);
    // the old name of the experiment of OpenSSH 10.4 and 10.5 is refused: GitLab refuses it as well
    assert!(check_public_key(&line.replacen("ssh-mldsa44-ed25519", "ssh-mldsa44-ed25519@openssh.com", 1)).is_err());
    let (mut p, api) = gitlab();
    api.push(Ok(api_reply(201, &[], &serde_json::json!({"id": 11, "title": "pq", "key": line}).to_string())));
    assert_eq!(p.add_ssh_key("pq", MLDSA44_ED25519).expect("added").key, line);
    let body: Value = serde_json::from_slice(api.requests()[0].body.as_deref().expect("body")).expect("json");
    assert_eq!(body, serde_json::json!({"title": "pq", "key": line}));
}

#[test]
fn a_private_key_is_refused_and_never_repeated() {
    let private = "-----BEGIN OPENSSH PRIVATE KEY-----\nb3BlbnNzaC1rZXktdjEAAAAABG5vbmU=\n-----END OPENSSH PRIVATE KEY-----\n";
    match check_public_key(private) {
        Err(ForgeError::Limit(why)) => {
            assert!(why.contains("private key"));
            assert!(!why.contains("b3BlbnNz"), "the sentence must not repeat the key");
        }
        other => panic!("{other:?}"),
    }
    assert!(check_public_key("some text PRIVATE KEY more").is_err());
}

#[test]
fn several_lines_unknown_types_and_odd_bodies_are_refused() {
    assert!(check_public_key(&format!("{ED25519}\n{ED25519}")).is_err());
    assert!(check_public_key("ssh-dss AAAA").is_err());
    assert!(check_public_key("ssh-ed25519").is_err());
    assert!(check_public_key("ssh-ed25519 not base64!!").is_err());
    assert!(check_public_key("ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOMq=x").is_err(), "padding only at the end");
    assert!(check_public_key("ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOMqq").is_err(), "not a multiple of four");
    assert!(check_public_key("").is_err());
    assert!(check_public_key(&format!("ssh-rsa {}", "A".repeat(MAX_PUBLIC_KEY))).is_err());
}

fn listing() -> String {
    serde_json::json!([{"id": 7, "title": "laptop", "key": ED25519, "created_at": "2026-12-01T10:00:00Z"}, {"id": 8, "title": "no key"}]).to_string()
}

#[test]
fn github_lists_adds_and_removes_keys_at_user_keys() {
    let (mut p, api) = github();
    api.push(Ok(api_reply(200, &[], &listing())));
    let keys = p.ssh_keys().expect("keys");
    assert_eq!(keys.len(), 1, "an entry without a key is left out");
    assert_eq!((keys[0].id.as_str(), keys[0].title.as_str()), ("7", "laptop"));
    api.push(Ok(api_reply(201, &[], &serde_json::json!({"id": 9, "title": "work", "key": ED25519}).to_string())));
    let added = p.add_ssh_key("work", ED25519).expect("added");
    assert_eq!(added.id, "9");
    api.push(Ok(api_reply(204, &[], "")));
    p.delete_ssh_key("9").expect("deleted");
    let sent: Vec<(ApiMethod, String)> = api.requests().into_iter().map(|r| (r.method, r.path)).collect();
    assert_eq!(
        sent,
        vec![
            (ApiMethod::Get, String::from("user/keys?per_page=100")),
            (ApiMethod::Post, String::from("user/keys")),
            (ApiMethod::Delete, String::from("user/keys/9")),
        ]
    );
    let body: Value = serde_json::from_slice(api.requests()[1].body.as_deref().expect("body")).expect("json");
    assert_eq!(body, serde_json::json!({"title": "work", "key": ED25519}));
}

#[test]
fn gitlab_uses_the_same_paths() {
    let (mut p, api) = gitlab();
    api.push(Ok(api_reply(200, &[], &listing())));
    assert_eq!(p.ssh_keys().expect("keys").len(), 1);
    api.push(Ok(api_reply(204, &[], "")));
    p.delete_ssh_key("7").expect("deleted");
    assert_eq!(api.requests()[1].path, "user/keys/7");
}

#[test]
fn nothing_is_sent_for_a_bad_key_title_or_id() {
    let (mut p, api) = github();
    assert!(p.add_ssh_key("", ED25519).is_err());
    assert!(p.add_ssh_key("t", "-----BEGIN RSA PRIVATE KEY-----").is_err());
    assert!(p.delete_ssh_key("9/../1").is_err());
    assert!(api.requests().is_empty());
}

#[test]
fn a_token_without_the_key_scope_is_forbidden_with_the_scope_named() {
    let (mut p, api) = github();
    api.push(Ok(api_reply(403, &[("x-accepted-oauth-scopes", "admin:public_key, read:public_key")], r#"{"message":"Resource not accessible"}"#)));
    match p.ssh_keys() {
        Err(ForgeError::Forbidden { needed }) => assert_eq!(needed.as_deref(), Some("admin:public_key, read:public_key")),
        other => panic!("{other:?}"),
    }
}
