//! The sign-ins against a made-up host that keeps the rules a real one keeps: a device code that is
//! polled too fast slows down, a code runs out and works once, the verifier must fit the challenge, a
//! refresh token works once and its second use ends the whole grant. The host keeps its state in a
//! file, so two PROCESSES can use it at once.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use azul_crypto::rng::testing::SeqRng;
use azul_storage::keyring::{KeyringError, KeyringStore};
use azul_storage::lock::{HeldLock, LockDir};
use azul_storage::HttpReply;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::*;
use crate::accounts::GrantStore;
use crate::testkit::http_reply;
use crate::urlenc::decode;

const CLIENT: &str = "azlin-client";
const REDIRECT: &str = "http://127.0.0.1:47171/forge/test";
const START: i64 = 1_790_000_000_000;

#[derive(Default, Serialize, Deserialize)]
struct State {
    now_ms: i64,
    made: u64,
    /// The device code: when it was made, when it was polled last, the interval, and what the person did.
    device: Option<(i64, i64, u64, String)>,
    /// A code of the browser sign-in: the code, the challenge, the redirect address.
    code: Option<(String, String, String)>,
    /// The one refresh token that works, and the ones that worked before.
    refresh: Option<String>,
    used: Vec<String>,
    /// The access tokens that work.
    access: Vec<String>,
    refreshes: u64,
    reused: u64,
}

struct Host {
    dir: PathBuf,
}

impl Host {
    fn new(dir: &Path) -> Host {
        let host = Host { dir: dir.to_path_buf() };
        host.edit(|s| s.now_ms = START);
        host
    }

    fn edit<T>(&self, f: impl FnOnce(&mut State) -> T) -> T {
        let _held = LockDir::new(self.dir.join("host-lock")).lock("host", Duration::from_secs(30)).expect("lock");
        let path = self.dir.join("host.json");
        let mut state: State = std::fs::read(&path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        let out = f(&mut state);
        std::fs::write(&path, serde_json::to_vec(&state).expect("json")).expect("write");
        out
    }

    /// The person opens the page, agrees, and the browser brings back the code.
    fn agree(&self, url: &str) -> (String, String) {
        let query: BTreeMap<String, String> = url
            .split_once('?')
            .expect("query")
            .1
            .split('&')
            .filter_map(|p| p.split_once('='))
            .map(|(k, v)| (k.to_string(), decode(v)))
            .collect();
        assert_eq!(query["client_id"], CLIENT);
        assert_eq!((query["response_type"].as_str(), query["code_challenge_method"].as_str()), ("code", "S256"));
        self.edit(|s| {
            s.code = Some((String::from("code-1"), query["code_challenge"].clone(), query["redirect_uri"].clone()));
        });
        (String::from("code-1"), query["state"].clone())
    }
}

fn give(s: &mut State, old: Option<&str>) -> HttpReply {
    s.made += 1;
    let (access, refresh) = (format!("access-{}", s.made), format!("refresh-{}", s.made));
    s.used.extend(old.map(str::to_string));
    s.refresh = Some(refresh.clone());
    s.access.push(access.clone());
    http_reply(
        200,
        &[],
        &json!({"access_token": access, "refresh_token": refresh, "expires_in": 28800, "token_type": "bearer", "scope": "repo"}).to_string(),
    )
}

fn no(status: u16, error: &str) -> HttpReply {
    http_reply(status, &[], &json!({ "error": error }).to_string())
}

impl Transport for Host {
    fn send_once(&self, call: &HttpCall) -> Result<HttpReply, String> {
        self.send(call)
    }

