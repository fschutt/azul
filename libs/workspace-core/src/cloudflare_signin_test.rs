//! The sign-in with Cloudflare without a network: what it refuses before anything is sent, the
//! address it makes, the record it keeps. The whole flow against the consent simulator is in the
//! testbeds (`cloudflare_oauth_sim_test`).

use super::*;

use std::{collections::VecDeque, sync::Mutex};

use azul_crypto::error::RngError;
use azul_storage::{
    keyring::MemoryKeyring,
    transport::{HttpCall, HttpReply},
};

const ID: &str = "synthetic-client-id";
const BACK: &str = "io.azlin.workspace:/cloudflare";

/// Answers from a queue and keeps what was asked.
struct Scripted {
    calls: Mutex<Vec<HttpCall>>,
    replies: Mutex<VecDeque<Result<HttpReply, String>>>,
}

impl Scripted {
    fn new(replies: Vec<Result<HttpReply, String>>) -> Scripted {
        Scripted { calls: Mutex::new(Vec::new()), replies: Mutex::new(replies.into()) }
    }

    fn silent() -> Scripted {
        Scripted::new(Vec::new())
    }

    fn calls(&self) -> usize {
        self.calls.lock().unwrap().len()
    }
}

impl Transport for Scripted {
    fn send(&self, call: &HttpCall) -> Result<HttpReply, String> {
        self.calls.lock().unwrap().push(call.clone());
        self.replies.lock().unwrap().pop_front().unwrap_or_else(|| Err("nothing to answer".to_string()))
    }
}

fn reply(status: u16, body: &str) -> Result<HttpReply, String> {
    Ok(HttpReply { status, headers: Vec::new(), body: body.as_bytes().to_vec() })
}

fn setup() -> SignInSetup {
    SignInSetup::new(ID, BACK, &["zone:read", "dns_records:edit"]).unwrap()
}

/// Random numbers that count up, so a test knows what the verifier and the state are.
struct Counting(u8);

impl Rng for Counting {
    fn fill(&mut self, out: &mut [u8]) -> Result<(), RngError> {
        for byte in out {
            *byte = self.0;
            self.0 = self.0.wrapping_add(1);
        }
        Ok(())
    }
}

struct Failing;

impl Rng for Failing {
    fn fill(&mut self, _: &mut [u8]) -> Result<(), RngError> {
        Err(RngError)
    }
}

fn query_of(url: &str) -> Vec<(String, String)> {
    query_pairs(url.split_once('?').unwrap().1)
}

#[test]
fn a_blank_client_id_is_not_set_up_and_says_so_in_plain_words() {
    let blank = SignInSetup::new("   ", "", &[]).unwrap();
    assert!(!blank.is_set_up());
    assert_eq!(blank.require_set_up().unwrap_err().key, "azworkspace-cfsign-not-set-up");
    assert_eq!(blank.begin().unwrap_err().key, "azworkspace-cfsign-not-set-up");
    let net = Scripted::silent();
    let begin = setup().begin().unwrap();
    assert_eq!(blank.finish(&begin, &format!("{BACK}?code=x&state={}", begin.state), &net).unwrap_err().key, "azworkspace-cfsign-not-set-up");
    assert_eq!(blank.access_token(&MemoryKeyring::new(), &net).unwrap_err().key, "azworkspace-cfsign-not-set-up");
    assert_eq!(net.calls(), 0, "a sign-in that is not set up sends nothing");
    assert!(setup().is_set_up());
    assert!(setup().require_set_up().is_ok());
}

