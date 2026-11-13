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
/// a spliced literal) and the mark of a decision, and splices none of them.
#[test]
fn x_ar3_m1_the_unhandled_count_binds_every_word_and_splices_none() {
    let s = unhandled_late_stmt();
    assert!(
        s.sql.contains("?1")
            && s.sql.contains("?2")
            && s.sql.contains("?3")
            && s.sql.contains("?4")
    );
    // the three words, in `Late::ALL`'s order, then the mark of a decision (X-DELTA-NODE9-2)
    assert_eq!(s.args.len(), 4);
    assert_eq!(
        s.args.get(3),
        Some(&crate::hrana::Value::Text(LATE_KEPT.to_string())),
        "the decision's mark is bound as well"
    );
    for l in Late::ALL {
        assert!(!s.sql.contains(l.as_str()), "{l:?} is spliced into the SQL");
    }
    assert!(
        !s.sql.contains(LATE_KEPT),
        "the mark is spliced into the SQL"
    );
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
/// oldest day and the newest id beside `n`. X-DELTA-NODE8-1 and X-DELTA-NODE9-2: the word of a SECOND payment is the
/// one thing the statement never writes over - it is the `case` the decision's place is chosen by.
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
    // ?1 the decision, ?2 the event, ?3 the second payment's word, ?4..?7 the page's reading: none of them spliced
    assert_eq!(with.args.len(), 7);
    for l in Late::ALL {
        assert!(!with.sql.contains(l.as_str()), "{l:?} is spliced");
    }
    assert!(!with.sql.contains(LATE_KEPT), "the mark is spliced");
    // only an event the page counts takes the decision: late, nobody decided on it, no refund booked after it covers it
    assert!(
        with.sql
            .contains("id in (select p.id from payment_events p where p.kind = 'paid'")
            && with.sql.contains("p.action in (?4, ?5, ?6)"),
        "only a late paid event the page counts takes the decision: {}",
        with.sql
    );
    // X-DELTA-NODE8-1: a second payment's word is data the books read (what a checkout was paid for, which payments are
    // booked as second): the decision on it is written in `reason` and the `action` column keeps its word
    assert_eq!(
        with.args.get(2),
        Some(&crate::hrana::Value::Text(
            Late::SecondPayment.as_str().to_string()
        )),
        "the second payment's word is the case the place of the decision is chosen by"
    );
    assert!(
        with.sql
            .contains("action = case when action = ?3 then action else ?1 end"),
        "{}",
        with.sql
    );
    assert!(
        with.sql
            .contains("reason = case when action = ?3 then ?1 else reason end"),
        "{}",
        with.sql
    );
    let count = unhandled_late_stmt();
    assert!(
        count.sql.contains("min(p.at) as oldest_at") && count.sql.contains("max(p.id) as newest"),
        "{}",
        count.sql
    );
}

/// X-DELTA-NODE9-1: the page and the decision read ONE fragment for "this late payment still waits" - the old
/// `keep_stmt` had its own, shorter guard and took a payment a refund already answered. The three statements carry the
/// same text (by its parameter numbers: the page `?1`.., the list `?2`.., the decision `?4`..) and bind the same four
/// values; nothing is spliced.
#[test]
fn x_delta_node9_1_the_page_the_decision_and_the_list_read_one_waiting_fragment() {
    let count = unhandled_late_stmt();
    let list = waiting_late_stmt("ck_1");
    let keep = keep_stmt(7, None);
    assert!(count.sql.ends_with(&waiting_sql("p", 1)), "{}", count.sql);
    assert!(list.sql.contains(&waiting_sql("p", 2)), "{}", list.sql);
    assert!(keep.sql.contains(&waiting_sql("p", 4)), "{}", keep.sql);
    assert_eq!(count.args.len(), 4);
    assert_eq!(list.args.len(), 5);
    assert_eq!(
        list.args.first(),
        Some(&crate::hrana::Value::Text("ck_1".to_string())),
        "the list binds the checkout first"
    );
    assert_eq!(
        &list.args[1..],
        &count.args[..],
        "the list binds what the page binds"
    );
    assert_eq!(
        &keep.args[3..],
        &count.args[..],
        "the decision binds what the page binds"
    );
    // the answered test is in the fragment: the reversals that stand, booked after the first late event
    for sql in [&count.sql, &list.sql, &keep.sql] {
        assert!(
            sql.contains("r.kind in ('sepa_return', 'chargeback', 'refund')")
                && sql.contains("select min(f.id) from payment_events f"),
            "{sql}"
        );
    }
    assert!(
        list.sql.contains("order by p.id"),
        "the payment to decide on first: {}",
        list.sql
    );
}

/// X-DELTA-NODE9-2: the mark of a decision on a second payment is a PREFIX of its `reason` (a note may follow it),
/// and nothing else is one. The SQL twin (`waiting_sql`'s decided test) is run on SQLite by azlin-token's and azctl's
/// tests with the same texts; here the Rust reading.
#[test]
fn x_delta_node9_2_a_decision_on_a_second_payment_is_a_prefix_of_its_reason() {
    assert!(!kept_in(None));
    assert!(!kept_in(Some("")));
    assert!(!kept_in(Some("the provider's own sentence")));
    assert!(kept_in(Some(LATE_KEPT)));
    assert!(kept_in(Some(&keep_action(Some(
        "paid back by bank transfer"
    )))));
    assert!(
        !kept_in(Some(&format!("not {LATE_KEPT}"))),
        "the mark is a prefix, not a part"
    );
    assert!(
        !kept_in(Some(&LATE_KEPT[..LATE_KEPT.len() - 1])),
        "a shorter text is no decision"
    );
}
