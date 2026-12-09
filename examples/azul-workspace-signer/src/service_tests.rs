//! The service: setup refusals, signatures a provider would verify with the key from DNS, the rate
//! limit, the counts, and every HTTP route.

use std::sync::Arc;

use serde_json::{json, Value};

use crate::{
    dnskey::{parse, records},
    http::{Handler, Request, Response},
    in_process::InProcessSigner,
    limiter::{Limiter, Wait, MAX_CLIENTS, WINDOW_SECS},
    policy::Refusal,
    rs256::{base64_decode, base64_encode, Algorithm, PrivateKey},
    rs256_tests::{VECTOR_SIGNATURE, VECTOR_SIGNED},
    service::{valid_key_name, KeyEntry, Mode, SetupError, SignError, SignerService, DEFAULT_KEY_NAME, MAX_REQUEST_BYTES},
    site,
    throwaway::{key_one, key_two, KEY_ONE},
};

fn entry(name: &str, private: PrivateKey) -> KeyEntry {
    KeyEntry { name: name.to_string(), algorithm: Algorithm::RsaSha256, private }
}

fn service(per_minute: u32) -> SignerService {
    SignerService::new(vec![entry(DEFAULT_KEY_NAME, key_one())], per_minute, Mode::Dev).unwrap()
}

fn two_keys() -> SignerService {
    SignerService::new(vec![entry("_dcpubkeyv2", key_two()), entry(DEFAULT_KEY_NAME, key_one())], 30, Mode::Dev).unwrap()
}

#[test]
fn a_service_needs_a_key_with_a_proper_name_and_a_production_service_refuses_a_published_key() {
    assert_eq!(SignerService::new(Vec::new(), 30, Mode::Dev).err(), Some(SetupError::NoKey));
    for bad in ["", "_dcpubkey", "dcpubkeyv1", "_dcpubkeyV1", "_dcpubkey v1", "_dcpubkey.v1", "_dcpubkeyv1._domainkey", &format!("_dcpubkey{}", "a".repeat(25))] {
        assert!(!valid_key_name(bad), "{bad:?}");
        assert!(matches!(SignerService::new(vec![entry(bad, key_one())], 30, Mode::Dev).err(), Some(SetupError::KeyName(_))), "{bad:?}");
    }
    for good in ["_dcpubkeyv1", "_dcpubkeyv2", "_dcpubkey2027", "_dcpubkeya"] {
        assert!(valid_key_name(good), "{good}");
    }
    assert_eq!(
        SignerService::new(vec![entry("_dcpubkeyv1", key_one()), entry("_dcpubkeyv1", key_two())], 30, Mode::Dev).err(),
        Some(SetupError::DuplicateKeyName("_dcpubkeyv1".to_string()))
    );
    assert_eq!(SignerService::new(vec![entry(DEFAULT_KEY_NAME, key_one())], 30, Mode::Production).err(), Some(SetupError::ThrowawayKey));
    assert_eq!(SignerService::new(vec![entry(DEFAULT_KEY_NAME, key_two())], 30, Mode::Production).err(), Some(SetupError::ThrowawayKey));
    let fresh = PrivateKey::generate_any(1024).unwrap();
    assert!(SignerService::new(vec![entry(DEFAULT_KEY_NAME, fresh)], 30, Mode::Production).is_ok(), "a key nobody published is fine");
    assert!(SetupError::ThrowawayKey.to_string().contains("throw-away"));
}

#[test]
fn the_vector_query_gets_exactly_the_signature_of_the_design_agent() {
    let signed = service(30).sign("c1", VECTOR_SIGNED, 1000).unwrap();
    assert_eq!(signed.len(), 1);
    assert_eq!((signed[0].key.as_str(), signed[0].algorithm, signed[0].sig.as_str()), (DEFAULT_KEY_NAME, Algorithm::RsaSha256, VECTOR_SIGNATURE));
}

#[test]
fn a_provider_verifies_the_signature_with_the_key_it_reads_from_our_dns_records() {
    let service = service(30);
    let dns = service.dns_records().unwrap();
    assert_eq!(dns.len(), 1);
    assert_eq!(dns[0].0, DEFAULT_KEY_NAME);
    let (public, algorithm) = parse(&dns[0].1).unwrap();
    assert_eq!(algorithm, Algorithm::RsaSha256);
    let signed = service.sign("c1", VECTOR_SIGNED, 1000).unwrap();
    assert!(public.verify(VECTOR_SIGNED.as_bytes(), &base64_decode(&signed[0].sig).unwrap()));
    assert!(!public.verify(format!("{VECTOR_SIGNED}&x=1").as_bytes(), &base64_decode(&signed[0].sig).unwrap()));
}

