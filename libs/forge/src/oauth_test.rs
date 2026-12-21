//! The device flow, the browser sign-in and the refresh, against a scripted host. Nothing here
//! sleeps or opens a socket: the pacer is a counter and the transport answers from a queue.

use std::cell::{Cell, RefCell};
use std::sync::Arc;

use azul_crypto::rng::testing::SeqRng;
use azul_storage::keyring::MemoryKeyring;

use super::*;
use crate::accounts::{GrantStore, IndexFile, SignIn};
use crate::signin::{add_oauth, Landing};
use crate::testkit::{http_reply, ScriptedHttp};

const NOW: i64 = 1_800_000_000_000;
// Joined at compile time so that no token-shaped text sits in the source (the public-tree gate).
const ACCESS: &str = concat!("gh", "o_", "accessaccessaccessaccessaccess0123");
const REFRESH: &str = concat!("gh", "r_", "refreshrefreshrefreshrefresh0123456");
const NEW_ACCESS: &str = concat!("gh", "o_", "newaccessnewaccessnewaccess01234567");
const NEW_REFRESH: &str = concat!("gh", "r_", "newrefreshnewrefreshnewrefresh012345");
const DEVICE_CODE: &str = "3584d83530557fdd1f46af8289938c8ef79f9dc5";

const DEVICE_JSON: &str = r#"{"device_code":"3584d83530557fdd1f46af8289938c8ef79f9dc5","user_code":"WDJB-MJHT","verification_uri":"https://github.com/login/device","expires_in":900,"interval":5}"#;

fn token_json(access: &str, refresh: &str) -> String {
    format!(
        r#"{{"access_token":"{access}","token_type":"bearer","scope":"repo,read:org","refresh_token":"{refresh}","expires_in":28800,"refresh_token_expires_in":15897600}}"#
    )
}

fn github() -> Endpoints {
    endpoints(ForgeKind::Github, "github.com").expect("github")
}

fn gitlab(host: &str) -> Endpoints {
    endpoints(ForgeKind::Gitlab, host).expect("gitlab")
}

fn body_of(call: &HttpCall) -> String {
    String::from_utf8(call.body.clone()).expect("utf8")
}

/// A pacer that never sleeps: it counts the time it was asked to wait and moves its clock.
struct TestPacer {
    now: Cell<i64>,
    slept: RefCell<Vec<u64>>,
    cancel_at: Cell<Option<usize>>,
}

impl TestPacer {
    fn new() -> Self {
        TestPacer {
            now: Cell::new(NOW),
            slept: RefCell::new(Vec::new()),
            cancel_at: Cell::new(None),
        }
    }
}

impl Pacer for TestPacer {
    fn now_ms(&self) -> i64 {
        self.now.get()
    }

    fn sleep(&self, secs: u64) -> bool {
        self.slept.borrow_mut().push(secs);
        self.now.set(self.now.get() + i64::try_from(secs).expect("secs") * 1000);
        self.cancel_at
            .get()
            .is_none_or(|at| self.slept.borrow().len() < at)
    }
}

fn started(http: &ScriptedHttp) -> DeviceCode {
    http.push(Ok(http_reply(200, &[], DEVICE_JSON)));
    device_start(http, &github(), "client-1", "repo read:org", NOW).expect("code")
}

#[test]
fn a_blank_or_missing_client_id_is_not_set_up_and_a_real_one_is_ready() {
    assert_eq!(client_setup(None), Setup::NotSetUp);
    assert_eq!(client_setup(Some("")), Setup::NotSetUp);
    assert_eq!(client_setup(Some("   ")), Setup::NotSetUp);
    assert_eq!(client_setup(Some("has a space")), Setup::NotSetUp);
    assert_eq!(client_setup(Some(&"x".repeat(300))), Setup::NotSetUp);
    assert_eq!(client_setup(Some(" Iv1.abc123 ")), Setup::Ready(String::from("Iv1.abc123")));
}