#[test]
fn the_settings_refuse_what_is_too_long_or_unsafe() {
    let invalid = |id: &str, back: &str, scopes: &[&str]| SignInSetup::new(id, back, scopes).unwrap_err();
    let long_id = "x".repeat(MAX_CLIENT_ID_CHARS + 1);
    assert_eq!(invalid(&long_id, BACK, &[]).get("field"), Some("client_id"));
    assert_eq!(invalid("two words", BACK, &[]).get("field"), Some("client_id"));
    assert_eq!(invalid("a\nb", BACK, &[]).get("field"), Some("client_id"));
    let long_back = format!("https://example.org/{}", "p".repeat(MAX_REDIRECT_CHARS));
    for back in [long_back.as_str(), "javascript:alert(1)", "data:text/html,x", "file:///etc/passwd", "ftp://example.org/x", "http://example.org/cb", "https://", "https://example.org/cb#frag", "plain", "nodots:/cb", "https://example.org/a b"] {
        assert_eq!(invalid(ID, back, &[]).get("field"), Some("redirect_uri"), "{back}");
    }
    for back in ["https://example.org/cb", "http://127.0.0.1:8123/cb", "http://localhost/cb", "http://[::1]:9/cb", BACK] {
        assert!(SignInSetup::new(ID, back, &[]).is_ok(), "{back}");
    }
    let many: Vec<String> = (0..=MAX_SCOPES).map(|n| format!("scope{n}")).collect();
    let many: Vec<&str> = many.iter().map(String::as_str).collect();
    assert_eq!(invalid(ID, BACK, &many).get("field"), Some("scopes"));
    let long_scope = "s".repeat(MAX_SCOPE_CHARS + 1);
    assert_eq!(invalid(ID, BACK, &[long_scope.as_str()]).get("field"), Some("scopes"));
    assert_eq!(invalid(ID, BACK, &["a b"]).get("field"), Some("scopes"));
    // the same scope twice is asked once, a blank one not at all
    let tidy = SignInSetup::new(ID, BACK, &["zone:read", " zone:read ", "", "dns_records:edit"]).unwrap();
    assert_eq!(tidy.scopes(), ["zone:read", "dns_records:edit"]);
}

#[test]
fn the_address_to_open_holds_the_hash_of_the_verifier_and_never_the_verifier() {
    let begin = setup().begin_with(&mut Counting(1)).unwrap();
    assert!(begin.url.starts_with("https://dash.cloudflare.com/oauth2/auth?"));
    let query = query_of(&begin.url);
    let get = |name: &str| query.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str());
    assert_eq!(get("response_type"), Some("code"));
    assert_eq!(get("client_id"), Some(ID));
    assert_eq!(get("redirect_uri"), Some(BACK));
    assert_eq!(get("code_challenge_method"), Some("S256"));
    assert_eq!(get("code_challenge"), Some(pkce_s256_challenge(begin.verifier.expose()).as_str()));
    assert_eq!(get("state"), Some(begin.state.as_str()));
    assert_eq!(get("scope"), Some("zone:read dns_records:edit"));
    assert!(!begin.url.contains(begin.verifier.expose()), "the verifier stays in the app");
    // the shortest verifier RFC 7636 allows is 43 characters, and the state is long enough for any server
    assert_eq!(begin.verifier.expose().len(), 43);
    assert_eq!(begin.state.len(), 43, "32 random bytes, as the verifier");
    // a space in the scope is %20, a plus would be read as a plus
    assert!(begin.url.contains("scope=zone%3Aread%20dns_records%3Aedit"), "{}", begin.url);
    assert!(!begin.url.contains('+'));
    // no scopes: no scope parameter
    let none = SignInSetup::new(ID, BACK, &[]).unwrap().begin().unwrap();
    assert!(!none.url.contains("scope="));
}

#[test]
fn every_start_has_its_own_verifier_and_state() {
    let first = setup().begin().unwrap();
    let second = setup().begin().unwrap();
    assert_ne!(first.verifier.expose(), second.verifier.expose());
    assert_ne!(first.state, second.state);
    assert_ne!(first.url, second.url);
}

#[test]
fn a_system_without_random_numbers_starts_nothing() {
    assert_eq!(setup().begin_with(&mut Failing).unwrap_err().key, "azworkspace-cfsign-random-failed");
}

#[test]
fn an_answer_that_is_not_for_this_sign_in_is_not_traded() {
    let begin = setup().begin().unwrap();
    let net = Scripted::silent();
    let key = |returned: &str| setup().finish(&begin, returned, &net).unwrap_err().key;
    let good_state = &begin.state;
    assert_eq!(key(&format!("https://evil.example/cb?code=c&state={good_state}")), "azworkspace-cfsign-redirect");
    assert_eq!(key(&format!("{BACK}x?code=c&state={good_state}")), "azworkspace-cfsign-redirect");
    assert_eq!(key(&format!("{BACK}?code=c&state=other")), "azworkspace-cfsign-state");
    assert_eq!(key(&format!("{BACK}?code=c")), "azworkspace-cfsign-state");
    assert_eq!(key(&format!("{BACK}?error=access_denied")), "azworkspace-cfsign-state", "an error without our state is not believed either");
    assert_eq!(key(BACK), "azworkspace-cfsign-state");
    assert_eq!(key(&format!("{BACK}?state={good_state}")), "azworkspace-cfsign-no-code");
    assert_eq!(key(&format!("{BACK}?code=&state={good_state}")), "azworkspace-cfsign-no-code");
    let long = format!("{BACK}?code={}&state={good_state}", "c".repeat(MAX_RETURNED_CHARS));
    assert_eq!(key(&long), "azworkspace-cfsign-redirect");
    assert_eq!(net.calls(), 0, "nothing was traded");
}

