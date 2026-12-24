//! The web side of the delete call: the list of failures with its words, the guards of an id and of
//! a reverse name, the rule for which address may be called, and what a lost answer is.

use azul_storage::transport::{ExpectedBody, HttpReply, Method};

use super::api::*;
use crate::{
    limits::Limits,
    stalwart_plan::Secret,
    vm::{
        model::ProviderId,
        stub_net_test::{empty, header_of, lost, Stub},
    },
};

const TOKEN: &str = "TOKEN-0123456789";

fn api(stub: &Stub, endpoint: Endpoint) -> Api<'_> {
    Api::new(ProviderId::Hetzner, stub, Secret::new(TOKEN), endpoint, Limits::default())
}

#[test]
fn every_failure_is_one_kind_by_its_status_and_its_words() {
    use ErrorKind::*;
    for (status, code, message, kind) in [
        (401, "unauthorized", "no", InvalidToken),
        (403, "forbidden", "insufficient permissions", NoPermission),
        (403, "resource_limit_exceeded", "server limit reached", QuotaExceeded),
        (412, "resource_unavailable", "server type is unavailable", Unavailable),
        (409, "uniqueness_error", "name is already used", Duplicate),
        (422, "invalid_input", "bad field", Invalid),
        (404, "not_found", "no", NotFound),
        (429, "rate_limit_exceeded", "", RateLimited),
        (400, "", "Too many requests", RateLimited),
        // a failure on the provider's side is never a refusal, whatever its words say
        (503, "unavailable", "", ServerSide),
        (502, "bad_gateway", "capacity exceeded", ServerSide),
        (500, "", "oops", ServerSide),
        (402, "", "", NeedsAccountStep),
        (400, "", "A valid payment method is required", NeedsAccountStep),
        (422, "", "creating this droplet will exceed your droplet limit", QuotaExceeded),
        (400, "", "Account Limit reached. Please open a support ticket.", QuotaExceeded),
        (422, "", "SSH Key is already in use on your account", Duplicate),
        (302, "", "", Other),
    ] {
        assert_eq!(ApiError::classify(status, code, message, None).kind, kind, "{status} {code} {message}");
    }
}

#[test]
fn a_failure_has_a_cut_code_a_cut_message_and_a_wait_of_at_most_an_hour() {
    let long = "x".repeat(500);
    let error = ApiError::classify(429, &format!("code {long}"), &long, Some(999_999));
    assert!(error.code.len() <= 48 && !error.code.contains(' '));
    assert!(error.message.chars().count() <= 160);
    assert_eq!(error.retry_after, Some(MAX_RETRY_AFTER));
    let hexy = ApiError::classify(400, "", &format!("key {}", "ab".repeat(40)), None);
    assert!(!hexy.message.contains("abab"), "a long run of hex digits is blanked: {}", hexy.message);
}

#[test]
fn the_words_of_a_failure_name_the_provider_and_always_have_a_wait() {
    let words = ApiError::classify(401, "unauthorized", "no", None).words(ProviderId::Linode);
    assert_eq!(words.key, "azworkspace-vm-err-token");
    assert_eq!(words.get("provider"), Some("Linode (Akamai)"));
    assert_eq!(words.get("seconds"), Some("30"));
    let waiting = ApiError::classify(429, "", "", Some(8)).words(ProviderId::Vultr);
    assert_eq!((waiting.key.as_str(), waiting.get("seconds")), ("azworkspace-vm-err-rate", Some("8")));
}

#[test]
fn the_retry_wait_is_read_from_retry_after_and_not_from_a_reset_time() {
    let with = |headers: &[(&str, &str)]| HttpReply { status: 429, headers: headers.iter().map(|(k, v)| ((*k).to_string(), (*v).to_string())).collect(), body: Vec::new() };
    assert_eq!(retry_after(&with(&[("Retry-After", " 7 ")])), Some(7));
    assert_eq!(retry_after(&with(&[("retry-after", "7")])), Some(7));
    assert_eq!(retry_after(&with(&[("RateLimit-Reset", "1796000000")])), None, "a reset time is a point in time, not a wait");
    assert_eq!(retry_after(&with(&[("Retry-After", "Wed, 21 Oct 2026 07:28:00 GMT")])), None);
}