#[test]
fn the_endpoints_are_on_the_web_host_for_github_and_on_the_instance_for_gitlab() {
    let e = endpoints(ForgeKind::Github, "github.com").expect("github.com");
    assert_eq!(e.device, "https://github.com/login/device/code");
    assert_eq!(e.token, "https://github.com/login/oauth/access_token");
    assert_eq!(e.revoke, None);
    let tenant = endpoints(ForgeKind::Github, "octocorp.ghe.com").expect("ghe.com");
    assert_eq!(tenant.device, "https://octocorp.ghe.com/login/device/code");
    let server = endpoints(ForgeKind::Github, "ghe.corp.example").expect("server");
    assert_eq!(server.authorize, "https://ghe.corp.example/login/oauth/authorize");
    let lab = gitlab("git.corp.example:8443");
    assert_eq!(lab.device, "https://git.corp.example:8443/oauth/authorize_device");
    assert_eq!(lab.token, "https://git.corp.example:8443/oauth/token");
    assert_eq!(lab.revoke.as_deref(), Some("https://git.corp.example:8443/oauth/revoke"));
}

#[test]
fn a_host_that_is_no_name_and_a_forge_with_no_sign_in_are_refused() {
    for bad in ["", "bad host", "-x.example", "a/b", "x.example/path"] {
        assert!(matches!(endpoints(ForgeKind::Github, bad), Err(SignInError::Limit(_))), "{bad:?}");
    }
    assert!(matches!(endpoints(ForgeKind::Bitbucket, "bitbucket.org"), Err(SignInError::Limit(_))));
}

#[test]
fn the_scopes_are_the_least_that_serve_reads_and_then_writes() {
    assert_eq!(scopes_for(ForgeKind::Github, false), "repo read:org");
    assert_eq!(scopes_for(ForgeKind::Gitlab, false), "read_api read_user read_repository");
    assert_eq!(scopes_for(ForgeKind::Gitlab, true), "api read_user write_repository");
}

#[test]
fn the_device_code_request_carries_the_client_id_and_the_scope_and_nothing_else() {
    let http = ScriptedHttp::new();
    let device = started(&http);
    assert_eq!(device.user_code, "WDJB-MJHT");
    assert_eq!(device.verification_uri, "https://github.com/login/device");
    assert_eq!((device.expires_in, device.interval), (900, 5));
    assert!(device.notes.is_empty());
    let calls = http.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].url, "https://github.com/login/device/code");
    assert_eq!(body_of(&calls[0]), "client_id=client-1&scope=repo%20read%3Aorg");
    assert!(calls[0].headers.iter().any(|(n, v)| n == "Accept" && v == "application/json"));
}

#[test]
fn an_interval_and_a_life_outside_the_caps_are_cut_and_the_cut_is_named() {
    let http = ScriptedHttp::new();
    http.push(Ok(http_reply(
        200,
        &[],
        r#"{"device_code":"d","user_code":"AB-CD","verification_uri":"https://gitlab.example/oauth/device","expires_in":99999,"interval":600}"#,
    )));
    let device = device_start(&http, &gitlab("gitlab.example"), "c", "", NOW).expect("code");
    assert_eq!((device.expires_in, device.interval), (MAX_DEVICE_SECS, MAX_INTERVAL_SECS));
    assert_eq!(device.notes.len(), 2, "{:?}", device.notes);
    http.push(Ok(http_reply(
        200,
        &[],
        r#"{"device_code":"d","user_code":"AB-CD","verification_uri":"https://gitlab.example/oauth/device","interval":0}"#,
    )));
    let device = device_start(&http, &gitlab("gitlab.example"), "c", "", NOW).expect("code");
    assert_eq!(device.interval, MIN_INTERVAL_SECS);
    assert_eq!(device.expires_in, MAX_DEVICE_SECS);
    // No scope given: none is sent.
    assert_eq!(body_of(&http.calls()[0]), "client_id=c");
}

