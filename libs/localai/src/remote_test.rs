use std::sync::Mutex;

use azul_storage::{HttpCall, HttpReply, Method, Transport};
use serde_json::Value;

use crate::{
    ask::{AiError, Classifier, Flow, GenLimits, Generator},
    remote::{
        build_request, classify_prompt, host_of, parse_answer, parse_chances, preset, status_error, Protocol, Remote, RemoteEngine, RemoteError,
        Secret, CUSTOM_ID, PRESETS, TEST_USER,
    },
};

const KEY: &str = "sk-test-0123456789abcdef";

fn remote(id: &str) -> Remote {
    Remote::from_preset(preset(id).unwrap())
}

fn secret() -> Secret {
    Secret::new(KEY.to_string())
}

/// One request the fake provider saw: the address, the headers, the body, the method.
type Seen = (String, Vec<(String, String)>, String, Method);

/// What the fake provider saw and what it answers.
struct Provider {
    status: u16,
    body: String,
    seen: Mutex<Vec<Seen>>,
}

impl Provider {
    fn new(status: u16, body: &str) -> Self {
        Self { status, body: body.to_string(), seen: Mutex::new(Vec::new()) }
    }

    fn last(&self) -> Seen {
        self.seen.lock().unwrap().last().cloned().expect("a request was sent")
    }

    fn count(&self) -> usize {
        self.seen.lock().unwrap().len()
    }
}

impl Transport for Provider {
    fn send(&self, call: &HttpCall) -> Result<HttpReply, String> {
        self.seen.lock().unwrap().push((call.url.clone(), call.headers.clone(), String::from_utf8_lossy(&call.body).to_string(), call.method));
        Ok(HttpReply { status: self.status, headers: Vec::new(), body: self.body.clone().into_bytes() })
    }
}

fn openai_answer(text: &str) -> String {
    serde_json::json!({ "choices": [{ "message": { "role": "assistant", "content": text } }] }).to_string()
}

fn never() -> bool {
    false
}

#[test]
fn the_presets_are_the_providers_of_the_page() {
    let ids: Vec<&str> = PRESETS.iter().map(|p| p.id).collect();
    assert_eq!(ids, ["openai", "openrouter", "mistral", "groq", "anthropic", "gemini", "ollama", "lmstudio"]);
    for p in PRESETS.iter() {
        assert!(p.base_url.starts_with(if p.local { "http://localhost" } else { "https://" }), "{}", p.id);
        assert_ne!(p.id, CUSTOM_ID);
    }
    assert!(preset("ollama").unwrap().local && !preset("openai").unwrap().local);
}

#[test]
fn an_openai_request_carries_the_key_in_the_bearer_header_only() {
    let r = build_request(&remote("openai"), Some(&secret()), "sys", "hi", 100).unwrap();
    assert_eq!(r.url, "https://api.openai.com/v1/chat/completions");
    assert_eq!(r.headers, vec![("Authorization".to_string(), format!("Bearer {KEY}"))]);
    assert!(!r.url.contains(KEY) && !r.body.contains(KEY));
    let body: Value = serde_json::from_str(&r.body).unwrap();
    assert_eq!(body["model"], "gpt-4o-mini");
    assert_eq!(body["messages"][0]["role"], "system");
    assert_eq!(body["messages"][1]["content"], "hi");
    assert_eq!(body["max_tokens"], 100);
    assert_eq!(body["temperature"], 0);
}

#[test]
fn an_anthropic_request_uses_the_messages_api_and_its_headers() {
    let r = build_request(&remote("anthropic"), Some(&secret()), "sys", "hi", 50).unwrap();
    assert_eq!(r.url, "https://api.anthropic.com/v1/messages");
    assert!(r.headers.contains(&("x-api-key".to_string(), KEY.to_string())));
    assert!(r.headers.contains(&("anthropic-version".to_string(), "2023-06-01".to_string())));
    let body: Value = serde_json::from_str(&r.body).unwrap();
    assert_eq!(body["system"], "sys");
    assert_eq!(body["messages"][0]["content"], "hi");
    assert_eq!(body["max_tokens"], 50);
}

