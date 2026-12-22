//! The words of a `payment_events` row and the SQL its readers share (REVIEW28 X-AR3-M1).
//!
//! The payment side (the token server's webhooks, azctl's refund and restore) writes the table;
//! azctl's `payments` commands, the books and the watcher read it. A word one side writes and
//! another side matches is a shared literal, so it lives here, in the lower crate: the token server
//! books money that arrived for a checkout it cannot serve under a [`Late`] word, and the watcher's
//! `late-payment` page counts the rows that still wait for their refund by the same words and the
//! same reading of "a reversal that stands" ([`answered_sql`]). A test drives the real webhook and
//! the real watcher over one database (azlin-token's `x_ar3_m1_*` tests).

use crate::args;
use crate::hrana::Stmt;

/// The kinds of a `payment_events` row that take money back: a SEPA return, a chargeback, a refund.
pub const REVERSALS: [&str; 3] = ["sepa_return", "chargeback", "refund"];

/// The start of a correction's provider reference (`azlin_token::payments::restore_ref`): the `paid`
/// event the operator's `payments restore` books for a reversal that did not stand names that
/// reversal by it.
pub const RESTORE_PREFIX: &str = "restore:";

// a word spliced into a SQL literal below must hold no quote
const _: () = assert!(
    literal_safe(RESTORE_PREFIX),
    "RESTORE_PREFIX is spliced into SQL as a literal: no quote in it"
);

/// Whether `s` can stand inside a SQL string literal as it is.
const fn literal_safe(s: &str) -> bool {
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'\'' {
            return false;
        }
        i += 1;
    }
    true
}

/// Money the provider took that the payment side cannot serve, and what the booking tells the
/// operator (the `action` of its `paid` event). No tool approves a closed checkout (the app dropped
/// its claim key with it), so the one remedy of each is the refund; `azctl payments refund <event>`
/// asks it at the provider and its webhook books the reversal that answers the event.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Late {
    /// A payment for a checkout closed without its money (expired, declined, rejected): nothing was
    /// handed out.
    Payment,
    /// A month of a plan paid after the plan's reversal, or after its mandate's stop (REVIEW28
    /// T1-10; MONEY-APPS-7): the provider goes on charging and `issue` hands out nothing.
    Period,
    /// A second payment of a prepaid checkout that was paid already (the payer paid in the session a
    /// surface switch replaced as well as in the new one, MONEY-APPS-6). Its word is DATA the books read
    /// (what a checkout was paid for, `azlin_token::payments::base_sql`; which payments are booked as second
    /// payments, `azlin_token::providers::routes::second_payment`), so a decision on it never touches the word:
    /// it is written beside it, in `reason` ([`keep_stmt`], X-DELTA-NODE8-1, X-DELTA-NODE9-2).
    SecondPayment,
}

impl Late {
    /// Every kind.
    pub const ALL: [Late; 3] = [Late::Payment, Late::Period, Late::SecondPayment];

    /// The word the booking carries as its action.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Late::Payment => "paid after its checkout closed: refund it",
            Late::Period => "a month of a plan paid after the plan's reversal or its mandate's stop: refund it, or end the plan at the provider",
            Late::SecondPayment => "a second payment of a checkout that was paid already: refund it",
        }
    }

    /// The kind `word` is the action of; none for any other text.
    #[must_use]
    pub fn parse(word: &str) -> Option<Late> {
        Late::ALL.into_iter().find(|l| l.as_str() == word)
    }
}

/// What the operator's `azctl payments keep` writes on a late payment's event: the customer was served by hand
/// (or the money is kept on purpose), so no refund is owed for it. For a payment of a closed checkout or a month of
/// an ended plan it is the event's `action` (none of [`Late`]'s words, so [`unhandled_late_stmt`] no longer counts
/// it: the decision that clears one late payment of the `late-payment` page by hand, as `accept` clears a
/// reversal, X-DELTA-NODE6-9); for a second payment it is the event's `reason`, beside the word (X-DELTA-NODE9-2:
/// the books read that word as data, so a decision never writes over it). A note of the operator may follow it
/// after `"; "`. The text starts with this in both places ([`kept_in`]).
pub const LATE_KEPT: &str = "kept: the late payment was served by hand or is kept on purpose";

