//! Adding an account by a pasted token and by the user's own `gh`: the check comes first, a bad
//! token stores nothing, the CLI gives no token, and no message repeats a secret.

use std::sync::Arc;

use azul_storage::keyring::MemoryKeyring;

use super::*;
use crate::accounts::AccountId;
use crate::testkit::{http_reply, ScriptedHttp, ScriptedSpawner};

const NOW: i64 = 1_800_000_000_000;
// Joined at compile time so that no token-shaped text sits in the source (the public-tree gate).
const TOKEN: &str = concat!("gh", "p_", "abcdefghijklmnopqrstuvwxyz0123456789");

const USER_JSON: &str = r#"{"login":"Mia-K","id":4242,"name":"Mia K.","avatar_url":"https://avatars.example/u/4242","email":"mia@private.example","type":"User"}"#;
const ORGS_JSON: &str = r#"[{"login":"acme"},{"login":"oss-club"}]"#;

struct World {
    _dir: tempfile::TempDir,
    index: IndexFile,
    grants: GrantStore,
    http: Arc<ScriptedHttp>,
}

fn world() -> World {
    let dir = tempfile::tempdir().expect("temp dir");
    World {
        index: IndexFile::at(dir.path().join("forge").join("accounts.json")),
        grants: GrantStore::new(Arc::new(MemoryKeyring::new())),
        http: Arc::new(ScriptedHttp::new()),
        _dir: dir,
    }
}

impl World {
    fn paste(&self, forge: ForgeKind, host: &str, token: &str) -> Result<Account, ForgeError> {
        add_pasted(self.http.clone(), &self.index, &self.grants, forge, host, token, NOW)
    }
}

#[test]
fn a_pasted_github_token_is_checked_then_stored_and_the_account_is_added() {
    let w = world();
    w.http.push(Ok(http_reply(200, &[("X-OAuth-Scopes", "repo, read:org")], USER_JSON)));
    w.http.push(Ok(http_reply(200, &[], ORGS_JSON)));
    let account = w.paste(ForgeKind::Github, "github.com", &format!("  {TOKEN}\n")).expect("added");
    assert_eq!(account.login, "Mia-K");
    assert_eq!(account.user_id.as_deref(), Some("4242"));
    assert_eq!(account.display_name.as_deref(), Some("Mia K."));
    assert_eq!(account.scopes, vec!["repo", "read:org"]);
    assert_eq!(account.orgs, vec!["acme", "oss-club"]);
    assert_eq!(account.methods, vec![SignIn::Pasted]);
    // The email the host sent is not kept anywhere.
    let stored = serde_json::to_string(&w.index.read().expect("read")).expect("json");
    assert!(!stored.contains("private.example"), "{stored}");
    // The token is in the keyring, trimmed; the index has none.
    let grant = w.grants.load(&account.id).expect("load").expect("there");
    assert_eq!(grant.access, Secret::new(TOKEN));
    assert!(!stored.contains(TOKEN));
    // The two calls went to api.github.com with the token as a Bearer header.
    let calls = w.http.calls();
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[0].url, "https://api.github.com/user");
    assert_eq!(calls[1].url, "https://api.github.com/user/orgs?per_page=100");
    assert!(calls[0].headers.iter().any(|(n, v)| n == "Authorization" && v == &format!("Bearer {TOKEN}")));
}

