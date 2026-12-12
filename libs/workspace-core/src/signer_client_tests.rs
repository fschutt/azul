//! The client of the signing service against a stand-in transport: the request it sends, what it
//! makes of each answer, and the caps on what it reads. The real service answering this client is
//! in `azlin-workspace-testbeds`.

use std::sync::{Arc, Mutex};

use azul_storage::transport::{HttpCall, HttpReply, Method, Transport};
use serde_json::{json, Value};

use crate::{
    domain_connect::UrlSigner,
    signer_client::{error_words, read_answer, HttpSigner, SIGNER_URL},
};

type Answer = Box<dyn Fn(&HttpCall) -> Result<HttpReply, String> + Send + Sync>;

struct Stub {
    calls: Mutex<Vec<HttpCall>>,
    answer: Answer,
}

impl Stub {
    fn new(answer: impl Fn(&HttpCall) -> Result<HttpReply, String> + Send + Sync + 'static) -> Arc<Stub> {
        Arc::new(Stub { calls: Mutex::new(Vec::new()), answer: Box::new(answer) })
    }

    fn calls(&self) -> Vec<HttpCall> {
        self.calls.lock().unwrap().clone()
    }
}

impl Transport for Stub {
    fn send(&self, call: &HttpCall) -> Result<HttpReply, String> {
        self.calls.lock().unwrap().push(call.clone());
        (self.answer)(call)
    }
}

fn reply(status: u16, body: &Value) -> Result<HttpReply, String> {
    Ok(HttpReply { status, headers: Vec::new(), body: body.to_string().into_bytes() })
}

fn good() -> Value {
    json!({ "format": 1, "signatures": [{ "algorithm": "rsa-sha256", "key": "_dcpubkeyv1", "sig": "c2ln+/=" }] })
}

const QUERY: &str = "domain=example.org&ip=203.0.113.7&redirect_uri=https%3A%2F%2Fworkspace.azlin.io%2Fdomainconnect%2Fdone";

#[test]
fn the_request_is_a_json_post_of_the_exact_query_and_the_answer_becomes_signatures() {
    let stub = Stub::new(|_| reply(200, &good()));
    let signer = HttpSigner::production(stub.clone());
    let signed = signer.sign(QUERY).unwrap();
    assert_eq!(signed.len(), 1);
    assert_eq!((signed[0].algorithm.as_str(), signed[0].key.as_str(), signed[0].signature.as_str()), ("rsa-sha256", "_dcpubkeyv1", "c2ln+/="));
    let calls = stub.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].method, Method::Post);
    assert_eq!(calls[0].url, SIGNER_URL);
    assert_eq!(calls[0].content_type, "application/json");
    let body: Value = serde_json::from_slice(&calls[0].body).unwrap();
    assert_eq!(body, json!({ "format": 1, "query": QUERY }));
}

#[test]
fn a_second_key_of_the_service_comes_through_in_order() {
    let answer = json!({ "format": 1, "signatures": [
        { "algorithm": "rsa-sha256", "key": "_dcpubkeyv2", "sig": "YQ==" },
        { "algorithm": "rsa-sha256", "key": "_dcpubkeyv1", "sig": "Yg==" },
    ] });
    let stub = Stub::new(move |_| reply(200, &answer));
    let signed = HttpSigner::production(stub).sign(QUERY).unwrap();
    assert_eq!(signed.iter().map(|s| s.key.as_str()).collect::<Vec<_>>(), ["_dcpubkeyv2", "_dcpubkeyv1"]);
}

#[test]
fn the_production_client_calls_https_only_and_a_local_client_may_call_the_loopback() {
    let stub = Stub::new(|_| reply(200, &good()));
    // the production client has a fixed https address; there is no way to build one with http
    assert!(SIGNER_URL.starts_with("https://"));
    let local = HttpSigner::local(stub.clone(), "http://127.0.0.1:8787/domainconnect/sign");
    assert!(local.sign(QUERY).is_ok());
    let elsewhere = HttpSigner::local(stub.clone(), "http://signer.example.org/domainconnect/sign");
    assert_eq!(elsewhere.sign(QUERY).unwrap_err().key, "azworkspace-dc-signer-url-refused");
    let plain_file = HttpSigner::local(stub.clone(), "file:///etc/passwd");
    assert_eq!(plain_file.sign(QUERY).unwrap_err().key, "azworkspace-dc-signer-url-refused");
    assert_eq!(stub.calls().len(), 1, "the refused addresses were never called");
}

