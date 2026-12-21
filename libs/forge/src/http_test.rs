//! The session layer: rate state, classification of failed answers, ETag, paging and its caps.

use super::*;
use crate::{
    testkit::{api_reply, ScriptedApi},
    transport::{ApiRoot, TransportKind},
};

fn session(api: ScriptedApi) -> Session {
    Session::new(Box::new(api), ApiRoot::github_com())
}

#[test]
fn rate_state_is_read_from_github_and_gitlab_headers() {
    let github = api_reply(
        200,
        &[
            ("X-Ratelimit-Limit", "5000"),
            ("X-Ratelimit-Remaining", "2884"),
            ("X-Ratelimit-Reset", "1796826839"),
            ("X-Ratelimit-Resource", "core"),
        ],
        "{}",
    );
    let state = RateState::from_reply(&github);
    assert_eq!(state.limit, Some(5000));
    assert_eq!(state.remaining, Some(2884));
    assert_eq!(state.reset_at, Some(1_796_826_839));
    assert_eq!(state.resource.as_deref(), Some("core"));

    let gitlab = api_reply(200, &[("RateLimit-Limit", "2000"), ("RateLimit-Remaining", "1999"), ("RateLimit-Reset", "1700000000")], "{}");
    let state = RateState::from_reply(&gitlab);
    assert_eq!((state.limit, state.remaining, state.reset_at), (Some(2000), Some(1999), Some(1_700_000_000)));

    let none = RateState::from_reply(&api_reply(200, &[("X-Ratelimit-Remaining", "not a number")], "{}"));
    assert_eq!(none.remaining, None);
}

#[test]
fn a_used_up_window_says_how_long_to_wait() {
    let state = RateState { remaining: Some(0), reset_at: Some(1_000), ..RateState::default() };
    assert_eq!(state.wait_secs(900), Some(100));
    assert_eq!(state.wait_secs(1_000), None);
    let asked = RateState { retry_after_secs: Some(60), ..RateState::default() };
    assert_eq!(asked.wait_secs(0), Some(60));
    assert_eq!(RateState { remaining: Some(5), reset_at: Some(1_000), ..RateState::default() }.wait_secs(0), None);
}

#[test]
fn absorbing_keeps_what_the_newer_answer_lacks() {
    let mut state = RateState { limit: Some(5000), remaining: Some(10), reset_at: Some(5), resource: Some(String::from("core")), retry_after_secs: Some(3) };
    state.absorb(RateState { remaining: Some(9), ..RateState::default() });
    assert_eq!((state.limit, state.remaining, state.reset_at), (Some(5000), Some(9), Some(5)));
    assert_eq!(state.retry_after_secs, None, "a wait is only as old as the answer that asked for it");
}