#[test]
fn a_token_the_host_rejects_stores_nothing_and_says_so() {
    let w = world();
    w.http.push(Ok(http_reply(401, &[], r#"{"message":"Bad credentials"}"#)));
    let error = w.paste(ForgeKind::Github, "github.com", TOKEN).expect_err("rejected");
    assert_eq!(error, ForgeError::Unauthorized);
    assert!(!error.to_string().contains(TOKEN));
    assert!(w.index.read().expect("read").accounts.is_empty());
    assert!(!w.grants.exists(&AccountId::of("github.com", "mia-k")).expect("exists"));
}

#[test]
fn a_token_that_cannot_be_right_never_leaves_the_machine() {
    let w = world();
    let long = "x".repeat(MAX_TOKEN_LEN + 1);
    for bad in ["", "   ", "has a space", "line\nbreak", long.as_str(), "ünïcode"] {
        let error = w.paste(ForgeKind::Github, "github.com", bad).expect_err("refused");
        assert!(matches!(error, ForgeError::Limit(_)), "{bad:?}");
        assert!(!error.to_string().contains("has a space"), "{error}");
    }
    assert!(w.http.calls().is_empty(), "nothing was sent");
    let error = w.paste(ForgeKind::Github, "bad host", TOKEN).expect_err("refused");
    assert!(matches!(error, ForgeError::Limit(_)));
    let error = w.paste(ForgeKind::Bitbucket, "bitbucket.org", TOKEN).expect_err("comes in as git");
    assert_eq!(error, ForgeError::Limit(String::from("Export from Bitbucket as git and import it")));
    assert!(w.http.calls().is_empty());
}

#[test]
fn a_gitlab_token_uses_the_v4_api_and_its_groups() {
    let w = world();
    w.http.push(Ok(http_reply(200, &[], r#"{"username":"mia","id":7,"name":"Mia","avatar_url":null}"#)));
    w.http.push(Ok(http_reply(200, &[], r#"[{"full_path":"platform"},{"full_path":"platform/team"}]"#)));
    let account = w.paste(ForgeKind::Gitlab, "gitlab.example.com", "glpat-abcdefghij1234567890").expect("added");
    assert_eq!(account.login, "mia");
    assert_eq!(account.orgs, vec!["platform", "platform/team"]);
    assert_eq!(account.avatar_url, None, "a null avatar is none");
    let calls = w.http.calls();
    assert_eq!(calls[0].url, "https://gitlab.example.com/api/v4/user");
    assert_eq!(calls[1].url, "https://gitlab.example.com/api/v4/groups?min_access_level=10&per_page=100");
}

#[test]
fn a_host_that_refuses_the_organisation_list_does_not_fail_the_sign_in() {
    let w = world();
    w.http.push(Ok(http_reply(200, &[], USER_JSON)));
    w.http.push(Ok(http_reply(403, &[], r#"{"message":"Resource not accessible by personal access token"}"#)));
    let account = w.paste(ForgeKind::Github, "github.com", TOKEN).expect("added");
    assert!(account.orgs.is_empty());
    assert!(account.scopes.is_empty(), "a token with no scope header has none listed");
}

#[test]
fn an_answer_with_no_login_is_a_parse_error() {
    let w = world();
    w.http.push(Ok(http_reply(200, &[], r#"{"id":1}"#)));
    let error = w.paste(ForgeKind::Github, "github.com", TOKEN).expect_err("no login");
    assert_eq!(error.code(), "parse");
    assert!(!w.grants.exists(&AccountId::of("github.com", "x")).expect("exists"));
}

#[test]
fn the_same_login_pasted_twice_is_one_account() {
    let w = world();
    for _ in 0..2 {
        w.http.push(Ok(http_reply(200, &[], USER_JSON)));
        w.http.push(Ok(http_reply(200, &[], ORGS_JSON)));
        w.paste(ForgeKind::Github, "github.com", TOKEN).expect("added");
    }
    assert_eq!(w.index.read().expect("read").accounts.len(), 1);
}

#[test]
fn a_full_index_removes_the_token_again() {
    let w = world();
    // Fill the index to the cap with other accounts.
    w.index
        .edit(|i| {
            for n in 0..crate::limits::MAX_ACCOUNTS {
                i.upsert(Account::new(ForgeKind::Gitlab, "gitlab.com", &format!("u{n}"), SignIn::Pasted, NOW))?;
            }
            Ok(())
        })
        .expect("filled");
    w.http.push(Ok(http_reply(200, &[], USER_JSON)));
    w.http.push(Ok(http_reply(200, &[], ORGS_JSON)));
    let error = w.paste(ForgeKind::Github, "github.com", TOKEN).expect_err("full");
    assert!(matches!(error, ForgeError::Limit(_)));
    assert!(!w.grants.exists(&AccountId::of("github.com", "mia-k")).expect("exists"), "no orphan token");
}

#[test]
fn clean_token_trims_and_bounds() {
    assert_eq!(clean_token("  abc123\n").expect("ok"), Secret::new("abc123"));
    assert!(clean_token("a b").is_err());
    assert!(clean_token("").is_err());
    assert!(clean_token(&"a".repeat(MAX_TOKEN_LEN)).is_ok());
    assert!(clean_token(&"a".repeat(MAX_TOKEN_LEN + 1)).is_err());
}

fn cli_world() -> (World, Arc<ScriptedSpawner>) {
    (world(), Arc::new(ScriptedSpawner::new()))
}

const STATUS: &str = "github.com\n  \u{2713} Logged in to github.com account octo-work (/home/u/.config/gh/hosts.yml)\n  - Active account: true\n  \u{2713} Logged in to github.com account octo-home (keyring)\n  - Active account: false\n";

fn gh_reply(body: &str) -> String {
    format!("HTTP/2.0 200 OK\r\nContent-Type: application/json\r\n\r\n{body}")
}

#[test]
fn gh_logins_are_imported_the_active_one_with_its_profile() {
    let (w, spawner) = cli_world();
    spawner.push_output(0, "gh version 2.103.3 (2026-10-26)\n", "");
    spawner.push_output(0, STATUS, "");
    spawner.push_output(0, &gh_reply(r#"{"login":"octo-work","id":9,"name":"Octo Work"}"#), "");
    spawner.push_output(0, &gh_reply(r#"[{"login":"acme"}]"#), "");
    let dynamic: Arc<dyn Spawner> = spawner.clone();
    let accounts = import_cli(&dynamic, CliTool::Gh, None, "github.com", &w.index, NOW).expect("imported");
    assert_eq!(accounts.len(), 2);
    assert_eq!(accounts[0].login, "octo-work");
    assert_eq!(accounts[0].display_name.as_deref(), Some("Octo Work"));
    assert_eq!(accounts[0].orgs, vec!["acme"]);
    assert_eq!(accounts[0].methods, vec![SignIn::GhCli]);
    assert_eq!(accounts[1].login, "octo-home");
    assert_eq!(accounts[1].display_name, None, "the inactive login is added by name only");
    assert_eq!(w.index.read().expect("read").accounts.len(), 2);
    // No token was asked for, and none was stored.
    assert!(spawner.jobs().iter().all(|j| !j.args.iter().any(|a| a == "token" || a == "--show-token")));
    assert!(!w.grants.exists(&AccountId::of("github.com", "octo-work")).expect("exists"));
    assert!(!accounts[0].has_grant() && accounts[0].has_cli());
}

#[test]
fn a_cli_that_is_missing_or_signed_out_closes_the_door_with_its_reason() {
    let (w, spawner) = cli_world();
    spawner.push(Err(crate::cli::SpawnError::NotFound));
    let dynamic: Arc<dyn Spawner> = spawner.clone();
    let error = import_cli(&dynamic, CliTool::Gh, None, "github.com", &w.index, NOW).expect_err("closed");
    assert_eq!(error, ForgeError::DoorClosed(DoorProblem::NotInstalled));
    spawner.push_output(0, "gh version 2.103.3\n", "");
    spawner.push_output(1, "You are not logged into any GitHub hosts.", "");
    let error = import_cli(&dynamic, CliTool::Gh, None, "github.com", &w.index, NOW).expect_err("closed");
    assert_eq!(error, ForgeError::DoorClosed(DoorProblem::NotSignedIn));
    assert!(w.index.read().expect("read").accounts.is_empty());
}

#[test]
fn a_profile_the_host_will_not_give_leaves_the_login_in_place() {
    let (w, spawner) = cli_world();
    spawner.push_output(0, "gh version 2.103.3\n", "");
    spawner.push_output(0, STATUS, "");
    // The profile call fails (a network error from the child).
    spawner.push_output(1, "", "error connecting to api.github.com");
    let dynamic: Arc<dyn Spawner> = spawner.clone();
    let accounts = import_cli(&dynamic, CliTool::Gh, None, "github.com", &w.index, NOW).expect("imported");
    assert_eq!(accounts.len(), 2);
    assert_eq!(accounts[0].login, "octo-work");
    assert_eq!(accounts[0].display_name, None);
}

#[test]
fn the_roots_follow_the_forge() {
    assert_eq!(root_for(ForgeKind::Github, "GitHub.com").expect("root").rest, "https://api.github.com");
    assert_eq!(root_for(ForgeKind::Github, "ghe.corp.example").expect("root").rest, "https://ghe.corp.example/api/v3");
    assert_eq!(root_for(ForgeKind::Gitlab, "gitlab.com").expect("root").rest, "https://gitlab.com/api/v4");
    assert!(root_for(ForgeKind::Bitbucket, "bitbucket.org").is_err());
}
