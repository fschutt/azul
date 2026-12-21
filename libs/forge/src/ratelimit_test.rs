//! Tests of the limits: when a call is not sent, and how long a run waits.

use std::sync::atomic::{AtomicI64, Ordering};

use super::*;
use crate::testkit::{api_reply, ScriptedApi};

const NOW: i64 = 1_790_000_000_000;

fn world(keep_free: u64) -> (Arc<AtomicI64>, Arc<Limiter>) {
    let now = Arc::new(AtomicI64::new(NOW));
    let clock = Arc::clone(&now);
    (now, Arc::new(Limiter::new(Arc::new(move || clock.load(Ordering::SeqCst)), keep_free)))
}

struct Shared(Arc<ScriptedApi>);
impl ApiTransport for Shared {
    fn kind(&self) -> TransportKind {
        self.0.kind()
    }
    fn send(&self, request: &ApiRequest) -> Result<ApiReply, ForgeError> {
        self.0.send(request)
    }
}

fn gate(limiter: &Arc<Limiter>) -> (Arc<ScriptedApi>, Gate) {
    let api = Arc::new(ScriptedApi::new(TransportKind::Http));
    let gate = Gate::new(Box::new(Shared(Arc::clone(&api))), Arc::clone(limiter), "api.github.com");
    (api, gate)
}

fn left(n: u64) -> ApiReply {
    let reset = (NOW / 1000 + 600).to_string();
    api_reply(
        200,
        &[("X-RateLimit-Limit", "5000"), ("X-RateLimit-Remaining", &n.to_string()), ("X-RateLimit-Reset", &reset)],
        "[]",
    )
}

#[test]
fn a_used_up_window_sends_nothing_until_it_opens_again() {
    let (now, limiter) = world(0);
    let (api, gate) = gate(&limiter);
    api.push(Ok(left(0)));
    gate.send(&ApiRequest::get("repos/a/b")).expect("the last one");
    let refused = gate.send(&ApiRequest::get("repos/a/b")).expect_err("not sent");
    assert_eq!(
        refused,
        ForgeError::RateLimited { reset_at: Some(NOW / 1000 + 600), retry_after_secs: None, secondary: false }
    );
    assert_eq!(api.requests().len(), 1, "the host was not asked");
    // Search has a window of its own, and what a person does is always tried.
    api.push(Ok(left(9)));
    gate.send(&ApiRequest::get("search/issues?q=x")).expect("another window");
    api.push(Ok(left(0)));
    let mut post = ApiRequest::get("repos/a/b/issues");
    post.method = ApiMethod::Post;
    gate.send(&post).expect("a write");
    now.store(NOW + 601_000, Ordering::SeqCst);
    api.push(Ok(left(4999)));
    gate.send(&ApiRequest::get("repos/a/b")).expect("open again");
}

#[test]
fn a_run_leaves_requests_for_the_persons_other_programs() {
    let (_, limiter) = world(500);
    let (api, gate) = gate(&limiter);
    api.push(Ok(left(501)));
    api.push(Ok(left(500)));
    gate.send(&ApiRequest::get("a")).expect("sent");
    gate.send(&ApiRequest::get("a")).expect("sent");
    assert!(gate.send(&ApiRequest::get("a")).is_err());
    // A small window is not kept shut: at most half of it stays free.
    let (_, limiter) = world(500);
    let (api, gate) = super::ratelimit_test::gate(&limiter);
    api.push(Ok(api_reply(
        200,
        &[("X-RateLimit-Limit", "60"), ("X-RateLimit-Remaining", "31"), ("X-RateLimit-Reset", "9999999999")],
        "[]",
    )));
    api.push(Ok(left(1000)));
    gate.send(&ApiRequest::get("a")).expect("sent");
    gate.send(&ApiRequest::get("a")).expect("sent");
}

#[test]
fn a_secondary_limit_closes_the_door_for_the_time_the_host_named() {
    let (now, limiter) = world(0);
    let (api, gate) = gate(&limiter);
    api.push(Ok(api_reply(403, &[("Retry-After", "90")], "{\"message\":\"You have exceeded a secondary rate limit\"}")));
    assert_eq!(gate.send(&ApiRequest::get("a")).expect("an answer").status, 403);
    assert!(matches!(
        gate.send(&ApiRequest::get("b")),
        Err(ForgeError::RateLimited { secondary: true, retry_after_secs: Some(s), .. }) if s >= 90
    ));
    now.store(NOW + 91_000, Ordering::SeqCst);
    api.push(Ok(left(10)));
    gate.send(&ApiRequest::get("b")).expect("open again");
}

fn limited(reset_at: Option<i64>, retry_after_secs: Option<u64>, secondary: bool) -> ForgeError {
    ForgeError::RateLimited { reset_at, retry_after_secs, secondary }
}

fn until(next: Next) -> i64 {
    match next {
        Next::Wait { until_ms, .. } => (until_ms - NOW) / 1000,
        Next::Stop => -1,
    }
}

#[test]
fn a_wait_follows_the_reset_the_named_time_or_doubles_from_a_minute() {
    let reset = NOW / 1000 + 1200;
    assert_eq!(until(Backoff::default().after(&limited(Some(reset), None, false), NOW)), 1201);
    assert_eq!(until(Backoff::default().after(&limited(Some(reset), Some(30), true), NOW)), 30);
    // A reset that is over by our clock still waits a little.
    assert_eq!(until(Backoff::default().after(&limited(Some(NOW / 1000 - 50), None, false), NOW)), 5);
    let mut b = Backoff::default();
    let waits: Vec<i64> = (0..7).map(|_| until(b.after(&limited(None, None, true), NOW))).collect();
    assert_eq!(waits, [60, 120, 240, 480, 960, 1920, 1920]);
    b.worked();
    assert_eq!(until(b.after(&limited(None, None, true), NOW)), 60);
    // More than two hours is no wait for a run.
    assert_eq!(Backoff::default().after(&limited(Some(NOW / 1000 + 9000), None, false), NOW), Next::Stop);
}

#[test]
fn a_broken_line_is_tried_five_times_and_a_refusal_never() {
    let mut b = Backoff::default();
    let line = ForgeError::Transport(String::from("reset"));
    let waits: Vec<i64> = (0..6).map(|_| until(b.after(&line, NOW))).collect();
    assert_eq!(waits, [4, 8, 16, 32, 64, -1]);
    for e in [ForgeError::NotFound, ForgeError::Unauthorized, ForgeError::Cancelled, ForgeError::Forbidden { needed: None }] {
        assert_eq!(Backoff::default().after(&e, NOW), Next::Stop);
    }
    let mut b = Backoff::default();
    let ends = (0..100).position(|_| b.after(&limited(None, Some(1), false), NOW) == Next::Stop);
    assert_eq!(ends, Some(MAX_LIMITS_IN_A_ROW as usize), "a host that always says no ends the run");
}
