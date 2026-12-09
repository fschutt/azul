//! The header values of a call that are secrets stay out of its `Debug` text, which goes to logs and to failure messages.

use crate::{CallLimits, HttpCall, Method};

fn call_with(headers: &[(&str, &str)]) -> HttpCall {
    HttpCall {
        method: Method::Post,
        url: "https://api.example.org/v1/messages".to_string(),
        headers: headers.iter().map(|(n, v)| ((*n).to_string(), (*v).to_string())).collect(),
        body: Vec::new(),
        content_type: "application/json".to_string(),
        limits: CallLimits::json(),
    }
}

#[test]
fn the_keys_of_a_provider_are_not_in_the_debug_text() {
    for name in ["authorization", "Authorization", "x-amz-security-token", "x-api-key", "X-Api-Key", "x-goog-api-key", "X-Goog-Api-Key"] {
        let said = format!("{:?}", call_with(&[(name, "sk-secret-value")]));
        assert!(!said.contains("sk-secret-value"), "{name}: {said}");
        assert!(said.contains("<hidden>"), "{name}: {said}");
    }
}

#[test]
fn a_plain_header_is_still_shown() {
    let said = format!("{:?}", call_with(&[("anthropic-version", "2023-06-01")]));
    assert!(said.contains("2023-06-01"), "{said}");
}