#[test]
fn a_refusal_a_wait_and_a_failure_each_have_their_words() {
    let refused = Stub::new(|_| reply(400, &json!({ "error": "refused", "reason": "redirect-uri", "parameter": null })));
    let words = HttpSigner::production(refused).sign(QUERY).unwrap_err();
    assert_eq!(words.key, "azworkspace-dc-signer-refused");
    assert_eq!(words.get("reason"), Some("redirect-uri"));

    let busy = Stub::new(|_| reply(429, &json!({ "error": "rate-limited", "retry_after": 17 })));
    let words = HttpSigner::production(busy).sign(QUERY).unwrap_err();
    assert_eq!((words.key.as_str(), words.get("seconds")), ("azworkspace-dc-signer-busy", Some("17")));

    let broken = Stub::new(|_| reply(500, &json!({ "error": "internal" })));
    let words = HttpSigner::production(broken).sign(QUERY).unwrap_err();
    assert_eq!((words.key.as_str(), words.get("status")), ("azworkspace-dc-signer-status", Some("500")));

    let down = Stub::new(|_| Err("dns failed: workspace.azlin.io".to_string()));
    assert_eq!(HttpSigner::production(down).sign(QUERY).unwrap_err().key, "azworkspace-dc-signer-unreachable");
}

#[test]
fn a_reason_that_is_not_a_plain_word_is_not_passed_on_and_a_wait_is_capped() {
    assert_eq!(error_words("refused", "<script>alert(1)</script>", None).get("reason"), Some("other"));
    assert_eq!(error_words("refused", &"x".repeat(41), None).get("reason"), Some("other"));
    assert_eq!(error_words("rate-limited", "", Some(86_400)).get("seconds"), Some("3600"));
    assert_eq!(error_words("rate-limited", "", None).get("seconds"), Some("60"));
    assert_eq!(error_words("anything else", "", None).key, "azworkspace-dc-signer-failed");
}

fn answer_of(body: &Value) -> Result<Vec<crate::domain_connect::Signed>, crate::words::Words> {
    read_answer(&HttpReply { status: 200, headers: Vec::new(), body: body.to_string().into_bytes() })
}

#[test]
fn an_answer_that_is_not_the_form_we_know_is_refused_and_never_cut() {
    let sig = |algorithm: &str, key: &str, sig: &str| json!({ "algorithm": algorithm, "key": key, "sig": sig });
    let unreadable = |body: Value| assert_eq!(answer_of(&body).unwrap_err().key, "azworkspace-dc-signer-unreadable", "{body}");
    unreadable(json!({ "format": 2, "signatures": [sig("rsa-sha256", "_k", "YQ==")] }));
    unreadable(json!({ "signatures": [sig("rsa-sha256", "_k", "YQ==")] }));
    unreadable(json!({ "format": 1 }));
    unreadable(json!({ "format": 1, "signatures": [] }));
    unreadable(json!({ "format": 1, "signatures": [sig("rsa-sha256", "_k", "YQ=="), sig("rsa-sha256", "_k", "YQ=="), sig("rsa-sha256", "_k", "YQ=="), sig("rsa-sha256", "_k", "YQ=="), sig("rsa-sha256", "_k", "YQ==")] }));
    unreadable(json!({ "format": 1, "signatures": [sig("rsa sha256", "_k", "YQ==")] }));
    unreadable(json!({ "format": 1, "signatures": [sig("rsa-sha256", "_k k", "YQ==")] }));
    unreadable(json!({ "format": 1, "signatures": [sig("rsa-sha256", "_k", "not base64!")] }));
    unreadable(json!({ "format": 1, "signatures": [sig("rsa-sha256", "_k", "")] }));
    unreadable(json!({ "format": 1, "signatures": [sig("rsa-sha256", "_k", &"A".repeat(1025))] }));
    unreadable(json!({ "format": 1, "signatures": [{ "algorithm": "rsa-sha256", "key": "_k" }] }));
    unreadable(json!({ "format": 1, "signatures": "rsa-sha256" }));
    let garbage = read_answer(&HttpReply { status: 200, headers: Vec::new(), body: b"<html>".to_vec() }).unwrap_err();
    assert_eq!(garbage.key, "azworkspace-dc-signer-unreadable");
    assert!(answer_of(&json!({ "format": 1, "signatures": [sig("rsa-sha256", "_k", &"A".repeat(1024))] })).is_ok(), "1024 characters is the cap itself");
}
