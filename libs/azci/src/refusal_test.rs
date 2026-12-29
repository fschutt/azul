use super::*;

fn faults() -> Vec<Fault> {
    let text = || "a detail".to_string();
    vec![
        Fault::NoNetwork,
        Fault::Gone { seen: 4 },
        Fault::Older { version: 1, seen: 4 },
        Fault::Twice { version: 4 },
        Fault::Signature(text()),
        Fault::OtherNetwork,
        Fault::Later(text()),
        Fault::Damaged(text()),
        Fault::System(text()),
        Fault::Unknown,
    ]
}

fn refusals() -> Vec<Refusal> {
    let command = || "cargo test".to_string();
    let mut all: Vec<Refusal> = [Work::Builds, Work::Tests, Work::Heavy, Work::Compute].into_iter().map(|work| Refusal::Kind { work, command: command(), settings: 7 }).collect();
    all.extend([
        Refusal::Unclear { command: command(), settings: 7 },
        Refusal::Closed { settings: 7 },
        Refusal::Sender { settings: 7 },
        Refusal::NoKey { settings: 0 },
        Refusal::Agent,
        Refusal::Secret { name: "TOKEN".to_string(), settings: 7 },
        Refusal::Stranger { name: "TOKEN".to_string() },
        Refusal::Unnamed { name: "TOKEN".to_string() },
        Refusal::TooHeavy { command: command() },
        Refusal::NoHardware,
        Refusal::NoConfidential,
        Refusal::Withheld { version: 9 },
        Refusal::Unjudged("no file".to_string()),
        Refusal::NoRoom { bytes: 5 << 30, files: 0 },
        Refusal::NoRoom { bytes: 0, files: 900 },
        Refusal::NoRoom { bytes: 5 << 30, files: 900 },
        Refusal::NoMember,
        Refusal::Outside,
        Refusal::Unknown,
    ]);
    all.extend(faults().into_iter().map(Refusal::Unreadable));
    all
}

#[test]
fn every_reason_comes_through_as_it_was_and_has_a_sentence_of_its_own() {
    let mut said = std::collections::BTreeSet::new();
    for refusal in refusals() {
        assert_eq!(Refusal::from_json(&refusal.to_json()), refusal);
        assert!(said.insert(refusal.to_string()), "{refusal:?} says what another one says");
    }
    for fault in faults() {
        assert_eq!(Fault::from_json(&fault.to_json()), fault);
    }
}

#[test]
fn a_reason_that_nobody_knows_is_still_a_refusal() {
    for value in [json!(null), json!("yes"), json!({}), json!({"no": "new-reason"}), json!({"no": "kind", "work": "games"}), json!({"no": 3})] {
        assert_eq!(Refusal::from_json(&value), Refusal::Unknown, "{value}");
    }
    assert_eq!(Refusal::from_json(&json!({"no": "unreadable"})), Refusal::Unreadable(Fault::Unknown));
}

#[test]
fn a_text_of_another_machine_is_one_short_line() {
    let long = json!({"no": "kind", "work": "tests", "command": format!("a\nb\u{1b}[31m{}", "x".repeat(9000)), "settings": 1});
    let said = Refusal::from_json(&long).to_string();
    assert!(said.len() < 400 && !said.contains(['\n', '\u{1b}']), "{said}");
}