#[test]
fn a_second_key_gets_its_own_signature_in_the_same_answer_in_the_order_of_the_keys() {
    let service = two_keys();
    let signed = service.sign("c1", VECTOR_SIGNED, 1000).unwrap();
    assert_eq!(signed.iter().map(|s| s.key.as_str()).collect::<Vec<_>>(), ["_dcpubkeyv2", "_dcpubkeyv1"]);
    assert_ne!(signed[0].sig, signed[1].sig);
    assert!(key_two().public().verify(VECTOR_SIGNED.as_bytes(), &base64_decode(&signed[0].sig).unwrap()));
    assert!(key_one().public().verify(VECTOR_SIGNED.as_bytes(), &base64_decode(&signed[1].sig).unwrap()));
    assert_eq!(service.dns_records().unwrap().iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(), ["_dcpubkeyv2", "_dcpubkeyv1"]);
    assert_eq!(service.keys().iter().map(|(n, a, bits)| (*n, *a, *bits)).collect::<Vec<_>>(), [("_dcpubkeyv2", Algorithm::RsaSha256, 2048), ("_dcpubkeyv1", Algorithm::RsaSha256, 2048)]);
}

#[test]
fn a_query_that_is_not_ours_is_refused_before_anything_is_signed_and_is_counted_by_reason() {
    let service = service(30);
    let evil = VECTOR_SIGNED.replace("workspace.azlin.io", "evil.example");
    assert_eq!(service.sign("c1", &evil, 1000).unwrap_err(), SignError::Refused(Refusal { reason: "redirect-uri", parameter: None }));
    assert!(matches!(service.sign("c1", "domain=example.org", 1000), Err(SignError::Refused(_))));
    let counters = service.counters();
    assert_eq!(counters.signed, 0);
    assert_eq!(counters.refused.values().sum::<u64>(), 2);
}

#[test]
fn the_rate_limit_counts_per_client_and_per_minute() {
    let service = service(3);
    for _ in 0..3 {
        assert!(service.sign("1.2.3.4", VECTOR_SIGNED, 1000).is_ok());
    }
    assert_eq!(service.sign("1.2.3.4", VECTOR_SIGNED, 1010).unwrap_err(), SignError::RateLimited(50));
    assert!(service.sign("5.6.7.8", VECTOR_SIGNED, 1010).is_ok(), "another client has its own count");
    assert!(service.sign("1.2.3.4", VECTOR_SIGNED, 1060).is_ok(), "the next window");
    // a refused query counts too: a client that probes the allow-list is slowed down
    let probing = SignerService::new(vec![entry(DEFAULT_KEY_NAME, key_one())], 2, Mode::Dev).unwrap();
    for _ in 0..2 {
        assert!(matches!(probing.sign("9.9.9.9", "x=1", 1000), Err(SignError::Refused(_))));
    }
    assert_eq!(probing.sign("9.9.9.9", "x=1", 1000).unwrap_err(), SignError::RateLimited(60));
    assert_eq!(probing.counters().rate_limited, 1);
}

#[test]
fn the_limiter_is_a_fixed_window_with_a_floor_of_one_and_a_table_that_cannot_grow_without_end() {
    let limiter = Limiter::new(0);
    assert_eq!(limiter.allow("a", 100), Ok(()), "a limit of 0 means 1");
    assert_eq!(limiter.allow("a", 100), Err(Wait(WINDOW_SECS)));
    assert_eq!(limiter.allow("a", 100 + WINDOW_SECS), Ok(()));

    let full = Limiter::new(5);
    for n in 0..MAX_CLIENTS {
        assert_eq!(full.allow(&format!("client-{n}"), 1000), Ok(()));
    }
    assert_eq!(full.clients(), MAX_CLIENTS);
    assert_eq!(full.allow("one-more", 1000), Err(Wait(WINDOW_SECS)), "a new client is told to wait");
    assert_eq!(full.allow("client-7", 1000), Ok(()), "a client that is counted is not locked out by the others");
    assert_eq!(full.allow("one-more", 1000 + WINDOW_SECS), Ok(()), "old windows are dropped to make room");
    assert!(full.clients() <= MAX_CLIENTS);
}

#[test]
fn the_counts_hold_no_domain_name_no_address_and_no_signature() {
    let service = service(30);
    service.sign("1.2.3.4", VECTOR_SIGNED, 1000).unwrap();
    let counters = service.counters();
    assert_eq!((counters.signed, counters.by_service.get("mail-stalwart").copied()), (1, Some(1)));
    let shown = format!("{counters:?}");
    for secret in ["example.org", "203.0.113.7", "1.2.3.4", "azlin1", &VECTOR_SIGNATURE[..20]] {
        assert!(!shown.contains(secret), "{secret} in {shown}");
    }
}

