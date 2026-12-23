use super::*;

#[test]
fn a_relay_without_a_hybrid_key_exchange_is_told_apart_from_one_that_is_off() {
    let off = RelayState::NoAnswer("no answer within 4 seconds".to_string());
    assert_eq!(RelayState::NoHybrid.json(), json!({"state": "no-hybrid", "text": "relay not reachable: it offers no hybrid key exchange"}));
    assert_eq!(off.json(), json!({"state": "no-answer", "text": "relay not reachable: no answer within 4 seconds"}));
    assert_eq!(RelayState::Reachable.json()["state"], "reachable");
    assert_eq!(RelayState::NotNamed.text(), None, "a machine without a relay has nothing to say");
}

#[test]
fn a_relay_that_nobody_named_is_not_asked() {
    assert_eq!(look(None), RelayState::NotNamed);
    let RelayState::NoAnswer(why) = look(Some("https://127.0.0.1:9/")) else { panic!("nobody is there") };
    assert!(!why.is_empty());
}