#[test]
fn a_gemini_request_names_the_model_in_the_path_and_keeps_the_key_out_of_the_url() {
    let r = build_request(&remote("gemini"), Some(&secret()), "sys", "hi", 50).unwrap();
    assert_eq!(r.url, "https://generativelanguage.googleapis.com/v1beta/models/gemini-1.5-flash:generateContent");
    assert!(!r.url.contains(KEY), "a key in a URL ends up in logs");
    assert_eq!(r.headers, vec![("x-goog-api-key".to_string(), KEY.to_string())]);
    let body: Value = serde_json::from_str(&r.body).unwrap();
    assert_eq!(body["systemInstruction"]["parts"][0]["text"], "sys");
    assert_eq!(body["contents"][0]["parts"][0]["text"], "hi");
    assert_eq!(body["generationConfig"]["maxOutputTokens"], 50);
}

#[test]
fn a_local_server_needs_no_key_and_takes_plain_http_on_this_computer_only() {
    let r = build_request(&remote("ollama"), None, "s", "u", 10).unwrap();
    assert_eq!(r.url, "http://localhost:11434/v1/chat/completions");
    assert!(r.headers.is_empty(), "no key, no header");
    // A server somewhere else over plain http is refused, with or without a key.
    let lan = Remote::custom("http://192.168.1.5:1234/v1", "m");
    assert!(!lan.local);
    assert_eq!(build_request(&lan, Some(&secret()), "s", "u", 10), Err(RemoteError::InsecureUrl));
    let lan_no_key = Remote { local: true, ..lan };
    assert_eq!(build_request(&lan_no_key, None, "s", "u", 10), Err(RemoteError::InsecureUrl), "plain http to another computer is refused");
}

#[test]
fn a_provider_that_needs_a_key_has_none_and_a_bad_address_is_no_address() {
    assert_eq!(build_request(&remote("openai"), None, "s", "u", 10), Err(RemoteError::NoKey));
    assert_eq!(build_request(&remote("openai"), Some(&Secret::new("   ".to_string())), "s", "u", 10), Err(RemoteError::NoKey));
    let bad = Remote::custom("ftp://example.org", "m");
    assert_eq!(build_request(&bad, Some(&secret()), "s", "u", 10), Err(RemoteError::BadUrl));
    let none = Remote::custom("not a url", "m");
    assert_eq!(build_request(&none, Some(&secret()), "s", "u", 10), Err(RemoteError::BadUrl));
}

#[test]
fn the_host_of_an_address() {
    assert_eq!(host_of("https://API.Example.org:8443/v1?x=1").as_deref(), Some("api.example.org"));
    assert_eq!(host_of("http://[::1]:11434/v1").as_deref(), Some("::1"));
    assert_eq!(host_of("https://user:pw@host.example/p").as_deref(), Some("host.example"));
    assert_eq!(host_of("no-scheme.example"), None);
}

#[test]
fn the_key_is_in_no_debug_output() {
    let s = secret();
    assert_eq!(format!("{s:?}"), "Secret(..)");
    let r = build_request(&remote("openai"), Some(&s), "sys", "hi", 10).unwrap();
    assert!(!format!("{r:?}").contains(KEY));
    let t = Provider::new(200, "{}");
    let engine = RemoteEngine::new(&t, remote("openai"), Some(secret()));
    assert!(!format!("{engine:?}").contains(KEY));
}

#[test]
fn each_protocol_s_answer_is_read() {
    assert_eq!(parse_answer(Protocol::OpenAi, openai_answer("ok").as_bytes()).unwrap(), "ok");
    let anthropic = r#"{"content":[{"type":"text","text":"a"},{"type":"tool_use","name":"x"},{"type":"text","text":"b"}]}"#;
    assert_eq!(parse_answer(Protocol::Anthropic, anthropic.as_bytes()).unwrap(), "ab");
    let gemini = r#"{"candidates":[{"content":{"parts":[{"text":"x"},{"text":"y"}]}}]}"#;
    assert_eq!(parse_answer(Protocol::Gemini, gemini.as_bytes()).unwrap(), "xy");
    for bad in ["", "not json", "{}", r#"{"choices":[]}"#, r#"{"choices":[{"message":{"content":"  "}}]}"#] {
        assert_eq!(parse_answer(Protocol::OpenAi, bad.as_bytes()), Err(RemoteError::Format), "{bad:?}");
    }
    assert_eq!(parse_answer(Protocol::Anthropic, b"{}"), Err(RemoteError::Format));
    assert_eq!(parse_answer(Protocol::Gemini, b"{}"), Err(RemoteError::Format));
}