fn post(body: &[u8], content_type: Option<&str>) -> Request {
    let mut headers = Vec::new();
    if let Some(t) = content_type {
        headers.push(("content-type".to_string(), t.to_string()));
    }
    Request { method: "POST".to_string(), path: "/domainconnect/sign".to_string(), query: String::new(), headers, body: body.to_vec(), client: "10.0.0.1".to_string() }
}

fn get(path: &str) -> Request {
    Request { method: "GET".to_string(), path: path.to_string(), query: String::new(), headers: Vec::new(), body: Vec::new(), client: "10.0.0.1".to_string() }
}

fn body_of(response: &Response) -> Value {
    serde_json::from_slice(&response.body).unwrap()
}

fn header<'a>(response: &'a Response, name: &str) -> Option<&'a str> {
    response.headers.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
}

fn sign_body(query: &str) -> Vec<u8> {
    json!({ "format": 1, "query": query }).to_string().into_bytes()
}

#[test]
fn the_sign_route_answers_the_format_the_app_reads() {
    let service = two_keys();
    let response = service.handle(&post(&sign_body(VECTOR_SIGNED), Some("application/json")), 1000);
    assert_eq!(response.status, 200);
    assert_eq!(header(&response, "content-type"), Some("application/json"));
    assert_eq!(header(&response, "cache-control"), Some("no-store"));
    let body = body_of(&response);
    assert_eq!(body["format"], 1);
    let list = body["signatures"].as_array().unwrap();
    assert_eq!(list.len(), 2);
    assert_eq!((list[1]["algorithm"].as_str(), list[1]["key"].as_str(), list[1]["sig"].as_str()), (Some("rsa-sha256"), Some("_dcpubkeyv1"), Some(VECTOR_SIGNATURE)));
    // the same answer is what the app's reader makes signatures of
    let reply = azul_storage::transport::HttpReply { status: 200, headers: Vec::new(), body: response.body.clone() };
    let read = azworkspace_core::signer_client::read_answer(&reply).unwrap();
    assert_eq!(read.len(), 2);
    assert_eq!(read[1].signature, VECTOR_SIGNATURE);
}

#[test]
fn a_content_type_with_a_charset_is_fine_and_another_type_is_not() {
    let service = service(30);
    assert_eq!(service.handle(&post(&sign_body(VECTOR_SIGNED), Some("Application/JSON; charset=utf-8")), 1000).status, 200);
    for wrong in [Some("text/plain"), Some("application/x-www-form-urlencoded"), None] {
        let response = service.handle(&post(&sign_body(VECTOR_SIGNED), wrong), 1000);
        assert_eq!((response.status, body_of(&response)["error"].as_str()), (415, Some("content-type")), "{wrong:?}");
    }
}