    fn send(&self, call: &HttpCall) -> Result<HttpReply, String> {
        let body = String::from_utf8(call.body.clone()).expect("form");
        let form: BTreeMap<String, String> = body
            .split('&')
            .filter_map(|p| p.split_once('='))
            .map(|(k, v)| (k.to_string(), decode(v)))
            .collect();
        assert!(!form.contains_key("client_secret"), "there is no secret to send");
        assert!(!call.url.contains('?'), "nothing of a sign-in is in an address");
        let field = |name: &str| form.get(name).cloned().unwrap_or_default();
        Ok(self.edit(|s| {
            if call.url.ends_with("/oauth/revoke") {
                s.access.retain(|a| *a != field("token"));
                s.refresh = None;
                return http_reply(200, &[], "{}");
            }
            if field("client_id") != CLIENT {
                return no(401, "invalid_client");
            }
            if call.url.ends_with("/device/code") {
                s.device = Some((s.now_ms, s.now_ms, 5, String::from("open")));
                return http_reply(
                    200,
                    &[],
                    &json!({"device_code": "dev-1", "user_code": "WDJB-MJHT", "verification_uri": "https://github.com/login/device", "expires_in": 900, "interval": 5}).to_string(),
                );
            }
            match field("grant_type").as_str() {
                "urn:ietf:params:oauth:grant-type:device_code" => {
                    let now = s.now_ms;
                    let Some((made, last, interval, said)) = s.device.as_mut().filter(|_| field("device_code") == "dev-1") else {
                        return no(400, "incorrect_device_code");
                    };
                    let early = now - *last < i64::try_from(*interval).unwrap_or(0) * 1000;
                    *last = now;
                    if now - *made > 900_000 {
                        return no(400, "expired_token");
                    }
                    if early {
                        *interval += 5;
                        return no(400, "slow_down");
                    }
                    match said.as_str() {
                        "yes" => {
                            s.device = None;
                            give(s, None)
                        }
                        "no" => no(400, "access_denied"),
                        _ => no(400, "authorization_pending"),
                    }
                }
                "authorization_code" => {
                    // A code works once, also when the rest is wrong.
                    let Some((code, challenge, redirect)) = s.code.take() else {
                        return no(400, "invalid_grant");
                    };
                    let fits = code == field("code")
                        && redirect == field("redirect_uri")
                        && pkce_s256_challenge(&field("code_verifier")) == challenge;
                    if fits {
                        give(s, None)
                    } else {
                        no(400, "invalid_grant")
                    }
                }
                "refresh_token" => {
                    let token = field("refresh_token");
                    if s.used.contains(&token) {
                        // Somebody has a copy: the whole grant ends.
                        s.reused += 1;
                        s.refresh = None;
                        s.access.clear();
                        return no(400, "invalid_grant");
                    }
                    if s.refresh.as_deref() != Some(token.as_str()) {
                        return no(400, "invalid_grant");
                    }
                    s.refreshes += 1;
                    give(s, Some(&token))
                }
                _ => no(400, "unsupported_grant_type"),
            }
        }))
    }
}

/// The host's clock moves while the sign-in waits, a little faster or slower than it asked.
struct Wall<'a> {
    host: &'a Host,
    /// Milliseconds a second of the first wait really takes.
    second: i64,
    polls: std::cell::Cell<u32>,
    answer_after: (u32, &'static str),
    cancel_after: u32,
}

impl Pacer for Wall<'_> {
    fn now_ms(&self) -> i64 {
        self.host.edit(|s| s.now_ms)
    }
    fn sleep(&self, secs: u64) -> bool {
        self.polls.set(self.polls.get() + 1);
        self.host.edit(|s| {
            let second = if self.polls.get() == 1 { self.second } else { 1000 };
            s.now_ms += i64::try_from(secs).unwrap_or(0) * second;
            if self.polls.get() == self.answer_after.0 {
                if let Some(d) = &mut s.device {
                    d.3 = String::from(self.answer_after.1);
                }
            }
        });
        self.polls.get() < self.cancel_after
    }
}

fn dir() -> tempfile::TempDir {
    tempfile::tempdir().expect("folder")
}