#[test]
fn a_host_that_has_the_device_flow_off_is_told_apart_from_other_refusals() {
    let http = ScriptedHttp::new();
    http.push(Ok(http_reply(400, &[], r#"{"error":"device_flow_disabled","error_description":"off"}"#)));
    assert_eq!(
        device_start(&http, &github(), "c", "", NOW).expect_err("off"),
        SignInError::DeviceFlowOff
    );
    http.push(Ok(http_reply(404, &[], "")));
    assert_eq!(
        device_start(&http, &gitlab("old.example"), "c", "", NOW).expect_err("old"),
        SignInError::DeviceFlowOff
    );
    http.push(Ok(http_reply(401, &[], r#"{"error":"invalid_client","error_description":"no such app"}"#)));
    let error = device_start(&http, &github(), "nope", "", NOW).expect_err("refused");
    assert!(error.needs_new_sign_in(), "{error}");
}

#[test]
fn an_answer_that_cannot_be_right_is_a_protocol_error_and_no_page_is_http() {
    let http = ScriptedHttp::new();
    for body in [
        "not json",
        r#"{"user_code":"AB"}"#,
        r#"{"device_code":"d","verification_uri":"https://x.example/d"}"#,
        r#"{"device_code":"d","user_code":"AB","verification_uri":"http://evil.example/d"}"#,
        r#"{"device_code":"d","user_code":"AB","verification_uri":"https://x.example/d","expires_in":0}"#,
    ] {
        http.push(Ok(http_reply(200, &[], body)));
        let error = device_start(&http, &github(), "c", "", NOW).expect_err(body);
        assert!(matches!(error, SignInError::Protocol(_)), "{body}: {error:?}");
    }
    http.push(Err(String::from("connection reset")));
    assert!(matches!(
        device_start(&http, &github(), "c", "", NOW),
        Err(SignInError::Transport(_))
    ));
}

#[test]
fn a_poll_says_waiting_slower_done_denied_or_expired() {
    let http = ScriptedHttp::new();
    let device = started(&http);
    http.push(Ok(http_reply(200, &[], r#"{"error":"authorization_pending"}"#)));
    assert_eq!(device_poll(&http, &github(), "client-1", &device), Ok(Poll::Waiting));
    http.push(Ok(http_reply(200, &[], r#"{"error":"slow_down","interval":10}"#)));
    assert_eq!(device_poll(&http, &github(), "client-1", &device), Ok(Poll::SlowDown(10)));
    // GitLab answers the same words with a 400.
    http.push(Ok(http_reply(400, &[], r#"{"error":"authorization_pending"}"#)));
    assert_eq!(device_poll(&http, &github(), "client-1", &device), Ok(Poll::Waiting));
    http.push(Ok(http_reply(200, &[], r#"{"error":"access_denied"}"#)));
    assert_eq!(device_poll(&http, &github(), "client-1", &device), Err(SignInError::Denied));
    http.push(Ok(http_reply(200, &[], r#"{"error":"expired_token"}"#)));
    assert_eq!(device_poll(&http, &github(), "client-1", &device), Err(SignInError::Expired));
    http.push(Ok(http_reply(200, &[], &token_json(ACCESS, REFRESH))));
    let Poll::Done(tokens) = device_poll(&http, &github(), "client-1", &device).expect("done") else {
        panic!("tokens expected");
    };
    assert_eq!(tokens.access.expose(), ACCESS);
    assert_eq!(tokens.refresh.as_ref().map(Secret::expose), Some(REFRESH));
    assert_eq!(tokens.expires_in, Some(28800));
    assert_eq!(tokens.scopes, vec!["repo", "read:org"]);
    // The poll named the grant type of RFC 8628 and the device code, and no secret of an app.
    let last = body_of(http.calls().last().expect("call"));
    assert!(last.contains("grant_type=urn%3Aietf%3Aparams%3Aoauth%3Agrant-type%3Adevice_code"), "{last}");
    assert!(last.contains(&format!("device_code={DEVICE_CODE}")), "{last}");
    assert!(!last.contains("client_secret"), "{last}");
}

#[test]
fn waiting_polls_at_the_interval_slows_by_five_and_ends_with_the_tokens() {
    let http = ScriptedHttp::new();
    let device = started(&http);
    http.push(Ok(http_reply(200, &[], r#"{"error":"authorization_pending"}"#)));
    // The host names no interval with slow_down: the old one plus 5 s.
    http.push(Ok(http_reply(200, &[], r#"{"error":"slow_down"}"#)));
    http.push(Ok(http_reply(200, &[], r#"{"error":"authorization_pending"}"#)));
    http.push(Ok(http_reply(200, &[], &token_json(ACCESS, REFRESH))));
    let pacer = TestPacer::new();
    let mut seen = Vec::new();
    let tokens = device_wait(&http, &github(), "client-1", &device, &pacer, &mut |p| seen.push(p))
        .expect("tokens");
    assert_eq!(tokens.access.expose(), ACCESS);
    assert_eq!(*pacer.slept.borrow(), vec![5, 5, 10, 10]);
    assert!(seen.contains(&Progress::SlowedDown { interval: 10 }), "{seen:?}");
    assert_eq!(seen.iter().filter(|p| matches!(p, Progress::Polling { .. })).count(), 4);
}

#[test]
fn a_host_interval_longer_than_ours_wins_and_the_cap_still_holds() {
    let http = ScriptedHttp::new();
    let device = started(&http);
    http.push(Ok(http_reply(200, &[], r#"{"error":"slow_down","interval":500}"#)));
    http.push(Ok(http_reply(200, &[], &token_json(ACCESS, REFRESH))));
    let pacer = TestPacer::new();
    device_wait(&http, &github(), "client-1", &device, &pacer, &mut |_| {}).expect("tokens");
    assert_eq!(*pacer.slept.borrow(), vec![5, MAX_INTERVAL_SECS]);
}

#[test]
fn the_wait_ends_when_the_code_runs_out_and_polls_no_more() {
    let http = ScriptedHttp::new();
    let device = started(&http);
    // 900 s at 5 s: the 180th sleep reaches the end; never more polls than that.
    for _ in 0..200 {
        http.push(Ok(http_reply(200, &[], r#"{"error":"authorization_pending"}"#)));
    }
    let pacer = TestPacer::new();
    let error = device_wait(&http, &github(), "client-1", &device, &pacer, &mut |_| {}).expect_err("out");
    assert_eq!(error, SignInError::Expired);
    assert_eq!(pacer.slept.borrow().len(), 180);
    assert_eq!(http.calls().len(), 1 + 179, "the start and 179 polls");
}

#[test]
fn a_cancel_stops_before_the_next_poll() {
    let http = ScriptedHttp::new();
    let device = started(&http);
    http.push(Ok(http_reply(200, &[], r#"{"error":"authorization_pending"}"#)));
    let pacer = TestPacer::new();
    pacer.cancel_at.set(Some(2));
    let error = device_wait(&http, &github(), "client-1", &device, &pacer, &mut |_| {}).expect_err("cancel");
    assert_eq!(error, SignInError::Cancelled);
    assert_eq!(http.calls().len(), 2, "the start and one poll");
}

#[test]
fn one_failed_call_is_tried_again_and_the_third_in_a_row_ends_the_sign_in() {
    let http = ScriptedHttp::new();
    let device = started(&http);
    http.push(Err(String::from("timeout")));
    http.push(Ok(http_reply(200, &[], r#"{"error":"authorization_pending"}"#)));
    http.push(Err(String::from("timeout")));
    http.push(Err(String::from("timeout")));
    http.push(Err(String::from("reset by peer")));
    let pacer = TestPacer::new();
    let error = device_wait(&http, &github(), "client-1", &device, &pacer, &mut |_| {}).expect_err("down");
    assert_eq!(error, SignInError::Transport(String::from("reset by peer")));
    assert_eq!(pacer.slept.borrow().len(), 5);
}

#[test]
fn a_denial_and_a_switched_off_flow_end_the_wait_at_once() {
    for (reply, expected) in [
        (r#"{"error":"access_denied"}"#, SignInError::Denied),
        (r#"{"error":"device_flow_disabled"}"#, SignInError::DeviceFlowOff),
    ] {
        let http = ScriptedHttp::new();
        let device = started(&http);
        http.push(Ok(http_reply(200, &[], reply)));
        let pacer = TestPacer::new();
        let error = device_wait(&http, &github(), "c", &device, &pacer, &mut |_| {}).expect_err("ends");
        assert_eq!(error, expected);
        assert_eq!(pacer.slept.borrow().len(), 1);
    }
}

#[test]
fn no_debug_output_shows_a_token_a_device_code_or_a_verifier() {
    let http = ScriptedHttp::new();
    let device = started(&http);
    http.push(Ok(http_reply(200, &[], &token_json(ACCESS, REFRESH))));
    let Poll::Done(tokens) = device_poll(&http, &github(), "c", &device).expect("done") else {
        panic!("tokens expected");
    };
    let shown = format!("{device:?} {tokens:?} {:?}", pkce(&mut SeqRng::counting(1, 64)).expect("pkce"));
    for secret in [ACCESS, REFRESH, DEVICE_CODE] {
        assert!(!shown.contains(secret), "{shown}");
    }
    assert!(shown.contains("***"));
    assert!(shown.contains("WDJB-MJHT"), "the code the person types is not a secret");
}

#[test]
fn the_pkce_pair_is_a_known_answer_and_is_made_from_the_random_source() {
    // RFC 7636, appendix B.
    assert_eq!(
        pkce_s256_challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
        "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
    );
    let pair = pkce(&mut SeqRng::counting(0, 48)).expect("pkce");
    assert_eq!(pair.verifier.expose().len(), 43);
    assert_eq!(pair.challenge, pkce_s256_challenge(pair.verifier.expose()));
    assert_eq!(pair.state.len(), 22);
    let other = pkce(&mut SeqRng::counting(9, 48)).expect("pkce");
    assert_ne!(pair.verifier, other.verifier);
    // A source that is used up makes nothing.
    assert_eq!(pkce(&mut SeqRng::counting(0, 40)).expect_err("short"), SignInError::Random);
}

#[test]
fn the_authorize_url_names_s256_the_state_and_an_encoded_redirect() {
    let pair = pkce(&mut SeqRng::counting(0, 48)).expect("pkce");
    let url = authorize_url(
        &gitlab("gitlab.com"),
        "app 1",
        "http://127.0.0.1:7171/auth/redirect",
        "read_api read_user",
        &pair,
    )
    .expect("url");
    assert!(url.starts_with("https://gitlab.com/oauth/authorize?response_type=code&client_id=app%201&"), "{url}");
    assert!(url.contains("redirect_uri=http%3A%2F%2F127.0.0.1%3A7171%2Fauth%2Fredirect"), "{url}");
    assert!(url.contains("scope=read_api%20read_user"), "{url}");
    assert!(url.contains(&format!("state={}", pair.state)), "{url}");
    assert!(url.contains(&format!("code_challenge={}&code_challenge_method=S256", pair.challenge)), "{url}");
    assert!(!url.contains(pair.verifier.expose()), "the verifier never goes in the URL");
    let error = authorize_url(&gitlab("gitlab.com"), "c", "http://evil.example/cb", "", &pair).expect_err("http");
    assert!(matches!(error, SignInError::Protocol(_)));
}

fn pair_of(verifier: &str) -> Pkce {
    Pkce {
        verifier: Secret::new(verifier),
        challenge: pkce_s256_challenge(verifier),
        state: String::from("s"),
    }
}

#[test]
fn the_code_is_traded_with_the_verifier_and_no_secret() {
    let http = ScriptedHttp::new();
    let gl = gitlab("gitlab.com");
    http.push(Ok(http_reply(
        200,
        &[],
        r#"{"access_token":"at","token_type":"Bearer","expires_in":7200,"refresh_token":"rt","scope":"read_api read_user"}"#,
    )));
    let pair = pair_of("verifier-verifier-verifier-verifier-1234");
    let tokens = exchange_code(&http, &gl, "app", "http://127.0.0.1:7171/auth/redirect", Returned { code: "the-code", state: "s" }, &pair)
        .expect("tokens");
    assert_eq!(tokens.expires_in, Some(7200));
    assert_eq!(tokens.scopes, vec!["read_api", "read_user"]);
    let body = body_of(&http.calls()[0]);
    assert!(body.contains("grant_type=authorization_code"), "{body}");
    assert!(body.contains("code=the-code"), "{body}");
    assert!(body.contains("code_verifier=verifier-verifier-verifier-verifier-1234"), "{body}");
    assert!(!body.contains("client_secret"), "{body}");
    // GitHub says "bad_verification_code" with a 200; it is a rejected sign-in, not a protocol error.
    http.push(Ok(http_reply(200, &[], r#"{"error":"bad_verification_code","error_description":"expired"}"#)));
    let error = exchange_code(&http, &github(), "app", "http://127.0.0.1/cb", Returned { code: "x", state: "s" }, &pair).expect_err("bad");
    assert!(error.needs_new_sign_in(), "{error:?}");
    // A code that is no code is not sent.
    let long = "c".repeat(MAX_FIELD_LEN + 1);
    for code in ["", long.as_str()] {
        assert!(matches!(
            exchange_code(&http, &github(), "app", "http://127.0.0.1/cb", Returned { code: code, state: "s" }, &pair),
            Err(SignInError::Limit(_))
        ));
    }
    assert_eq!(http.calls().len(), 2);
}

#[test]
fn a_token_that_is_not_a_bearer_token_or_has_none_is_refused() {
    let http = ScriptedHttp::new();
    let pair = pair_of("v");
    for (body, what) in [
        (r#"{"access_token":"a","token_type":"mac"}"#, "mac"),
        (r#"{"token_type":"bearer"}"#, "no token"),
        ("<html>", "html"),
    ] {
        http.push(Ok(http_reply(200, &[], body)));
        let error = exchange_code(&http, &github(), "c", "https://x.example/cb", Returned { code: "code", state: "s" }, &pair).expect_err(what);
        assert!(matches!(error, SignInError::Protocol(_)), "{what}: {error:?}");
    }
}

#[test]
fn a_refresh_sends_the_refresh_token_and_keeps_the_old_one_when_none_comes_back() {
    let http = ScriptedHttp::new();
    http.push(Ok(http_reply(200, &[], &token_json(NEW_ACCESS, NEW_REFRESH))));
    let tokens = refresh_tokens(&http, &github(), "client-1", &Secret::new(REFRESH)).expect("tokens");
    let body = body_of(&http.calls()[0]);
    assert!(body.contains("grant_type=refresh_token"), "{body}");
    assert!(body.contains(&format!("refresh_token={REFRESH}")), "{body}");
    assert!(!body.contains("client_secret"), "{body}");
    let grant = tokens.into_grant(NOW, None);
    assert_eq!(grant.kind, GrantKind::Oauth);
    assert_eq!(grant.expires_at, Some(NOW + 28_800_000));
    assert_eq!(grant.refresh.as_ref().map(Secret::expose), Some(NEW_REFRESH));
    // A host that does not repeat the refresh token: the old one stays.
    let old = Grant {
        kind: GrantKind::Oauth,
        access: Secret::new(ACCESS),
        refresh: Some(Secret::new(REFRESH)),
        expires_at: Some(NOW),
    };
    let kept = Tokens {
        access: Secret::new(NEW_ACCESS),
        refresh: None,
        expires_in: Some(7200),
        scopes: Vec::new(),
    }
    .into_grant(NOW, Some(&old));
    assert_eq!(kept.refresh.as_ref().map(Secret::expose), Some(REFRESH));
    // A lifetime that cannot be right is cut, and none or zero means "no expiry stated".
    let long = Tokens {
        access: Secret::new("a"),
        refresh: None,
        expires_in: Some(u64::MAX),
        scopes: Vec::new(),
    }
    .into_grant(NOW, None);
    assert_eq!(long.expires_at, Some(NOW + i64::try_from(MAX_LIFETIME_SECS).expect("secs") * 1000));
}

fn refresher(http: Arc<ScriptedHttp>) -> OAuthRefresher {
    let mut clients = BTreeMap::new();
    clients.insert(
        String::from("github.com"),
        HostClient {
            forge: ForgeKind::Github,
            client_id: String::from("client-1"),
        },
    );
    OAuthRefresher::new(http, clients, Arc::new(|| NOW))
}

fn near_end() -> Grant {
    Grant {
        kind: GrantKind::Oauth,
        access: Secret::new(ACCESS),
        refresh: Some(Secret::new(REFRESH)),
        expires_at: Some(NOW + 60_000),
    }
}

#[test]
fn the_grant_store_renews_a_grant_near_its_end_once_and_a_second_caller_reads_the_new_one() {
    let http = Arc::new(ScriptedHttp::new());
    http.push(Ok(http_reply(200, &[], &token_json(NEW_ACCESS, NEW_REFRESH))));
    let grants = GrantStore::new(Arc::new(MemoryKeyring::new()));
    let id = AccountId::of("github.com", "mia-k");
    grants.save(&id, &near_end()).expect("save");
    let r = refresher(http.clone());
    let first = grants.access_token(&id, NOW, Some(&r)).expect("token");
    assert_eq!(first.expose(), NEW_ACCESS);
    let second = grants.access_token(&id, NOW + 1000, Some(&r)).expect("token");
    assert_eq!(second.expose(), NEW_ACCESS);
    assert_eq!(http.calls().len(), 1, "one refresh, not two");
    let stored = grants.load(&id).expect("load").expect("there");
    assert_eq!(stored.refresh.as_ref().map(Secret::expose), Some(NEW_REFRESH));
    assert_eq!(stored.expires_at, Some(NOW + 28_800_000));
}

#[test]
fn a_refresh_token_the_host_rejects_is_a_sign_in_again_and_a_dead_host_is_a_transport_error() {
    let http = Arc::new(ScriptedHttp::new());
    let grants = GrantStore::new(Arc::new(MemoryKeyring::new()));
    let id = AccountId::of("github.com", "mia-k");
    let r = refresher(http.clone());
    grants.save(&id, &near_end()).expect("save");
    http.push(Ok(http_reply(200, &[], r#"{"error":"bad_refresh_token","error_description":"gone"}"#)));
    assert_eq!(grants.access_token(&id, NOW, Some(&r)), Err(ForgeError::Unauthorized));
    http.push(Err(String::from("no route")));
    assert!(matches!(grants.access_token(&id, NOW, Some(&r)), Err(ForgeError::Transport(_))));
    // The grant is as it was: a failed refresh never deletes the token.
    assert!(grants.load(&id).expect("load").is_some());
    // A host with no client in the config cannot be refreshed here.
    let other = AccountId::of("ghe.corp.example", "mia-k");
    grants.save(&other, &near_end()).expect("save");
    assert_eq!(grants.access_token(&other, NOW, Some(&r)), Err(ForgeError::Unauthorized));
    assert_eq!(http.calls().len(), 2);
}

#[test]
fn an_account_on_a_host_with_a_port_finds_its_client() {
    let http = Arc::new(ScriptedHttp::new());
    http.push(Ok(http_reply(
        200,
        &[],
        r#"{"access_token":"at2","token_type":"bearer","expires_in":7200,"refresh_token":"rt2"}"#,
    )));
    let mut clients = BTreeMap::new();
    clients.insert(
        String::from("git.corp.example:8443"),
        HostClient {
            forge: ForgeKind::Gitlab,
            client_id: String::from("lab-app"),
        },
    );
    let r = OAuthRefresher::new(http.clone(), clients, Arc::new(|| NOW));
    let id = AccountId::of("git.corp.example:8443", "mia");
    let fresh = r.refresh_account(&id, &near_end()).expect("fresh");
    assert_eq!(fresh.access.expose(), "at2");
    assert_eq!(http.calls()[0].url, "https://git.corp.example:8443/oauth/token");
    assert!(body_of(&http.calls()[0]).contains("client_id=lab-app"));
    // The plain refresh, with no account, says what is missing.
    assert!(matches!(r.refresh(&near_end()), Err(ForgeError::Limit(_))));
}

#[test]
fn github_revokes_in_the_persons_settings_and_gitlab_is_asked() {
    let http = ScriptedHttp::new();
    let token = Secret::new(ACCESS);
    assert_eq!(
        revoke(&http, &github(), "client-1", &token),
        Revoked::InAccount(String::from("https://github.com/settings/connections/applications/client-1"))
    );
    assert!(http.calls().is_empty(), "GitHub is not asked: the app's secret is needed");
    let gl = gitlab("gitlab.com");
    http.push(Ok(http_reply(200, &[], "{}")));
    assert_eq!(revoke(&http, &gl, "app", &token), Revoked::Done);
    let body = body_of(&http.calls()[0]);
    assert_eq!(body, format!("client_id=app&token={ACCESS}"));
    http.push(Ok(http_reply(401, &[], r#"{"error":"invalid_client"}"#)));
    let Revoked::Failed(why) = revoke(&http, &gl, "app", &token) else {
        panic!("the refusal is reported");
    };
    assert!(why.contains("401") && why.contains("invalid_client"), "{why}");
    assert!(!why.contains(ACCESS));
    http.push(Err(String::from("offline")));
    assert!(matches!(revoke(&http, &gl, "app", &token), Revoked::Failed(_)));
}

#[test]
fn a_device_sign_in_ends_with_an_account_in_the_index_and_the_grant_in_the_keyring() {
    let dir = tempfile::tempdir().expect("temp dir");
    let index = IndexFile::at(dir.path().join("forge").join("accounts.json"));
    let grants = GrantStore::new(Arc::new(MemoryKeyring::new()));
    let http = Arc::new(ScriptedHttp::new());
    http.push(Ok(http_reply(200, &[("X-OAuth-Scopes", "repo, read:org")], r#"{"login":"Mia-K","id":4242,"name":"Mia K."}"#)));
    http.push(Ok(http_reply(200, &[], r#"[{"login":"acme"}]"#)));
    let tokens = Tokens {
        access: Secret::new(ACCESS),
        refresh: Some(Secret::new(REFRESH)),
        expires_in: Some(28800),
        scopes: vec![String::from("repo")],
    };
    let landing = Landing {
        index: &index,
        grants: &grants,
        forge: ForgeKind::Github,
        host: "github.com",
        now_ms: NOW,
    };
    let account = add_oauth(http.clone(), &landing, tokens, SignIn::DeviceFlow).expect("added");
    assert_eq!(account.login, "Mia-K");
    assert_eq!(account.methods, vec![SignIn::DeviceFlow]);
    assert_eq!(account.expires_at, Some(NOW + 28_800_000));
    assert_eq!(account.orgs, vec!["acme"]);
    let stored = grants.load(&account.id).expect("load").expect("there");
    assert_eq!(stored.kind, GrantKind::Oauth);
    assert_eq!(stored.refresh.as_ref().map(Secret::expose), Some(REFRESH));
    let index_text = serde_json::to_string(&index.read().expect("read")).expect("json");
    assert!(!index_text.contains(ACCESS) && !index_text.contains(REFRESH), "{index_text}");
    // The first call asked who the access token belongs to, as a Bearer token.
    assert!(http.calls()[0].headers.iter().any(|(n, v)| n == "Authorization" && v == &format!("Bearer {ACCESS}")));
}

#[test]
fn a_rejected_access_token_stores_nothing_and_a_pasted_method_is_not_an_oauth_method() {
    let dir = tempfile::tempdir().expect("temp dir");
    let index = IndexFile::at(dir.path().join("forge").join("accounts.json"));
    let grants = GrantStore::new(Arc::new(MemoryKeyring::new()));
    let http = Arc::new(ScriptedHttp::new());
    http.push(Ok(http_reply(401, &[], r#"{"message":"Bad credentials"}"#)));
    let tokens = || Tokens {
        access: Secret::new(ACCESS),
        refresh: None,
        expires_in: None,
        scopes: Vec::new(),
    };
    let landing = Landing {
        index: &index,
        grants: &grants,
        forge: ForgeKind::Github,
        host: "github.com",
        now_ms: NOW,
    };
    assert_eq!(
        add_oauth(http.clone(), &landing, tokens(), SignIn::Pkce),
        Err(ForgeError::Unauthorized)
    );
    assert!(index.read().expect("read").accounts.is_empty());
    assert!(!grants.exists(&AccountId::of("github.com", "mia-k")).expect("exists"));
    let calls = http.calls().len();
    assert!(matches!(
        add_oauth(http.clone(), &landing, tokens(), SignIn::Pasted),
        Err(ForgeError::Limit(_))
    ));
    assert_eq!(http.calls().len(), calls, "nothing was sent");
}

#[test]
fn a_github_app_asks_for_no_scopes_and_everything_else_as_before() {
    assert_eq!(scopes_for_client(ForgeKind::Github, true, ClientKind::GithubApp), "");
    assert_eq!(scopes_for_client(ForgeKind::Github, false, ClientKind::OAuthApp), "repo read:org");
    assert_eq!(scopes_for_client(ForgeKind::Gitlab, false, ClientKind::GithubApp), "read_api read_user read_repository");
    assert_eq!(ClientKind::default(), ClientKind::OAuthApp);
}

#[test]
fn a_device_start_with_no_scope_sends_no_scope_field() {
    let http = ScriptedHttp::new();
    http.push(Ok(http_reply(
        200,
        &[],
        r#"{"device_code":"dc","user_code":"WDJB-MJHT","verification_uri":"https://github.com/login/device","expires_in":900,"interval":5}"#,
    )));
    let ep = endpoints(ForgeKind::Github, "github.com").expect("endpoints");
    device_start(&http, &ep, "Iv1.abc", scopes_for_client(ForgeKind::Github, false, ClientKind::GithubApp), 0).expect("code");
    let body = String::from_utf8_lossy(&http.calls()[0].body).to_string();
    assert!(!body.contains("scope"), "{body}");
    assert!(body.contains("client_id=Iv1.abc"), "{body}");
}
