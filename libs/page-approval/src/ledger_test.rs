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

#[test]
fn the_newest_approval_of_each_site_counts_and_the_rule_can_be_ended() {
    let mut ledger = Ledger::default();
    for (host, version) in [("a.example.org", 1), ("b.example.org", 4), ("a.example.org", 2)] {
        ledger.approve(approved(host, version));
    }
    assert_eq!(ledger.newest().iter().map(|have| (have.host.as_str(), have.version)).collect::<Vec<_>>(), [("a.example.org", 2), ("b.example.org", 4)]);
    ledger.ask_again("a.example.org-2");
    let have = ledger.base("a.example.org", None).unwrap().clone();
    assert!(!have.later && !have.placed);
    assert!(ledger.base("b.example.org", None).unwrap().later);
    ledger.mark_placed("a.example.org-2", true);
    assert!(ledger.base("a.example.org", None).unwrap().placed);
}

#[test]
fn a_site_that_got_a_newer_page_is_not_a_site_of_the_older_one() {
    let mut ledger = Ledger::default();
    for host in ["a.example.org", "b.example.org"] {
        ledger.approve(Approved { build: "both".to_string(), ..approved(host, 1) });
    }
    assert_eq!(ledger.hosts_of("both").len(), 2);
    ledger.approve(approved("b.example.org", 2));
    assert_eq!(ledger.hosts_of("both"), ["a.example.org"]);
    assert_eq!(ledger.hosts_of("b.example.org-2"), ["b.example.org"]);
}