#[test]
fn a_code_with_escapes_is_decoded_before_it_is_traded() {
    let begin = setup().begin_with(&mut Counting(7)).unwrap();
    let net = Scripted::new(vec![reply(200, r#"{"access_token":"at","token_type":"bearer"}"#)]);
    let returned = format!("{BACK}?code=c%2Fd%20e&state={}", begin.state);
    let signed = setup().finish(&begin, &returned, &net).unwrap();
    assert_eq!(signed.access_token.expose(), "at");
    let body = String::from_utf8(net.calls.lock().unwrap()[0].body.clone()).unwrap();
    let pairs = query_pairs(&body);
    assert_eq!(pairs.iter().find(|(k, _)| k == "code").map(|(_, v)| v.as_str()), Some("c/d e"));
}

#[test]
fn a_no_from_the_user_and_an_error_from_cloudflare_have_their_own_words() {
    let begin = setup().begin().unwrap();
    let net = Scripted::silent();
    let denied = setup().finish(&begin, &format!("{BACK}?error=access_denied&state={}", begin.state), &net).unwrap_err();
    assert_eq!(denied.key, "azworkspace-cfsign-denied");
    let stopped = setup().finish(&begin, &format!("{BACK}?error=server_error&state={}", begin.state), &net).unwrap_err();
    assert_eq!(stopped.key, "azworkspace-cfsign-error");
    assert_eq!(stopped.get("reason"), Some("server_error"));
    let long = format!("{BACK}?error={}&state={}", "e".repeat(500), begin.state);
    let capped = setup().finish(&begin, &long, &net).unwrap_err();
    assert_eq!(capped.get("reason").unwrap().chars().count(), 80);
    assert_eq!(net.calls(), 0);
}

#[test]
fn the_code_is_traded_with_the_verifier_and_the_client_id_but_no_secret() {
    let begin = setup().begin().unwrap();
    let net = Scripted::new(vec![reply(200, r#"{"access_token":"at-1","token_type":"Bearer","expires_in":3600,"refresh_token":"rt-1","scope":"zone:read"}"#)]);
    let signed = setup().finish(&begin, &format!("{BACK}?code=the-code&state={}", begin.state), &net).unwrap();
    assert_eq!(signed.access_token.expose(), "at-1");
    assert_eq!(signed.expires_in, Some(3600));
    assert_eq!(signed.scope.as_deref(), Some("zone:read"));
    let login = signed.login.clone().unwrap();
    assert_eq!((login.client_id.as_str(), login.refresh_token.as_str()), (ID, "rt-1"));
    assert!(signed.note().is_none());
    let call = net.calls.lock().unwrap()[0].clone();
    assert_eq!(call.url, "https://dash.cloudflare.com/oauth2/token");
    let form = String::from_utf8(call.body).unwrap();
    let pairs = query_pairs(&form);
    let get = |name: &str| pairs.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone());
    assert_eq!(get("grant_type").as_deref(), Some("authorization_code"));
    assert_eq!(get("code").as_deref(), Some("the-code"));
    assert_eq!(get("code_verifier").as_deref(), Some(begin.verifier.expose()));
    assert_eq!(get("redirect_uri").as_deref(), Some(BACK));
    assert_eq!(get("client_id").as_deref(), Some(ID));
    assert_eq!(get("client_secret"), None, "a public client has no secret");
}

#[test]
fn no_refresh_token_means_a_sign_in_for_this_session_and_the_user_is_told() {
    let begin = setup().begin().unwrap();
    let net = Scripted::new(vec![reply(200, r#"{"access_token":"at-1","token_type":"bearer"}"#)]);
    let signed = setup().finish(&begin, &format!("{BACK}?code=c&state={}", begin.state), &net).unwrap();
    assert!(signed.login.is_none());
    assert_eq!(signed.expires_in, None);
    assert_eq!(signed.note().unwrap().key, "azworkspace-cfsign-no-refresh");
    // an empty refresh token is none
    let net = Scripted::new(vec![reply(200, r#"{"access_token":"at-1","token_type":"bearer","refresh_token":""}"#)]);
    assert!(setup().finish(&begin, &format!("{BACK}?code=c&state={}", begin.state), &net).unwrap().login.is_none());
}

#[test]
fn a_refused_code_a_dead_endpoint_and_a_garbled_answer_each_have_words() {
    let begin = setup().begin().unwrap();
    let returned = format!("{BACK}?code=c&state={}", begin.state);
    let key = |replies: Vec<Result<HttpReply, String>>| setup().finish(&begin, &returned, &Scripted::new(replies)).unwrap_err().key;
    assert_eq!(key(vec![reply(400, r#"{"error":"invalid_grant"}"#)]), "azworkspace-cfsign-code-refused");
    assert_eq!(key(vec![reply(401, r#"{"error":"invalid_client"}"#)]), "azworkspace-cfsign-code-refused");
    assert_eq!(key(vec![Err("timed out".to_string())]), "azworkspace-cfsign-unreachable");
    assert_eq!(key(vec![reply(503, "unavailable")]), "azworkspace-cfsign-unreachable");
    assert_eq!(key(vec![reply(200, "<html>")]), "azworkspace-cfsign-answer-unreadable");
    assert_eq!(key(vec![reply(200, r#"{"token_type":"bearer"}"#)]), "azworkspace-cfsign-answer-unreadable");
    assert_eq!(key(vec![reply(200, r#"{"access_token":"a","token_type":"mac"}"#)]), "azworkspace-cfsign-answer-unreadable");
    let odd = setup().finish(&begin, &returned, &Scripted::new(vec![reply(400, r#"{"error":"invalid_scope"}"#)])).unwrap_err();
    assert_eq!((odd.key.as_str(), odd.get("reason")), ("azworkspace-cfsign-error", Some("invalid_scope")));
}

#[test]
fn nothing_is_signed_in_without_a_saved_record_and_nothing_is_sent() {
    let keyring = MemoryKeyring::new();
    let net = Scripted::silent();
    assert_eq!(setup().access_token(&keyring, &net).unwrap_err().key, "azworkspace-cfsign-not-signed-in");
    assert_eq!(setup().sign_out(&keyring, &net).unwrap(), SignedOut::WasNotSignedIn);
    assert_eq!(net.calls(), 0);
    // a record made for another client is not this sign-in
    CloudflareLogin::new("another-client", "rt-x", None).save(&keyring).unwrap();
    assert_eq!(setup().access_token(&keyring, &net).unwrap_err().key, "azworkspace-cfsign-not-signed-in");
    assert_eq!(net.calls(), 0);
}

#[test]
fn the_saved_record_is_versioned_and_a_newer_layout_is_not_guessed_at() {
    let keyring = MemoryKeyring::new();
    assert!(CloudflareLogin::load(&keyring).unwrap().is_none());
    let login = CloudflareLogin::new(ID, "rt-1", Some("zone:read"));
    login.save(&keyring).unwrap();
    assert_eq!(CloudflareLogin::load(&keyring).unwrap(), Some(login.clone()));
    let text = keyring.get(LOGIN_ENTRY).unwrap().unwrap();
    assert!(matches!(login.header.kind(), Ok(RecordKind::Token)), "the record carries the header of a token");
    assert!(!text.contains("access"), "no access token is ever written");
    // a layout of the future
    let mut newer = login.clone();
    newer.header.fmt_ver = LOGIN_VERSION + 1;
    newer.save(&keyring).unwrap();
    assert_eq!(CloudflareLogin::load(&keyring).unwrap_err().key, "azworkspace-cfsign-stored-unreadable");
    // another kind of record under the same name
    let mut other = login.clone();
    other.header = Header::plain(RecordKind::File, 1);
    other.save(&keyring).unwrap();
    assert_eq!(CloudflareLogin::load(&keyring).unwrap_err().key, "azworkspace-cfsign-stored-unreadable");
    // text that is no record at all
    keyring.set(LOGIN_ENTRY, "not json").unwrap();
    assert_eq!(CloudflareLogin::load(&keyring).unwrap_err().key, "azworkspace-cfsign-stored-unreadable");
    // forgetting it twice is fine
    CloudflareLogin::forget(&keyring).unwrap();
    CloudflareLogin::forget(&keyring).unwrap();
    assert!(CloudflareLogin::load(&keyring).unwrap().is_none());
}

#[test]
fn a_debug_print_never_shows_a_token_or_the_verifier() {
    let begin = setup().begin().unwrap();
    let login = CloudflareLogin::new(ID, "rt-very-secret", None);
    let signed = Signed { access_token: Secret::new("at-very-secret"), expires_in: None, scope: None, login: Some(login.clone()) };
    let shown = format!("{login:?} {signed:?} {begin:?}");
    for secret in ["rt-very-secret", "at-very-secret", begin.verifier.expose()] {
        assert!(!shown.contains(secret), "{shown}");
    }
}

#[test]
fn a_server_that_is_down_does_not_end_the_saved_sign_in() {
    let keyring = MemoryKeyring::new();
    CloudflareLogin::new(ID, "rt-1", None).save(&keyring).unwrap();
    for down in [reply(503, "down"), reply(500, "{}"), Err("connection reset".to_string())] {
        let net = Scripted::new(vec![down]);
        assert_eq!(setup().access_token(&keyring, &net).unwrap_err().key, "azworkspace-cfsign-unreachable");
        assert_eq!(CloudflareLogin::load(&keyring).unwrap().unwrap().refresh_token, "rt-1");
    }
}

#[test]
fn a_refused_refresh_token_is_taken_out_of_the_key_store() {
    let keyring = MemoryKeyring::new();
    CloudflareLogin::new(ID, "rt-1", None).save(&keyring).unwrap();
    let net = Scripted::new(vec![reply(400, r#"{"error":"invalid_grant"}"#)]);
    assert_eq!(setup().access_token(&keyring, &net).unwrap_err().key, "azworkspace-cfsign-expired");
    assert!(CloudflareLogin::load(&keyring).unwrap().is_none());
}

#[test]
fn a_rotated_refresh_token_is_saved_before_the_access_token_is_handed_out() {
    let keyring = MemoryKeyring::new();
    CloudflareLogin::new(ID, "rt-1", Some("zone:read")).save(&keyring).unwrap();
    let net = Scripted::new(vec![reply(200, r#"{"access_token":"at-2","token_type":"bearer","refresh_token":"rt-2","scope":"zone:read dns_records:edit"}"#)]);
    let token = setup().access_token(&keyring, &net).unwrap();
    assert_eq!(token.expose(), "at-2");
    let saved = CloudflareLogin::load(&keyring).unwrap().unwrap();
    assert_eq!((saved.refresh_token.as_str(), saved.scope.as_deref()), ("rt-2", Some("zone:read dns_records:edit")));
    // an answer with no new refresh token leaves the old one in place
    let net = Scripted::new(vec![reply(200, r#"{"access_token":"at-3","token_type":"bearer"}"#)]);
    assert_eq!(setup().access_token(&keyring, &net).unwrap().expose(), "at-3");
    assert_eq!(CloudflareLogin::load(&keyring).unwrap().unwrap().refresh_token, "rt-2");
    // the same refresh token again changes nothing in the store
    let net = Scripted::new(vec![reply(200, r#"{"access_token":"at-4","token_type":"bearer","refresh_token":"rt-2"}"#)]);
    assert_eq!(setup().access_token(&keyring, &net).unwrap().expose(), "at-4");
    assert_eq!(CloudflareLogin::load(&keyring).unwrap().unwrap().refresh_token, "rt-2");
}

#[test]
fn a_sign_out_that_fails_keeps_the_record_so_the_user_can_try_again() {
    let keyring = MemoryKeyring::new();
    CloudflareLogin::new(ID, "rt-1", None).save(&keyring).unwrap();
    for failing in [reply(503, "down"), Err("timed out".to_string()), reply(400, r#"{"error":"invalid_request"}"#)] {
        let net = Scripted::new(vec![failing]);
        assert_eq!(setup().sign_out(&keyring, &net).unwrap_err().key, "azworkspace-cfsign-revoke-failed");
        assert!(CloudflareLogin::load(&keyring).unwrap().is_some());
    }
    // a token the server does not know any more is as good as ended
    let net = Scripted::new(vec![reply(400, r#"{"error":"invalid_token"}"#)]);
    assert_eq!(setup().sign_out(&keyring, &net).unwrap(), SignedOut::Done);
    assert!(CloudflareLogin::load(&keyring).unwrap().is_none());
}

#[test]
fn the_revoke_call_goes_to_cloudflares_revoke_address_with_the_refresh_token_only() {
    let keyring = MemoryKeyring::new();
    CloudflareLogin::new(ID, "rt-1", None).save(&keyring).unwrap();
    let net = Scripted::new(vec![reply(200, "{}")]);
    assert_eq!(setup().sign_out(&keyring, &net).unwrap(), SignedOut::Done);
    let call = net.calls.lock().unwrap()[0].clone();
    assert_eq!(call.url, "https://dash.cloudflare.com/oauth2/revoke");
    assert_eq!(String::from_utf8(call.body).unwrap(), "token=rt-1");
}