#[test]
fn a_status_is_a_sentence_and_the_body_is_never_in_it() {
    assert_eq!(status_error(401), RemoteError::Rejected);
    assert_eq!(status_error(403), RemoteError::Rejected);
    assert_eq!(status_error(429), RemoteError::Limit);
    assert_eq!(status_error(500), RemoteError::Status(500));
    let t = Provider::new(401, &format!("{{\"error\":\"Incorrect API key provided: {KEY}\"}}"));
    let engine = RemoteEngine::new(&t, remote("openai"), Some(secret()));
    let err = engine.chat("s", "u", 10, &never).unwrap_err();
    assert_eq!(err, RemoteError::Rejected);
    assert!(!format!("{err} {err:?}").contains(KEY));
    let ai: AiError = err.into();
    assert!(!format!("{ai:?}").contains(KEY));
}

#[test]
fn the_test_sends_one_tiny_request_with_no_text_of_the_person() {
    let t = Provider::new(200, &openai_answer("ok"));
    let engine = RemoteEngine::new(&t, remote("openai"), Some(secret()));
    engine.test().unwrap();
    assert_eq!(t.count(), 1);
    let (url, headers, body, method) = t.last();
    assert_eq!((url.as_str(), method), ("https://api.openai.com/v1/chat/completions", Method::Post));
    assert!(headers.iter().any(|(k, v)| k == "Authorization" && v.contains(KEY)));
    assert!(body.contains(TEST_USER));
    assert!(body.len() < 400, "a tiny fixed request");
}

#[test]
fn a_test_without_a_key_sends_nothing() {
    let t = Provider::new(200, &openai_answer("ok"));
    let engine = RemoteEngine::new(&t, remote("openai"), None);
    assert_eq!(engine.test(), Err(RemoteError::NoKey));
    assert_eq!(t.count(), 0);
}

#[test]
fn a_cancel_sends_nothing() {
    let t = Provider::new(200, &openai_answer("ok"));
    let mut engine = RemoteEngine::new(&t, remote("openai"), Some(secret()));
    assert_eq!(engine.chat("s", "u", 10, &|| true), Err(RemoteError::Cancelled));
    let asked = Classifier::ask(&mut engine, "mail", &["Is it an invoice?"], &|| true);
    assert_eq!(asked, Err(AiError::Cancelled));
    assert_eq!(t.count(), 0);
}

#[test]
fn the_classifier_asks_all_questions_in_one_request_and_reads_the_chances() {
    let t = Provider::new(200, &openai_answer("{\"answers\": [92, 3.5, null]}"));
    let mut engine = RemoteEngine::new(&t, remote("openai"), Some(secret()));
    let out = Classifier::ask(&mut engine, "Invoice 4711, 120 EUR due", &["Is it an invoice?", "Is it a newsletter?", "Is it personal?"], &never).unwrap();
    assert_eq!(t.count(), 1, "one request for the mail");
    let thousandths: Vec<Option<i32>> = out.iter().map(|c| c.map(|c| (c * 1000.0).round() as i32)).collect();
    assert_eq!(thousandths, vec![Some(920), Some(35), None]);
    let (_, _, body, _) = t.last();
    assert!(body.contains("Invoice 4711") && body.contains("1. Is it an invoice?") && body.contains("3. Is it personal?"));
    assert_eq!(Classifier::version(&engine), "remote:openai:gpt-4o-mini", "a cached verdict names the provider and the model");
}