/// The text a decision on a late payment writes: [`LATE_KEPT`], and the `note` after `"; "` when there is one.
#[must_use]
pub fn keep_action(note: Option<&str>) -> String {
    match note.map(str::trim).filter(|n| !n.is_empty()) {
        Some(n) => format!("{LATE_KEPT}; {n}"),
        None => LATE_KEPT.to_string(),
    }
}

/// Whether `reason` (the `reason` of a late payment's event) records the operator's decision on it
/// ([`keep_stmt`] writes it there for a second payment): it starts with [`LATE_KEPT`]. The SQL twin is the
/// decided test of `waiting_sql`, which the watcher's count and the decision share.
#[must_use]
pub fn kept_in(reason: Option<&str>) -> bool {
    reason.is_some_and(|r| r.starts_with(LATE_KEPT))
}

/// The statement that records the operator's decision on the late payment `id` ([`keep_action`]: [`LATE_KEPT`],
/// then the `note` when there is one): only an event that still WAITS takes it - one the watcher's page counts
/// (`waiting_sql`: late, nobody decided on it, and no refund booked after it covers its money). The decision of a
/// payment of a closed checkout or of a month of an ended plan is its `action`; the decision of a SECOND payment is
/// its `reason`, and its word stays: the books read it as data (what the checkout was paid for, which payments are
/// booked as second), so a decision written over it made the refund of the extra payment reverse the checkout the
/// payer paid once (X-DELTA-NODE8-1) and left a second payment whose refund failed with no decision that closes its
/// page (X-DELTA-NODE9-2). The guards are in the statement, so a decision made meanwhile, a refund-answered event
/// (a decision on it would move that refund onto another payment and close the page over one nobody decided on,
/// X-DELTA-NODE9-1) or an event that is no late payment changes nothing (its rows-changed count is 0). The words are
/// bound, not spliced: `?1` the decision, `?2` the event, `?3` the word the books read (the second payment's), `?4`..`?7`
/// the page's reading (the three late words and the decision's mark).
#[must_use]
pub fn keep_stmt(id: i64, note: Option<&str>) -> Stmt {
    let mut a = args![keep_action(note), id, Late::SecondPayment.as_str()];
    a.extend(late_args());
    Stmt::new(
        format!(
            "update payment_events set \
               action = case when action = ?3 then action else ?1 end, \
               reason = case when action = ?3 then ?1 else reason end \
             where id = ?2 and id in (select p.id from payment_events p where {})",
            waiting_sql("p", 4)
        ),
        a,
    )
}

/// What a statement that reads late payments binds as the four parameters `waiting_sql` names: the three late words,
/// in [`Late::ALL`]'s order, and the mark of a decision ([`LATE_KEPT`]).
fn late_args() -> Vec<crate::hrana::Value> {
    let mut a: Vec<crate::hrana::Value> = Late::ALL.iter().map(|l| l.as_str().into()).collect();
    a.push(LATE_KEPT.into());
    a
}

/// SQL, `r` an alias of `payment_events`: the reversal `r` has a correction - a `paid` event of its
/// checkout whose provider reference names it (`azlin_token::payments::restore_ref`) - so it did not
/// stand. The one reading of "a correction answers it" every reader of the books shares (MONEY3-4,
/// K24): the restore's approval, a reversal's count of the earlier ones on its mandate, the standing
/// refunds the reversal and the cap of a cash refund judge by, the key a repeated failure is counted
/// under, azctl's judgement of a retried refund, the stop of a mandate, and the watcher's count of
/// late money that is still unanswered ([`unhandled_late_stmt`]).
#[must_use]
pub fn answered_sql(r: &str) -> String {
    format!(
        "exists (select 1 from payment_events x where x.kind = 'paid' and x.checkout_id = {r}.checkout_id and x.provider_ref = '{RESTORE_PREFIX}' || {r}.id)"
    )
}

/// SQL, `r` an alias of `payment_events`: `r` is a reversal that stands - a SEPA return, a chargeback
/// or a refund no correction answers ([`answered_sql`]).
#[must_use]
pub fn standing_sql(r: &str) -> String {
    format!(
        "{r}.kind in ('{}') and not {}",
        REVERSALS.join("', '"),
        answered_sql(r)
    )
}

