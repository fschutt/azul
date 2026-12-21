use super::*;

const NOW: u64 = 1_800_000_000;

fn approved(host: &str, version: u64) -> Approved {
    Approved { host: host.to_string(), key: "k".to_string(), version, build: format!("{host}-{version}"), later: true, at: NOW, statements: Vec::new(), by_rule: false, placed: true }
}

#[test]
fn a_name_belongs_to_the_key_whose_code_was_compared() {
    let mut ledger = Ledger::default();
    assert_eq!(ledger.sender(&[1; 32], "Sam"), Who::New);
    ledger.trust(&[1; 32], "Sam Sender", NOW).unwrap();
    assert_eq!(ledger.sender(&[1; 32], "whatever they say now"), Who::Known("Sam Sender".to_string()));
    assert_eq!(ledger.sender(&[2; 32], " sam  SENDER"), Who::TakenName);
    // a new computer of the same person: the new key takes the name, the old one is out
    ledger.trust(&[2; 32], "Sam Sender", NOW).unwrap();
    assert_eq!(ledger.sender(&[1; 32], "Sam Sender"), Who::TakenName);
    assert_eq!(ledger.senders().len(), 1);
}

#[test]
fn a_version_is_compared_with_the_live_one_and_old_copies_are_named_for_removal() {
    let mut ledger = Ledger::default();
    assert_eq!(ledger.base("a.example.org", None), None);
    let mut gone = Vec::new();
    for version in 1..=7 {
        gone.extend(ledger.approve(approved("a.example.org", version)));
    }
    ledger.approve(approved("b.example.org", 9));
    assert_eq!(gone, ["a.example.org-1", "a.example.org-2"]);
    assert_eq!(ledger.base("a.example.org", None).unwrap().version, 7);
    assert_eq!(ledger.base("a.example.org", Some(5)).unwrap().version, 5, "after a rollback the live one counts");
    assert_eq!(ledger.base("a.example.org", Some(1)).unwrap().version, 7);
}