#[test]
fn failed_answers_are_classified() {
    let unauthorized = api_reply(401, &[], "{\"message\":\"Bad credentials\"}");
    assert_eq!(classify(&unauthorized), Some(ForgeError::Unauthorized));
    assert_eq!(classify(&api_reply(404, &[], "{}")), Some(ForgeError::NotFound));
    assert_eq!(classify(&api_reply(200, &[], "{}")), None);
    assert_eq!(classify(&api_reply(304, &[], "")), None);
    assert_eq!(classify(&api_reply(302, &[("Location", "https://x")], "")), None);
    match classify(&api_reply(500, &[], "{\"message\":\"boom\"}")) {
        Some(ForgeError::Status { status: 500, message }) => assert_eq!(message, "boom"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_rate_limit_is_told_from_a_missing_scope() {
    let primary = api_reply(403, &[("X-Ratelimit-Remaining", "0"), ("X-Ratelimit-Reset", "1700000000")], "{\"message\":\"API rate limit exceeded\"}");
    assert_eq!(classify(&primary), Some(ForgeError::RateLimited { reset_at: Some(1_700_000_000), retry_after_secs: None, secondary: false }));
    let secondary = api_reply(403, &[("Retry-After", "60")], "{\"message\":\"You have exceeded a secondary rate limit.\"}");
    assert_eq!(classify(&secondary), Some(ForgeError::RateLimited { reset_at: None, retry_after_secs: Some(60), secondary: true }));
    let too_many = api_reply(429, &[], "{}");
    assert!(matches!(classify(&too_many), Some(ForgeError::RateLimited { .. })));
    let scope = api_reply(403, &[("X-Accepted-Oauth-Scopes", "repo"), ("X-Ratelimit-Remaining", "4000")], "{\"message\":\"Resource not accessible by personal access token\"}");
    assert_eq!(classify(&scope), Some(ForgeError::Forbidden { needed: Some(String::from("repo")) }));
    assert_eq!(classify(&api_reply(403, &[], "{}")), Some(ForgeError::Forbidden { needed: None }));
}

#[test]
fn an_sso_header_is_read_in_both_forms() {
    let required = api_reply(403, &[("X-GitHub-SSO", "required; url=https://github.com/orgs/acme/sso?authorization_request=abc")], "{}");
    assert_eq!(
        classify(&required),
        Some(ForgeError::SsoRequired { url: Some(String::from("https://github.com/orgs/acme/sso?authorization_request=abc")), organisations: Vec::new() })
    );
    let partial = api_reply(200, &[], "[]");
    assert_eq!(classify(&partial), None);
    let partial_403 = api_reply(403, &[("X-GitHub-SSO", "partial-results; organizations=111,222")], "{}");
    assert_eq!(
        classify(&partial_403),
        Some(ForgeError::SsoRequired { url: None, organisations: vec![String::from("111"), String::from("222")] })
    );
}

#[test]
fn a_host_message_is_capped() {
    let long = format!("{{\"message\":\"{}\"}}", "m".repeat(5000));
    assert!(message_of(long.as_bytes()).len() <= MAX_MESSAGE_LEN);
    assert_eq!(message_of(b"not json"), "");
    assert_eq!(message_of(b"{\"error\":\"invalid_grant\"}"), "invalid_grant");
}

#[test]
fn a_session_updates_the_rate_and_turns_a_failure_into_an_error() {
    let api = ScriptedApi::new(TransportKind::Http);
    api.push(Ok(api_reply(200, &[("X-Ratelimit-Remaining", "4999")], "{}")));
    api.push(Ok(api_reply(401, &[("X-Ratelimit-Remaining", "4998")], "{}")));
    let mut s = session(api);
    assert!(s.send(&ApiRequest::get("user")).is_ok());
    assert_eq!(s.rate().remaining, Some(4999));
    assert_eq!(s.send(&ApiRequest::get("user")), Err(ForgeError::Unauthorized));
    assert_eq!(s.rate().remaining, Some(4998));
}

#[test]
fn an_oversized_answer_is_a_limit_not_a_crash() {
    let api = ScriptedApi::new(TransportKind::Http);
    api.push(Ok(ApiReply { status: 200, headers: Vec::new(), body: vec![b' '; MAX_REPLY_BYTES + 1] }));
    let mut s = session(api);
    assert!(matches!(s.send(&ApiRequest::get("x")), Err(ForgeError::Limit(_))));
}

#[test]
fn an_etag_is_sent_back_and_a_304_gives_the_cached_answer() {
    let api = ScriptedApi::new(TransportKind::Http);
    api.push(Ok(api_reply(200, &[("ETag", "W/\"v1\"")], "[1,2]")));
    api.push(Ok(api_reply(304, &[("ETag", "W/\"v1\"")], "")));
    let shared = std::sync::Arc::new(api);
    // The session owns its transport; keep a handle to read the requests afterwards.
    struct Shared(std::sync::Arc<ScriptedApi>);
    impl ApiTransport for Shared {
        fn kind(&self) -> TransportKind {
            self.0.kind()
        }
        fn send(&self, r: &ApiRequest) -> Result<ApiReply, ForgeError> {
            self.0.send(r)
        }
    }
    let mut s = Session::new(Box::new(Shared(shared.clone())), ApiRoot::github_com());
    let first = s.get(&ApiRequest::get("repos/a/b/issues")).expect("first");
    assert_eq!(first.body, b"[1,2]".to_vec());
    let second = s.get(&ApiRequest::get("repos/a/b/issues")).expect("second");
    assert_eq!(second.status, 200, "the cached answer, not the 304");
    assert_eq!(second.body, b"[1,2]".to_vec());
    let requests = shared.requests();
    assert!(requests[0].headers.is_empty());
    assert_eq!(requests[1].headers, vec![(String::from("If-None-Match"), String::from("W/\"v1\""))]);
}

#[test]
fn a_304_for_a_path_never_cached_is_an_error() {
    let api = ScriptedApi::new(TransportKind::Http);
    api.push(Ok(api_reply(304, &[], "")));
    let mut s = session(api);
    assert!(matches!(s.get(&ApiRequest::get("x")), Err(ForgeError::Parse(_))));
}

#[test]
fn pages_are_followed_through_link_headers() {
    let api = ScriptedApi::new(TransportKind::Http);
    api.push(Ok(api_reply(200, &[("Link", "<https://api.github.com/repositories/1/issues?page=2>; rel=\"next\"")], "[1,2]")));
    api.push(Ok(api_reply(200, &[("Link", "<https://api.github.com/repositories/1/issues?page=3>; rel=\"next\"")], "[3]")));
    api.push(Ok(api_reply(200, &[], "[4,5]")));
    let mut s = session(api);
    let pages = s.get_pages(&ApiRequest::get("repos/a/b/issues")).expect("pages");
    assert_eq!(pages.items.len(), 5);
    assert!(!pages.capped);
}

#[test]
fn a_link_to_another_host_is_never_followed() {
    let api = ScriptedApi::new(TransportKind::Http);
    api.push(Ok(api_reply(200, &[("Link", "<https://evil.example/steal?page=2>; rel=\"next\"")], "[1]")));
    let mut s = session(api);
    assert!(matches!(s.get_pages(&ApiRequest::get("x")), Err(ForgeError::Parse(_))));
}

#[test]
fn a_page_that_is_no_array_is_an_error() {
    let api = ScriptedApi::new(TransportKind::Http);
    api.push(Ok(api_reply(200, &[], "{\"a\":1}")));
    let mut s = session(api);
    assert!(matches!(s.get_pages(&ApiRequest::get("x")), Err(ForgeError::Parse(_))));
}

#[test]
fn a_list_past_the_page_cap_stops_with_a_note() {
    let api = ScriptedApi::new(TransportKind::Http);
    for _ in 0..(MAX_PAGES + 5) {
        api.push(Ok(api_reply(200, &[("Link", "<https://api.github.com/x?page=2>; rel=\"next\"")], "[1]")));
    }
    let mut s = session(api);
    let pages = s.get_pages(&ApiRequest::get("x")).expect("pages");
    assert!(pages.capped);
    assert_eq!(pages.items.len(), MAX_PAGES);
    assert!(!s.notes().is_empty());
}

#[test]
fn json_reads_a_body_as_a_type_or_says_why_not() {
    let ok: Result<Vec<u32>, _> = json(&api_reply(200, &[], "[1,2,3]"));
    assert_eq!(ok, Ok(vec![1, 2, 3]));
    let bad: Result<Vec<u32>, _> = json(&api_reply(200, &[], "{"));
    assert!(matches!(bad, Err(ForgeError::Parse(_))));
}

#[test]
fn the_cached_answers_have_a_bound_in_bytes() {
    let api = std::sync::Arc::new(crate::testkit::ScriptedApi::new(crate::transport::TransportKind::Http));
    struct Shared(std::sync::Arc<crate::testkit::ScriptedApi>);
    impl ApiTransport for Shared {
        fn kind(&self) -> crate::transport::TransportKind {
            self.0.kind()
        }
        fn send(&self, request: &ApiRequest) -> Result<ApiReply, ForgeError> {
            self.0.send(request)
        }
    }
    let mut session = Session::new(Box::new(Shared(std::sync::Arc::clone(&api))), ApiRoot::github_com());
    let page = "x".repeat(MAX_CACHED_ANSWER);
    for n in 0..40 {
        api.push(Ok(crate::testkit::api_reply(200, &[("ETag", "\"1\"")], &page)));
        session.get(&ApiRequest::get(&format!("p{n}")).listing()).expect("page");
        let held: usize = session.cache.values().map(|c| c.reply.body.len()).sum();
        assert!(held <= MAX_CACHE_BYTES && held == session.cached_bytes, "{held}");
    }
    api.push(Ok(crate::testkit::api_reply(200, &[("ETag", "\"1\"")], &format!("{page}x"))));
    session.get(&ApiRequest::get("big").listing()).expect("page");
    assert!(!session.cache.keys().any(|k| k.starts_with("big")), "a very long answer is not kept");
}