#[test]
fn chances_that_are_missing_or_wild_are_none_or_held_in_range() {
    assert_eq!(parse_chances("no json here", 2), vec![None, None]);
    assert_eq!(parse_chances("Sure! {\"answers\": [150, -20]} done", 3), vec![Some(1.0), Some(0.0), None]);
    assert_eq!(parse_chances("{\"answers\": \"yes\"}", 1), vec![None]);
    assert_eq!(parse_chances("{\"answers\": [\"high\"]}", 1), vec![None]);
}

#[test]
fn the_prompt_holds_the_mail_between_marks_and_numbers_the_questions() {
    let p = classify_prompt("hello", &["a?", "b?"]);
    assert!(p.contains("<<<\nhello\n>>>") && p.contains("1. a?\n2. b?\n"));
}

#[test]
fn the_generator_writes_one_answer_and_the_caller_may_stop_it() {
    let t = Provider::new(200, &openai_answer("Notes: done."));
    let mut engine = RemoteEngine::new(&t, remote("openai"), Some(secret()));
    let limits = GenLimits { max_prompt_tokens: 4_000, max_new_tokens: 300 };
    let mut shown = String::new();
    let out = Generator::generate(&mut engine, "sys", "user text", &limits, &never, &mut |text| {
        shown = text.to_string();
        Flow::Continue
    })
    .unwrap();
    assert_eq!((out.text.as_str(), shown.as_str(), out.cut_short), ("Notes: done.", "Notes: done.", false));
    let stopped = Generator::generate(&mut engine, "sys", "user", &limits, &never, &mut |_| Flow::Stop).unwrap();
    assert!(stopped.cut_short);
    let (_, _, body, _) = t.last();
    assert!(body.contains("\"max_tokens\":300"));
}

#[test]
fn the_engine_counts_the_requests_that_left_the_device() {
    let t = Provider::new(200, &openai_answer("{\"answers\": [50]}"));
    let mut engine = RemoteEngine::new(&t, remote("openai"), Some(secret()));
    assert_eq!((engine.requests_sent(), engine.last_error()), (0, None));
    Classifier::ask(&mut engine, "mail one", &["Is it an invoice?"], &never).unwrap();
    Classifier::ask(&mut engine, "mail two", &["Is it an invoice?"], &never).unwrap();
    assert_eq!(engine.requests_sent(), 2);
    assert_eq!(t.count(), 2);
    assert_eq!(engine.last_error(), None);
}

#[test]
fn a_request_that_was_never_built_or_was_cancelled_is_not_counted() {
    let t = Provider::new(200, &openai_answer("ok"));
    let no_key = RemoteEngine::new(&t, remote("openai"), None);
    assert_eq!(no_key.test(), Err(RemoteError::NoKey));
    assert_eq!((no_key.requests_sent(), no_key.last_error()), (0, Some(RemoteError::NoKey)));
    let engine = RemoteEngine::new(&t, remote("openai"), Some(secret()));
    assert_eq!(engine.chat("s", "u", 10, &|| true), Err(RemoteError::Cancelled));
    assert_eq!(engine.requests_sent(), 0);
}

#[test]
fn a_refused_request_is_counted_and_its_error_is_kept_for_the_page() {
    let t = Provider::new(401, "{}");
    let mut engine = RemoteEngine::new(&t, remote("openai"), Some(secret()));
    let asked = Classifier::ask(&mut engine, "mail", &["Is it an invoice?"], &never);
    assert!(matches!(asked, Err(AiError::Backend(_))));
    assert_eq!((engine.requests_sent(), engine.last_error()), (1, Some(RemoteError::Rejected)));
}

#[test]
fn the_english_sentence_of_an_error_is_a_sentence_and_never_a_key_of_the_resources() {
    for e in [
        RemoteError::NoKey,
        RemoteError::BadUrl,
        RemoteError::InsecureUrl,
        RemoteError::Network,
        RemoteError::Rejected,
        RemoteError::Limit,
        RemoteError::Status(502),
        RemoteError::Format,
        RemoteError::Keyring,
        RemoteError::Cancelled,
    ] {
        let said = e.to_string();
        assert!(said.contains(' ') && !said.starts_with("ai-"), "{said}");
    }
    assert!(RemoteError::Status(502).to_string().contains("502"));
}
