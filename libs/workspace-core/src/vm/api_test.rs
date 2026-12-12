//! The web side the four providers share: the list of failures with its words, the readers of
//! numbers and addresses, the guards of an id and of a reverse name, and the rule for which address
//! may be called.

use azul_storage::transport::{HttpReply, Method};
use serde_json::json;

use super::api::*;
use crate::{
    limits::Limits,
    stalwart_plan::Secret,
    vm::{model::ProviderId, stub_net_test::{empty, reply, Stub}},
};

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
fn only_a_failure_on_the_providers_side_may_have_made_the_server() {
    for (status, may) in [(500, true), (502, true), (503, true), (599, true), (400, false), (401, false), (403, false), (404, false), (409, false), (412, false), (422, false), (429, false)] {
        assert_eq!(ApiError::classify(status, "", "", None).may_have_worked(), may, "{status}");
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
fn amounts_are_read_exactly_and_cut_at_six_decimals() {
    for (text, expected) in [("5", "5.00"), ("5.49", "5.49"), ("5.4900000000", "5.49"), ("0.0075", "0.0075"), (" 12.5 ", "12.50"), ("0.0000009999", "0.00")] {
        assert_eq!(money_text(text).unwrap().to_string(), expected, "{text:?}");
    }
    for bad in ["", "-1", "1e3", "abc", "1,5", ".5", "99999999"] {
        assert!(money_text(bad).is_none(), "{bad:?}");
    }
    assert_eq!(money_json(&json!(6.0)).unwrap().to_string(), "6.00");
    assert_eq!(money_json(&json!("2.5")).unwrap().to_string(), "2.50");
    assert_eq!(money_json(&json!(5)).unwrap().to_string(), "5.00");
    assert!(money_json(&json!(null)).is_none() && money_json(&json!([1])).is_none());
}

#[test]
fn an_id_is_text_of_letters_digits_and_a_few_signs() {
    assert_eq!(id_text(&json!(42)).as_deref(), Some("42"));
    assert_eq!(id_text(&json!("cb676a46-66fd-4dfb-b839-443f2e6c0b60")).as_deref(), Some("cb676a46-66fd-4dfb-b839-443f2e6c0b60"));
    for bad in [json!(""), json!("a/b"), json!("a b"), json!("../x"), json!(".."), json!("a?b"), json!(null), json!(true), json!("x".repeat(65))] {
        assert!(id_text(&bad).is_none(), "{bad}");
    }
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
fn only_public_addresses_are_taken_as_the_address_of_a_server() {
    assert_eq!(public_v4("203.0.113.10").map(|a| a.to_string()), Some("203.0.113.10".to_string()));
    assert_eq!(public_v4("203.0.113.10/32").map(|a| a.to_string()), Some("203.0.113.10".to_string()));
    for bad in ["0.0.0.0", "10.0.0.5", "192.168.1.1", "127.0.0.1", "169.254.1.1", "100.64.0.1", "x", "", "1.2.3"] {
        assert!(public_v4(bad).is_none(), "{bad}");
    }
    assert_eq!(public_v6("2001:db8:1::1/64").map(|a| a.to_string()), Some("2001:db8:1::1".to_string()));
    assert!(public_v6("::").is_none() && public_v6("nonsense").is_none() && public_v6("").is_none());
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
fn two_key_lines_are_the_same_key_when_the_blob_is_the_same() {
    assert!(same_key("ssh-ed25519 AAAAx one", "ssh-ed25519 AAAAx another comment"));
    assert!(!same_key("ssh-ed25519 AAAAx one", "ssh-ed25519 AAAAy one"));
    assert!(!same_key("ssh-ed25519", "ssh-ed25519"));
    assert!(!same_key("", ""));
}

#[test]
fn text_from_a_provider_is_cut_and_has_no_control_characters() {
    assert_eq!(plain_text("ab\ncd\u{7}ef", 4), "abcd");
    assert_eq!(plain_text(&"x".repeat(100), 10).len(), 10);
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
fn a_404_is_nothing_and_any_other_failure_is_words() {
    let stub = Stub::new(|call| match call.url.rsplit('/').next().unwrap_or_default() {
        "none" => empty(404),
        "sick" => reply(500, &json!({ "message": "x" })),
        "blank" => empty(204),
        _ => reply(200, &json!({ "ok": true })),
    });
    let api = Api::new(ProviderId::Hetzner, &stub, Secret::new("TOKEN-0123456789"), Endpoint::production("https://api.example.org"), Limits::default());
    let failure: fn(&HttpReply) -> ApiError = |r| ApiError::classify(r.status, "", "", None);
    assert_eq!(api.call_opt(Method::Get, "/none", &[], None, failure).unwrap(), None);
    assert_eq!(api.call_opt(Method::Get, "/found", &[], None, failure).unwrap(), Some(json!({ "ok": true })));
    assert_eq!(api.call_opt(Method::Get, "/sick", &[], None, failure).unwrap_err().key, "azworkspace-vm-err-server");
    assert_eq!(api.call(Method::Get, "/blank", &[], None, failure).unwrap(), serde_json::Value::Null);
}

#[test]
fn a_query_is_percent_encoded_and_the_token_is_blanked_in_what_comes_back() {
    let stub = Stub::new(|_| reply(400, &json!({ "message": "bad TOKEN-0123456789 here" })));
    let api = Api::new(ProviderId::Vultr, &stub, Secret::new("TOKEN-0123456789"), Endpoint::production("https://api.example.org"), Limits::default());
    let failure: fn(&HttpReply) -> ApiError = |r| ApiError::classify(r.status, "", text_at(&serde_json::from_slice(&r.body).unwrap_or_default(), &[&["message"]]).unwrap_or_default(), None);
    let words = api.call(Method::Get, "/x", &[("label", "a b&c=d".to_string())], None, failure).unwrap_err();
    let url = stub.calls().remove(0).url;
    assert!(url.ends_with("/x?label=a+b%26c%3Dd"), "{url}");
    assert!(!words.get("message").unwrap_or_default().contains("TOKEN-0123456789"));
    assert!(!api.redact("a TOKEN-0123456789 b").contains("TOKEN-0123456789"));
}

#[test]
fn an_answer_is_cut_at_the_cap_of_the_limits_and_an_address_that_is_not_allowed_is_not_sent() {
    let stub = Stub::new(|_| empty(200));
    let api = Api::new(ProviderId::Hetzner, &stub, Secret::new("TOKEN-0123456789"), Endpoint::production("http://api.example.org"), Limits::default());
    let failure: fn(&HttpReply) -> ApiError = |r| ApiError::classify(r.status, "", "", None);
    let lost = api.send(Method::Get, "/x", &[], None, &[]).unwrap_err();
    assert!(matches!(lost, Lost::NotSent(_)));
    assert_eq!(lost.words().key, "azworkspace-vm-url-refused");
    assert!(api.call(Method::Get, "/x", &[], None, failure).is_err());
    assert!(stub.calls().is_empty());
    let local = Api::new(ProviderId::Hetzner, &stub, Secret::new("TOKEN-0123456789"), Endpoint::local("http://127.0.0.1:1"), Limits::default());
    local.send(Method::Get, "/x", &[], None, &[]).unwrap();
    let call = stub.calls().remove(0);
    assert_eq!(call.limits.answer, azul_storage::transport::ExpectedBody::Json { max: Limits::default().web_answer_bytes as u64 });
}

#[test]
fn a_transport_with_no_answer_is_a_call_that_may_have_been_handled() {
    let stub = Stub::new(|_| Err("reset".to_string()));
    let api = Api::new(ProviderId::Hetzner, &stub, Secret::new("TOKEN-0123456789"), Endpoint::production("https://api.example.org"), Limits::default());
    let lost = api.send(Method::Post, "/x", &[], None, &[]).unwrap_err();
    assert!(matches!(lost, Lost::NoAnswer(_)));
    assert_eq!(lost.words().key, "azworkspace-vm-unreachable");
}
