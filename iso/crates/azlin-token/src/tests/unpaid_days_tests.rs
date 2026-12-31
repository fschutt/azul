//! The days after the end of a paid period, as every document says them.

const DAY: i64 = 86_400;

/// Whitespace as one space: a document's hard-wrapped lines read as one text.
fn flat(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The promise to somebody who stops paying is worded from the contract's constants: 14 days of
/// grace, then 90 days read-only, locked on day 104 and the files moved to one offline copy;
/// paying restores them. Every document that states the promise carries these exact words, and
/// every hand-written timeline its numbers, so a changed constant fails here until the texts say
/// it too. None says the lock comes after "3 months".
#[test]
fn every_text_of_the_unpaid_timeline_says_the_contract_s_days() {
    let grace = azlin_contract::WRITABLE_GRACE_SECS / DAY;
    let read_only = azlin_contract::READ_ONLY_SECS / DAY;
    let lock = azlin_contract::LOCK_AFTER_SECS / DAY;
    assert_eq!(grace + read_only, lock);
    let days = azlin_contract::UNPAID_DAYS;
    assert_eq!(
        (days.grace, days.read_only, days.lock),
        (grace, read_only, lock)
    );
    // TESTREVIEW27 policy_tests.rs:362: the days are the owner's decision, pinned here (the
    // template of the contract's own words is the contract's, not restated)
    assert_eq!(
        (grace, read_only, lock),
        (14, 90, 104),
        "the owner's unpaid timeline"
    );
    let promise = azlin_contract::unpaid_promise();
    for part in ["14 days", "90", "day 104"] {
        assert!(promise.contains(part), "{part}: {promise}");
    }
    let integration = flat(include_str!("../../../../docs/AZDRIVE-INTEGRATION.md"));
    let runbooks = flat(include_str!("../../../../docs/RUNBOOKS.md"));
    let commands = flat(include_str!("../../../../docs/COMMANDS.md"));
    let json_doc = flat(include_str!("../../../../docs/AZCTL-JSON.md"));
    let status = flat(include_str!("../../../../STATUS.md"));
    // the promise, in its words
    for (name, text) in [
        ("AZDRIVE-INTEGRATION.md", &integration),
        ("RUNBOOKS.md", &runbooks),
    ] {
        assert!(text.contains(&promise), "{name} does not state: {promise}");
    }
    // the timeline written by hand: its numbers
    let by_hand = [
        (
            "AZDRIVE-INTEGRATION.md",
            &integration,
            format!(
                "keeps writing {grace} days after `period_until`, is read-only for {read_only} \
                 days after that (day {lock})"
            ),
        ),
        (
            "AZDRIVE-INTEGRATION.md",
            &integration,
            format!("within the {grace} days of read-only grace"),
        ),
        (
            "RUNBOOKS.md",
            &runbooks,
            format!(
                "{grace} days writable after its period, then {read_only} days read-only, locked \
                 on day {lock}"
            ),
        ),
        (
            "COMMANDS.md",
            &commands,
            format!(
                "writable {grace} days after its period, read-only for {read_only} days, locked \
                 on day {lock}"
            ),
        ),
        (
            "AZCTL-JSON.md",
            &json_doc,
            format!(
                "read-only {grace} days after `period_until`, locked {read_only} days after that \
                 (day {lock}"
            ),
        ),
        (
            "STATUS.md",
            &status,
            format!("writable {grace} days, read-only {read_only} days, then locked (day {lock})"),
        ),
    ];
    for (name, text, want) in by_hand {
        assert!(text.contains(&want), "{name} does not say: {want}");
    }
    for (name, text) in [
        ("AZDRIVE-INTEGRATION.md", &integration),
        ("RUNBOOKS.md", &runbooks),
        ("COMMANDS.md", &commands),
        ("AZCTL-JSON.md", &json_doc),
        ("STATUS.md", &status),
    ] {
        for wrong in ["Unpaid for 3 months", "unpaid for about three months"] {
            assert!(!text.contains(wrong), "{name} says {wrong:?}");
        }
    }
}
