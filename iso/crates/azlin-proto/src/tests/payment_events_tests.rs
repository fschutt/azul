//! The words and SQL of `payment_events` the token server, azctl and the watcher share (X-AR3-M1).
//! What the SQL COUNTS is held by azlin-token's `x_ar3_m1_*` tests, which run the real webhook and
//! the real watcher over one SQLite; here the vocabulary.

use super::*;

/// The three words of money booked for the operator to refund are distinct, say what to do, and read
/// back to their kind; any other text is no kind.
#[test]
fn x_ar3_m1_the_late_words_are_distinct_name_the_remedy_and_parse_back() {
    let mut words: Vec<&str> = Late::ALL.iter().map(|l| l.as_str()).collect();
    for l in Late::ALL {
        assert_eq!(Late::parse(l.as_str()), Some(l));
        assert!(l.as_str().is_ascii(), "{l:?}");
        assert!(l.as_str().contains("refund it"), "{l:?}: the remedy");
    }
    words.sort_unstable();
    words.dedup();
    assert_eq!(words.len(), Late::ALL.len(), "two kinds, one word");
    assert_eq!(Late::parse(""), None);
    assert_eq!(Late::parse("accepted: costs at most one period"), None);
    assert_eq!(
        Late::parse("paid after its checkout closed"),
        None,
        "a prefix is no word"
    );
}

/// The count's statement binds the three words (`period`'s holds an apostrophe, which cannot stand in
/// a spliced literal) and splices none of them.
#[test]
fn x_ar3_m1_the_unhandled_count_binds_every_word_and_splices_none() {
    let s = unhandled_late_stmt();
    assert!(s.sql.contains("?1") && s.sql.contains("?2") && s.sql.contains("?3"));
    assert_eq!(s.args.len(), 3);
    for l in Late::ALL {
        assert!(!s.sql.contains(l.as_str()), "{l:?} is spliced into the SQL");
    }
    assert!(
        Late::Period.as_str().contains('\''),
        "why the words are bound"
    );
    assert!(
        s.sql.contains("count(*) as n"),
        "the watcher reads the column `n`"
    );
}

/// The move of `answered_sql` and `standing_sql` from the token crate changed no byte of the SQL the
/// books, the restore and the refund cap are built from.
#[test]
fn x_ar3_m1_the_reading_of_a_reversal_that_stands_is_the_one_the_token_crate_had() {
    assert_eq!(
        answered_sql("pe"),
        "exists (select 1 from payment_events x where x.kind = 'paid' and x.checkout_id = pe.checkout_id and x.provider_ref = 'restore:' || pe.id)"
    );
    assert_eq!(
        standing_sql("r"),
        "r.kind in ('sepa_return', 'chargeback', 'refund') and not exists (select 1 from payment_events x where x.kind = 'paid' and x.checkout_id = r.checkout_id and x.provider_ref = 'restore:' || r.id)"
    );
    assert_eq!(REVERSALS, ["sepa_return", "chargeback", "refund"]);
}

/// X-DELTA-NODE6-9: the operator's decision on one late payment writes a word that is none of the three the
/// count looks for (so the event is no late payment any more), with the note after it; the statement binds the
/// late words it guards on (only an event that is still late takes it) and splices none; the count's row answers the
/// oldest day and the newest id beside `n`.
#[test]
fn x_delta_node6_9_the_kept_word_is_no_late_word_and_the_decision_takes_only_a_late_event() {
    assert_eq!(
        Late::parse(LATE_KEPT),
        None,
        "the decision would decide nothing"
    );
    assert!(LATE_KEPT.is_ascii() && !LATE_KEPT.contains('\''));
    let with = keep_stmt(7, Some("  served by hand on the phone "));
    assert_eq!(
        with.args.first(),
        Some(&crate::hrana::Value::Text(format!(
            "{LATE_KEPT}; served by hand on the phone"
        )))
    );
    assert_eq!(
        keep_stmt(7, None).args.first(),
        Some(&crate::hrana::Value::Text(LATE_KEPT.to_string()))
    );
    assert_eq!(
        keep_stmt(7, Some("   ")).args.first(),
        Some(&crate::hrana::Value::Text(LATE_KEPT.to_string())),
        "a blank note is none"
    );
    assert_eq!(with.args.get(1), Some(&crate::hrana::Value::Integer(7)));
    assert_eq!(with.args.len(), 4);
    for l in Late::ALL {
        assert!(!with.sql.contains(l.as_str()), "{l:?} is spliced");
    }
    assert!(
        with.sql.contains("kind = 'paid'") && with.sql.contains("action in (?3, ?4)"),
        "only a late paid event takes the decision: {}",
        with.sql
    );
    // X-DELTA-NODE8-1: not a second payment: its word is data the books read (what a checkout was paid for, which
    // payments are booked as second), so the statement binds the two kinds the operator may keep and no more
    assert!(Late::Payment.keepable() && Late::Period.keepable() && !Late::SecondPayment.keepable());
    assert!(
        !with.args.contains(&crate::hrana::Value::Text(
            Late::SecondPayment.as_str().to_string()
        )),
        "a decision must not take a second payment: {:?}",
        with.args
    );
    let count = unhandled_late_stmt();
    assert!(
        count.sql.contains("min(p.at) as oldest_at") && count.sql.contains("max(p.id) as newest"),
        "{}",
        count.sql
    );
}