#[test]
fn a_path_id_cannot_bend_a_path() {
    for good in ["42", "abc-DEF_1.2", "cb676a46-66fd-4dfb-b839-443f2e6c0b60"] {
        assert_eq!(path_id(good).unwrap(), good);
    }
    let long = "9".repeat(65);
    for bad in ["", ".", "..", "../a", ".hidden", "a/b", "a b", "a?b", "a#b", "a%2fb", "a\\b", "\u{e4}", long.as_str()] {
        assert_eq!(path_id(bad).unwrap_err().key, "azworkspace-vm-id-bad", "{bad:?}");
    }
}

#[test]
fn a_reverse_name_is_lower_case_labels_and_has_at_least_two() {
    assert_eq!(reverse_name(" Mail.Example.ORG. ").unwrap(), "mail.example.org");
    let label63 = "a".repeat(63);
    assert!(reverse_name(&format!("{label63}.example.org")).is_ok());
    let label64 = format!("{}.example.org", "a".repeat(64));
    let too_long = format!("{}.org", "a.".repeat(130));
    for bad in ["", "localhost", "mail example.org", "mail_x.example.org", "-a.example.org", "a-.example.org", "a..example.org", ".example.org", "m\u{fc}nchen.example.org", label64.as_str(), too_long.as_str()] {
        assert_eq!(reverse_name(bad).unwrap_err().key, "azworkspace-vm-rdns-name-bad", "{bad:?}");
    }
}

#[test]
fn the_real_service_is_https_only_and_a_local_stack_may_use_the_loopback_alone() {
    let real = Endpoint::production("https://api.example.org/v1/");
    assert_eq!(real.base, "https://api.example.org/v1");
    assert!(real.allows("https://api.example.org/v1/x"));
    for url in ["http://api.example.org/v1/x", "http://127.0.0.1:9/v1", "ftp://x", "file:///etc/passwd", "//api.example.org", ""] {
        assert!(!real.allows(url), "{url}");
    }
    let local = Endpoint::local("http://127.0.0.1:9000/v1");
    assert!(local.allows("http://127.0.0.1:9000/v1/x") && local.allows("http://localhost:9000/x") && local.allows("http://[::1]:9000/x"));
    assert!(!local.allows("http://example.org/x") && !local.allows("http://127.0.0.1.example.org/x") && !local.allows("http://10.0.0.1/x"));
}

#[test]
fn a_delete_has_the_token_in_its_header_only_and_a_cap_on_the_answer() {
    let stub = Stub::new(|_| empty(204));
    assert_eq!(api(&stub, Endpoint::production("https://api.example.org/v1")).delete("/x/1").unwrap().status, 204);
    let call = stub.calls().remove(0);
    assert_eq!((call.method, call.url.as_str()), (Method::Delete, "https://api.example.org/v1/x/1"));
    assert_eq!(header_of(&call, "authorization"), Some("Bearer TOKEN-0123456789"));
    assert!(!call.url.contains(TOKEN) && call.body.is_empty());
    assert_eq!(call.limits.answer, ExpectedBody::Json { max: Limits::default().web_answer_bytes as u64 });
}

#[test]
fn an_address_that_is_not_allowed_is_not_sent() {
    let stub = Stub::new(|_| empty(200));
    let refused = api(&stub, Endpoint::production("http://api.example.org")).delete("/x").unwrap_err();
    assert!(matches!(refused, Lost::NotSent(_)));
    assert_eq!(refused.words().key, "azworkspace-vm-url-refused");
    assert!(stub.calls().is_empty());
}

#[test]
fn a_transport_with_no_answer_is_a_call_that_may_have_been_handled() {
    let stub = Stub::new(|_| lost());
    let gone = api(&stub, Endpoint::production("https://api.example.org")).delete("/x").unwrap_err();
    assert!(matches!(gone, Lost::NoAnswer(_)));
    assert_eq!(gone.words().key, "azworkspace-vm-unreachable");
}

#[test]
fn a_token_that_comes_back_in_a_failure_is_blanked() {
    let stub = Stub::new(|_| empty(400));
    let words = api(&stub, Endpoint::production("https://api.example.org")).failure_words(ApiError::classify(400, "", "bad TOKEN-0123456789 here", None));
    assert!(!format!("{words:?}").contains(TOKEN), "{words:?}");
}