/// The count the watcher's `late-payment` page stands on (`n`): the late `paid` events of every
/// checkout that the reversals booked since the checkout's first late event do not yet reach, in the
/// order they were booked. A late event is answered once the reversals that stand (a refund, a SEPA
/// return, a chargeback no correction answers) booked AFTER the checkout's first late event come to
/// at least the late money booked up to it; one refund answers one payment's worth, however many
/// late events the checkout holds. An event the operator decided on ([`keep_stmt`]) is no late event
/// any more. There is no age in it: only the refund, the decision or the reversal closes it, never a
/// clock. A reversal booked BEFORE the late money is another money's (the sale the customer took back)
/// and answers nothing of it. The three words are bound, not spliced: one of them holds an apostrophe.
///
/// The one row answers three columns: `n`, the day the OLDEST of them was booked (`oldest_at`, the
/// payment side's own stamp: the Worker's clock, a day's start) and the id of the NEWEST (`newest`,
/// which rises with every late payment booked and so tells a new one from the count that went down and
/// up again: the watcher tells the page again for it, X-DELTA-NODE6-9). `oldest_at` and `newest` are null
/// when `n` is 0.
#[must_use]
pub fn unhandled_late_stmt() -> Stmt {
    let sql = format!(
        "select count(*) as n, min(p.at) as oldest_at, max(p.id) as newest from payment_events p where {}",
        waiting_sql("p", 1)
    );
    Stmt::new(sql, late_args())
}

/// The ids of the late payments of checkout `checkout` that still wait (`?1`; `?2`..`?5` the page's reading), in the
/// order they were booked: the page's own reading (`waiting_sql`) of one checkout. `azctl payments keep` says by it
/// which payment is the one to decide on when the one it was asked for is answered already, and `payments show` offers
/// the decision only for one of them (X-DELTA-NODE9-1).
#[must_use]
pub fn waiting_late_stmt(checkout: &str) -> Stmt {
    let mut a = args![checkout];
    a.extend(late_args());
    Stmt::new(
        format!(
            "select p.id as id from payment_events p where p.checkout_id = ?1 and {} order by p.id",
            waiting_sql("p", 2)
        ),
        a,
    )
}

/// SQL, `p` an alias of `payment_events`: `p` is a late payment that still WAITS - the one reading the watcher's
/// `late-payment` count ([`unhandled_late_stmt`]) and `azctl payments keep` ([`keep_stmt`]) share, so the page and the
/// decision can never disagree on which payment is open (X-DELTA-NODE9-1). The parameters are `?first`, `?first+1`
/// and `?first+2`, the three late words in [`Late::ALL`]'s order, and `?first+3`, the mark of a decision
/// ([`late_args`]); none is spliced. A late event is a `paid` event with one of the words that nobody decided on
/// (its `reason` does not start with the mark: a second payment's decision, [`kept_in`]; the decision on the other
/// kinds replaced the word). It waits while the reversals that stand booked AFTER the checkout's first late event
/// do not reach the late money booked up to it; a decided event is in none of the three sets.
fn waiting_sql(p: &str, first: usize) -> String {
    let words = format!("?{first}, ?{}, ?{}", first + 1, first + 2);
    let mark = format!("?{}", first + 3);
    let late = |a: &str| {
        format!(
            "{a}.kind = 'paid' and {a}.action in ({words}) \
             and coalesce(substr({a}.reason, 1, length({mark})), '') != {mark}"
        )
    };
    format!(
        "{late_p} \
         and (select coalesce(sum(r.amount_cents), 0) from payment_events r \
              where r.checkout_id = {p}.checkout_id and {standing} \
              and r.id > (select min(f.id) from payment_events f \
                          where f.checkout_id = {p}.checkout_id and {late_f})) \
             < (select sum(l.amount_cents) from payment_events l \
                where l.checkout_id = {p}.checkout_id and {late_l} and l.id <= {p}.id)",
        late_p = late(p),
        late_f = late("f"),
        late_l = late("l"),
        standing = standing_sql("r"),
    )
}

#[cfg(test)]
#[path = "tests/payment_events_tests.rs"]
mod tests;