#[test]
fn a_request_that_is_not_the_form_is_a_400_and_a_big_one_is_a_413() {
    let service = service(30);
    let json = Some("application/json");
    for body in [&b""[..], b"not json", b"[]", b"{}", br#"{"format":1}"#, br#"{"query":"x"}"#, br#"{"format":1,"query":5}"#, br#"{"format":"1","query":"x"}"#] {
        let response = service.handle(&post(body, json), 1000);
        assert_eq!((response.status, body_of(&response)["error"].as_str()), (400, Some("request")), "{:?}", String::from_utf8_lossy(body));
    }
    let response = service.handle(&post(br#"{"format":2,"query":"x"}"#, json), 1000);
    assert_eq!((response.status, body_of(&response)["error"].as_str()), (400, Some("format")));
    assert_eq!(body_of(&response)["supported"], json!([1]));
    let big = vec![b' '; MAX_REQUEST_BYTES + 1];
    assert_eq!(service.handle(&post(&big, json), 1000).status, 413);
}

#[test]
fn a_refusal_is_a_400_with_the_reason_and_a_wait_is_a_429_with_retry_after() {
    let service = service(2);
    let json = Some("application/json");
    let bad = VECTOR_SIGNED.replace("ip=203.0.113.7", "ip=127.0.0.1");
    let response = service.handle(&post(&sign_body(&bad), json), 1000);
    assert_eq!(response.status, 400);
    assert_eq!(body_of(&response), json!({ "error": "refused", "reason": "value", "parameter": "ip" }));
    assert!(!String::from_utf8_lossy(&response.body).contains("127.0.0.1"), "the value is not sent back");
    service.handle(&post(&sign_body(&bad), json), 1000);
    let response = service.handle(&post(&sign_body(VECTOR_SIGNED), json), 1020);
    assert_eq!(response.status, 429);
    assert_eq!(header(&response, "retry-after"), Some("40"));
    assert_eq!(body_of(&response), json!({ "error": "rate-limited", "retry_after": 40 }));
}

#[test]
fn other_methods_and_paths_are_405_and_404_and_head_is_allowed_on_the_site() {
    let service = service(30);
    let response = service.handle(&get("/domainconnect/sign"), 1000);
    assert_eq!((response.status, header(&response, "allow")), (405, Some("POST")));
    let mut put = get("/domainconnect/sign");
    put.method = "PUT".to_string();
    assert_eq!(service.handle(&put, 1000).status, 405);
    let mut post_logo = get("/logo.svg");
    post_logo.method = "POST".to_string();
    let response = service.handle(&post_logo, 1000);
    assert_eq!((response.status, header(&response, "allow")), (405, Some("GET, HEAD")));
    for path in ["/nothing", "/domainconnect", "/domainconnect/done/", "/domainconnect/done.html", "/../etc/passwd", "/domainconnect/sign/x"] {
        assert_eq!(service.handle(&get(path), 1000).status, 404, "{path}");
    }
    let mut head = get("/logo.svg");
    head.method = "HEAD".to_string();
    assert_eq!(service.handle(&head, 1000).status, 200);
}

#[test]
fn the_return_page_the_logo_and_the_front_page_are_the_files_of_the_static_site_with_its_headers() {
    let service = service(30);
    for (path, content_type, cache) in [("/domainconnect/done", "text/html; charset=utf-8", "no-store"), ("/logo.svg", "image/svg+xml", "public, max-age=86400"), ("/", "text/html; charset=utf-8", "no-store")] {
        let response = service.handle(&get(path), 1000);
        assert_eq!(response.status, 200, "{path}");
        assert_eq!(header(&response, "content-type"), Some(content_type), "{path}");
        assert_eq!(header(&response, "cache-control"), Some(cache), "{path}");
        for (name, value) in &site::SECURITY_HEADERS {
            assert_eq!(header(&response, name), Some(*value), "{path} {name}");
        }
    }
    let done = String::from_utf8(service.handle(&get("/domainconnect/done"), 1000).body).unwrap();
    assert!(!done.contains("<script"), "the return page has no script");
    assert!(done.contains("Back to Azlin Workspace"));
    // the query of the provider's redirect (state=..., error=access_denied) changes nothing
    let mut with_query = get("/domainconnect/done");
    with_query.query = "state=abc&error=access_denied".to_string();
    assert_eq!(service.handle(&with_query, 1000).body, done.as_bytes());
    let logo = String::from_utf8(service.handle(&get("/logo.svg"), 1000).body).unwrap();
    assert!(logo.starts_with("<svg"));
    assert!(!logo.contains("<script"));
}

#[test]
fn the_security_headers_are_the_ones_of_the_static_hosts_headers_file() {
    let file = include_str!("../site/_headers");
    for (name, value) in &site::SECURITY_HEADERS {
        assert!(file.contains(&format!("{name}: {value}")), "{name}");
    }
}

#[test]
fn the_health_answer_has_names_and_counts_and_nothing_else() {
    let service = two_keys();
    service.sign("c", VECTOR_SIGNED, 1000).unwrap();
    let _ = service.sign("c", "x=1", 1000);
    let response = service.handle(&get("/healthz"), 1000);
    assert_eq!(response.status, 200);
    assert_eq!(
        body_of(&response),
        json!({ "ok": true, "signed": 1, "refused": 1, "rate_limited": 0, "keys": [
            { "name": "_dcpubkeyv2", "algorithm": "rsa-sha256", "bits": 2048 },
            { "name": "_dcpubkeyv1", "algorithm": "rsa-sha256", "bits": 2048 },
        ] })
    );
}

#[test]
fn the_signer_in_the_process_gives_the_apps_words_for_each_failure() {
    use azworkspace_core::domain_connect::UrlSigner;
    let signer = InProcessSigner::new(Arc::new(service(1)), "local");
    let signed = signer.sign(VECTOR_SIGNED).unwrap();
    assert_eq!((signed[0].algorithm.as_str(), signed[0].key.as_str(), signed[0].signature.as_str()), ("rsa-sha256", "_dcpubkeyv1", VECTOR_SIGNATURE));
    let busy = signer.sign(VECTOR_SIGNED).unwrap_err();
    assert_eq!(busy.key, "azworkspace-dc-signer-busy");
    let other = InProcessSigner::new(Arc::new(service(30)), "local");
    let refused = other.sign("domain=example.org").unwrap_err();
    assert_eq!((refused.key.as_str(), refused.get("reason")), ("azworkspace-dc-signer-refused", Some("redirect-uri")));
}

#[test]
fn the_key_text_of_the_throwaway_key_is_a_valid_key_that_the_service_can_sign_with() {
    let key = PrivateKey::from_text(KEY_ONE).unwrap();
    assert_eq!(base64_encode(&key.sign(b"x").unwrap()).len(), 344);
    assert_eq!(records(&key.public(), Algorithm::RsaSha256).unwrap().len(), 3);
}