fn device(second: i64, answer_after: (u32, &'static str), cancel_after: u32) -> (Result<Tokens, SignInError>, Vec<u64>) {
    let dir = dir();
    let host = Host::new(dir.path());
    let ep = endpoints(ForgeKind::Github, "github.com").expect("github");
    let code = device_start(&host, &ep, CLIENT, "repo", START).expect("a code");
    let wall = Wall {
        host: &host,
        second,
        polls: std::cell::Cell::new(0),
        answer_after,
        cancel_after,
    };
    let mut slower = Vec::new();
    let got = device_wait(&host, &ep, CLIENT, &code, &wall, &mut |p| {
        if let Progress::SlowedDown { interval } = p {
            slower.push(interval);
        }
    });
    (got, slower)
}

#[test]
fn the_device_flow_ends_with_tokens_when_the_person_agrees() {
    let (got, slower) = device(1000, (4, "yes"), 100);
    let tokens = got.expect("tokens");
    assert_eq!(tokens.access.expose(), "access-1");
    assert_eq!(slower, [0u64; 0]);
}

#[test]
fn a_poll_that_came_early_slows_the_rest_down_and_the_sign_in_still_ends_well() {
    let (got, slower) = device(900, (6, "yes"), 100);
    assert!(got.is_ok(), "{got:?}");
    assert_eq!(slower, [10], "five seconds more for every later poll, once");
}

#[test]
fn a_code_nobody_enters_runs_out_a_no_and_a_cancel_end_the_wait() {
    assert_eq!(device(1000, (u32::MAX, ""), u32::MAX).0, Err(SignInError::Expired));
    assert_eq!(device(1000, (3, "no"), 100).0, Err(SignInError::Denied));
    assert_eq!(device(1000, (u32::MAX, ""), 2).0, Err(SignInError::Cancelled));
}

#[test]
fn the_browser_sign_in_works_once_and_only_with_its_own_verifier() {
    for (forge, name) in [(ForgeKind::Gitlab, "gitlab.com"), (ForgeKind::Forgejo, "codeberg.org")] {
        let dir = dir();
        let host = Host::new(dir.path());
        let ep = endpoints(forge, name).expect("endpoints");
        let mut rng = SeqRng::counting(1, 96);
        let mine = pkce(&mut rng).expect("pkce");
        let other = pkce(&mut rng).expect("pkce");
        let url = authorize_url(&ep, CLIENT, REDIRECT, scopes_for(forge, true), &mine).expect("url");
        assert!(!url.contains(mine.verifier.expose()), "the verifier stays here");

        let (code, state) = host.agree(&url);
        assert_eq!(state, mine.state);
        let forged = exchange_code(&host, &ep, CLIENT, REDIRECT, Returned { code: &code, state: "x" }, &mine).expect_err("state");
        assert!(matches!(forged, SignInError::Protocol(_)));
        assert!(host.edit(|s| s.code.is_some()), "nothing was sent: the code still works");
        let stolen = exchange_code(&host, &ep, CLIENT, REDIRECT, Returned { code: &code, state: &mine.state }, &Pkce { state: mine.state.clone(), ..other.clone() }).expect_err("another verifier");
        assert!(stolen.needs_new_sign_in());

        let (code, _) = host.agree(&url);
        let tokens = exchange_code(&host, &ep, CLIENT, REDIRECT, Returned { code: &code, state: &mine.state }, &mine).expect("tokens");
        assert!(tokens.refresh.is_some());
        let again = exchange_code(&host, &ep, CLIENT, REDIRECT, Returned { code: &code, state: &mine.state }, &mine).expect_err("used");
        assert!(again.needs_new_sign_in());
    }
}

#[test]
fn a_revoked_gitlab_token_is_gone_and_forgejo_names_its_page() {
    let dir = dir();
    let host = Host::new(dir.path());
    host.edit(|s| s.access.push(String::from("access-9")));
    let token = Secret::new(String::from("access-9"));
    let gitlab = endpoints(ForgeKind::Gitlab, "gitlab.com").expect("gitlab");
    assert_eq!(revoke(&host, &gitlab, CLIENT, &token), Revoked::Done);
    assert!(host.edit(|s| s.access.is_empty()));
    let forgejo = endpoints(ForgeKind::Forgejo, "codeberg.org").expect("forgejo");
    assert_eq!(
        revoke(&host, &forgejo, CLIENT, &token),
        Revoked::InAccount(String::from("https://codeberg.org/user/settings/applications"))
    );
}

#[test]
fn forgejo_has_no_device_flow_and_nothing_is_sent() {
    let http = crate::testkit::ScriptedHttp::new();
    let ep = endpoints(ForgeKind::Forgejo, "codeberg.org").expect("forgejo");
    assert_eq!(device_start(&http, &ep, CLIENT, "", START).expect_err("none"), SignInError::DeviceFlowOff);
    assert!(http.calls().is_empty());
}

#[test]
fn a_host_has_azlins_client_or_the_one_of_the_workspace() {
    for (host, _, id) in &AZLIN_CLIENTS {
        let expected = if id.is_empty() { Setup::NotSetUp } else { Setup::Ready((*id).to_string()) };
        assert_eq!(client_for(host, None), expected);
        assert_eq!(client_for(host, Some("  ")), expected, "a blank setting is no setting");
    }
    assert_eq!(client_for("GitHub.com", Some(" own-id ")), Setup::Ready(String::from("own-id")));
    assert_eq!(client_for("github.com", Some("not an id")), Setup::NotSetUp);
    assert_eq!(client_for("git.corp.example", None), Setup::NotSetUp);
    let clients = clients_of(&[
        (String::from("Git.Corp.example"), ForgeKind::Forgejo, String::from("corp")),
        (String::from("github.com"), ForgeKind::Github, String::from("own-id")),
    ]);
    let unusable = clients_of(&[(String::from("github.com"), ForgeKind::Github, String::from("not an id"))]);
    assert!(!unusable.contains_key("github.com"), "no other client signs in instead");
    assert_eq!(clients["git.corp.example"].client_id, "corp");
    assert_eq!(clients["github.com"].client_id, "own-id");
}

// ---- two processes

/// A keyring in a file with the lock every process of the user shares, as the apps' keyring has.
struct FileKeyring(PathBuf);

impl KeyringStore for FileKeyring {
    fn get(&self, key: &str) -> Result<Option<String>, KeyringError> {
        Ok(std::fs::read(&self.0)
            .ok()
            .and_then(|b| serde_json::from_slice::<BTreeMap<String, String>>(&b).ok())
            .and_then(|m| m.get(key).cloned()))
    }
    fn set(&self, key: &str, secret: &str) -> Result<(), KeyringError> {
        let map = BTreeMap::from([(key.to_string(), secret.to_string())]);
        std::fs::write(&self.0, serde_json::to_vec(&map).expect("json")).expect("write");
        Ok(())
    }
    fn delete(&self, _key: &str) -> Result<(), KeyringError> {
        let _ = std::fs::remove_file(&self.0);
        Ok(())
    }
    fn hold(&self, key: &str) -> Result<HeldLock, KeyringError> {
        let folder = self.0.with_extension("locks");
        Ok(LockDir::new(folder).lock(key, Duration::from_secs(30)).expect("lock"))
    }
}

fn token_of(dir: &Path) -> Result<Secret, ForgeError> {
    let grants = GrantStore::new(Arc::new(FileKeyring(dir.join("keyring.json"))));
    let host = Arc::new(Host { dir: dir.to_path_buf() });
    let clients = clients_of(&[(String::from("github.com"), ForgeKind::Github, String::from(CLIENT))]);
    let refresher = OAuthRefresher::new(host, clients, Arc::new(|| START));
    grants.access_token(&AccountId::of("github.com", "mia"), START, Some(&refresher))
}

/// The second program. It runs only when the test below starts it.
#[test]
#[ignore = "started by two_processes_that_need_a_new_token_refresh_it_once"]
fn child_asks_for_a_token() {
    let Some(dir) = std::env::var_os("AZFORGE_TEST_DIR").map(PathBuf::from) else {
        return;
    };
    // All children begin together.
    while !dir.join("go").exists() {
        std::thread::sleep(Duration::from_millis(1));
    }
    let said = match token_of(&dir) {
        Ok(token) => token.expose().to_string(),
        Err(e) => format!("failed: {e}"),
    };
    std::fs::write(dir.join(format!("said-{}", std::process::id())), said).expect("write");
}

#[test]
fn two_processes_that_need_a_new_token_refresh_it_once() {
    let dir = dir();
    let host = Host::new(dir.path());
    host.edit(|s| s.refresh = Some(String::from("refresh-0")));
    let grant = Grant {
        kind: GrantKind::Oauth,
        access: Secret::new(String::from("access-0")),
        refresh: Some(Secret::new(String::from("refresh-0"))),
        expires_at: Some(START + 1000),
    };
    let grants = GrantStore::new(Arc::new(FileKeyring(dir.path().join("keyring.json"))));
    grants.save(&AccountId::of("github.com", "mia"), &grant).expect("save");
    let children: Vec<_> = (0..4)
        .map(|_| {
            Command::new(std::env::current_exe().expect("this program"))
                .args(["--ignored", "--exact", "oauth::oauth_host_test::child_asks_for_a_token"])
                .env("AZFORGE_TEST_DIR", dir.path())
                .stdout(std::process::Stdio::null())
                .spawn()
                .expect("start")
        })
        .collect();
    std::fs::write(dir.path().join("go"), "").expect("go");
    for mut child in children {
        assert!(child.wait().expect("wait").success());
    }
    let said: Vec<String> = std::fs::read_dir(dir.path())
        .expect("list")
        .filter_map(Result::ok)
        .filter(|e| e.file_name().to_string_lossy().starts_with("said-"))
        .map(|e| std::fs::read_to_string(e.path()).expect("read"))
        .collect();
    assert_eq!(said, vec!["access-1"; 4], "every process has the one new token");
    assert_eq!(host.edit(|s| (s.refreshes, s.reused)), (1, 0));
}

#[test]
fn a_token_endpoint_that_redirects_gets_nothing_sent_on() {
    let http = crate::testkit::ScriptedHttp::new();
    let ep = endpoints(ForgeKind::Gitlab, "gitlab.com").expect("gitlab");
    let secret = Secret::new("refresh-0");
    for to in ["https://evil.example/oauth/token", "http://gitlab.com/oauth/token", "https://gitlab.com/other"] {
        http.push(Ok(http_reply(307, &[("Location", to)], "")));
        let error = refresh_tokens(&http, &ep, CLIENT, &secret).expect_err(to);
        assert!(matches!(&error, SignInError::Protocol(why) if why.contains(to)), "{error}");
        assert!(!error.needs_new_sign_in(), "the refresh token was not refused");
    }
    assert_eq!(http.calls().len(), 3, "one call each, none to the other address");
    assert!(http.calls().iter().all(|c| c.url == "https://gitlab.com/oauth/token"));
}
