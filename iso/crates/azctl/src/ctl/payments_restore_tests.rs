//! `azctl payments restore`, the plausibility of `import-settlement` and `payments reconcile`
//! (MONEY2-1, MONEY2-7), run through the commands themselves on a stand-in database with the real
//! schema.

use super::*;

const DAY: i64 = 86_400;
const EBANX: &str = include_str!("../../../../fixtures/settlement/ebanx-settlement-eur.csv");
const HASH1: &str = "5ef6208cc0ae84cee0a3850148e1417a0a2e70495c6b2807";
const HASH2: &str = "6af7319dd1bf95dff1b4961259f2528b1b3f81506d7c3918";

/// A paid card checkout `ck_1` that a wrong reversal of kind `kind` (`sepa_return`: the failure
/// event of an earlier attempt) left `reversed`: its sale is event 1, the reversal event 2.
async fn seed_wrongly_reversed(ctl: &Ctl, kind: &str) {
    ctl.apply_schema().await.unwrap();
    azlin_token::tax::ensure_tables(&ctl.client).await.unwrap();
    // approved before it was reversed: the approval stamps its day (a restore approves again only
    // a checkout that was approved, MONEY3-5)
    let checkout = "insert into checkouts(id, tier, method, months, amount_cents, vat_country, vat_rate_permille, status, created_at, currency, provider, provider_method, approved_at) \
                    values('ck_1', '100GB', 'card', 12, 5999, 'DE', 190, 'reversed', 0, 'EUR', 'stripe', 'card', 86400)";
    ctl.client.execute(checkout, vec![]).await.unwrap();
    let insert =
        "insert into payment_events(id, at, checkout_id, kind, amount_cents, vat_country) \
                  values(?, ?, 'ck_1', ?, 5999, 'DE')";
    for (id, at, kind) in [(1i64, DAY, "paid"), (2i64, 2 * DAY, kind)] {
        ctl.client
            .execute(insert, args![id, at, kind])
            .await
            .unwrap();
    }
}

/// The euros payment event `event` has in `payment_fx`.
async fn eur_of(ctl: &Ctl, event: i64) -> Option<i64> {
    let rows = ctl
        .client
        .query(
            "select eur_cents from payment_fx where event_id = ?",
            args![event],
        )
        .await
        .unwrap();
    rows.first().and_then(|r| r.opt_i64("eur_cents"))
}

async fn status_of(ctl: &Ctl, id: &str) -> String {
    let rows = ctl
        .client
        .query("select status from checkouts where id = ?", args![id])
        .await
        .unwrap();
    rows.first().map(|r| r.str("status")).unwrap_or_default()
}

/// MONEY2-1: a wrong reversal is undone by the command - the checkout is approved again, the books
/// hold the correction (the journal: the sale, the reversal, then a sale of the same amount, netting
/// to the sale), the reversal is marked handled - once; and a payment event, or a reversal restored
/// before, is refused.
#[test]
fn x_delta_money2_1_restore_undoes_a_wrong_reversal_through_the_command() {
    let dir = tempfile::tempdir().unwrap();
    super::super::schema::tests::with_db(dir.path(), "trial", |ctl| async move {
        seed_wrongly_reversed(&ctl, "sepa_return").await;
        // the plan writes nothing
        let plan = restore(&ctl, 2, None, true, true).await.unwrap();
        assert!(plan.dry_run, "{plan:?}");
        assert_eq!(
            status_of(&ctl, "ck_1").await,
            "reversed",
            "a plan changes nothing"
        );
        // a payment is no reversal
        let refused = restore(&ctl, 1, None, true, false).await.unwrap_err();
        assert!(
            format!("{refused:#}").contains("not a reversal"),
            "{refused:#}"
        );
        let done = restore(
            &ctl,
            2,
            Some("a failure event of an earlier attempt"),
            true,
            false,
        )
        .await
        .unwrap();
        assert_eq!(done.result["approved"], true, "{done:?}");
        assert_eq!(status_of(&ctl, "ck_1").await, "approved");
        let rows = ctl
            .client
            .query(
                "select amount_cents, action, vat_country from payment_events where kind = 'paid' and provider_ref = ?",
                args![restore_ref(2)],
            )
            .await
            .unwrap();
        assert_eq!(rows.len(), 1, "the correction is booked once");
        let row = rows.first().expect("the correction");
        assert_eq!(row.i64("amount_cents"), 5999);
        assert_eq!(
            row.opt_str("action").as_deref(),
            Some(azlin_token::payments::RESTORED_RETURN)
        );
        assert_eq!(row.opt_str("vat_country").as_deref(), Some("DE"));
        // the books: sale, reversal, sale - the net is the money that never went back
        let trust = crate::ctl::finance::tests::no_settings(&ctl).await;
        azlin_token::tax::post(&ctl.client, &trust, 5 * DAY)
            .await
            .unwrap();
        let journal = ctl
            .client
            .query(
                "select kind, gross_cents from tax_journal order by seq",
                vec![],
            )
            .await
            .unwrap();
        let kinds: Vec<(String, i64)> = journal
            .iter()
            .map(|r| (r.str("kind"), r.i64("gross_cents")))
            .collect();
        assert_eq!(
            kinds,
            [
                ("sale".to_string(), 5999),
                ("reversal".to_string(), -5999),
                ("sale".to_string(), 5999)
            ]
        );
        // once
        let again = restore(&ctl, 2, None, true, false).await.unwrap_err();
        assert!(
            format!("{again:#}").contains("restored already"),
            "{again:#}"
        );
    });
}

/// A card checkout `id` (5999) in `status`, approved on day 1 unless `approved_at` says otherwise,
/// with the payment events `(id, kind, cents)` of the books.
async fn seed_card(
    ctl: &Ctl,
    id: &str,
    status: &str,
    approved_at: Option<i64>,
    events: &[(i64, &str, i64)],
) {
    let checkout = "insert into checkouts(id, tier, method, months, amount_cents, vat_country, vat_rate_permille, status, created_at, currency, provider, provider_method, approved_at) \
                    values(?, '100GB', 'card', 12, 5999, 'DE', 190, ?, 0, 'EUR', 'stripe', 'card', ?)";
    ctl.client
        .execute(checkout, args![id, status, approved_at])
        .await
        .unwrap();
    let insert = "insert into payment_events(id, at, checkout_id, kind, amount_cents, vat_country) values(?, ?, ?, ?, ?, 'DE')";
    for (event, kind, cents) in events {
        ctl.client
            .execute(insert, args![*event, DAY, id, *kind, *cents])
            .await
            .unwrap();
    }
}

/// MONEY3-4 and MONEY3-5: the plan of a restore says what the server's own statement will do, from
/// the same expressions (`restore_approval`), and the run agrees. (a) a goodwill refund that stands
/// below what was paid does not keep a restored chargeback's checkout reversed (the old plan listed it
/// as a reversal still standing and said "restore them too"); (b) a checkout that never was approved
/// stays reversed and the plan says to refund it (the old plan promised the months issued again);
/// (c) refunds that stand and still reach what was paid are named.
#[test]
fn x_delta_money3_4_the_restore_plan_says_what_the_server_will_do() {
    let dir = tempfile::tempdir().unwrap();
    super::super::schema::tests::with_db(dir.path(), "trial", |ctl| async move {
        ctl.apply_schema().await.unwrap();
        azlin_token::tax::ensure_tables(&ctl.client).await.unwrap();
        // (a) a goodwill refund of 5.99 that stands, a wrong chargeback
        let events = [
            (1, "paid", 5999),
            (2, "refund", 599),
            (3, "chargeback", 5999),
        ];
        seed_card(&ctl, "ck_a", "reversed", Some(DAY), &events).await;
        let plan = restore(&ctl, 3, None, true, true).await.unwrap();
        assert!(
            plan.steps.iter().any(|s| s.contains("approved again")),
            "{plan:?}"
        );
        assert!(plan.warnings.is_empty(), "{:?}", plan.warnings);
        let done = restore(&ctl, 3, None, true, false).await.unwrap();
        assert_eq!(done.result["approved"], true, "{done:?}");
        assert_eq!(status_of(&ctl, "ck_a").await, "approved");
        // (b) a refund that came before its payment, so nothing was ever handed out
        seed_card(
            &ctl,
            "ck_b",
            "reversed",
            None,
            &[(11, "refund", 5999), (12, "paid", 5999)],
        )
        .await;
        let plan = restore(&ctl, 11, None, true, true).await.unwrap();
        assert!(
            plan.warnings
                .iter()
                .any(|w| w.contains("never approved") && w.contains("STAYS reversed")),
            "{:?}",
            plan.warnings
        );
        assert!(
            !plan.steps.iter().any(|s| s.contains("approved again")),
            "{:?}",
            plan.steps
        );
        let done = restore(&ctl, 11, None, true, false).await.unwrap();
        assert_eq!(done.result["approved"], false, "{done:?}");
        assert_eq!(status_of(&ctl, "ck_b").await, "reversed");
        let rows = ctl
            .client
            .query(
                "select 1 from payment_events where checkout_id = 'ck_b' and kind = 'paid' and provider_ref = ?",
                args![restore_ref(11)],
            )
            .await
            .unwrap();
        assert_eq!(
            rows.len(),
            1,
            "the money did not go back: the correction is booked"
        );
        // (c) a full refund and a chargeback: restoring the chargeback does not approve it
        let events = [
            (21, "paid", 5999),
            (22, "refund", 5999),
            (23, "chargeback", 5999),
        ];
        seed_card(&ctl, "ck_c", "reversed", Some(DAY), &events).await;
        let plan = restore(&ctl, 23, None, true, true).await.unwrap();
        assert!(
            plan.warnings
                .iter()
                .any(|w| w.contains("stay reversed") || w.contains("stays reversed"))
                && plan.warnings.iter().any(|w| w.contains("(#22)")),
            "{:?}",
            plan.warnings
        );
        let done = restore(&ctl, 23, None, true, false).await.unwrap();
        assert_eq!(done.result["approved"], false, "{done:?}");
    });
}

/// MONEY3-9: `payments list --kind declined` names why each `declined` event is there - a short
/// payment, a debit whose failure could not be read back (the tick's event points here), an attempt the
/// provider declined. The old text line carried the state and never the reason, so the list the event
/// pointed to could not tell them apart.
#[test]
fn x_delta_money3_9_the_declined_list_names_the_reason() {
    let dir = tempfile::tempdir().unwrap();
    super::super::schema::tests::with_db(dir.path(), "trial", |ctl| async move {
        ctl.apply_schema().await.unwrap();
        seed_card(&ctl, "ck_d", "approved", Some(DAY), &[(1, "paid", 5999)]).await;
        // the sale is recent: the list reads the last days only
        ctl.client
            .execute(
                "update payment_events set at = ? where id = 1",
                args![azlin_proto::time::day_start(now())],
            )
            .await
            .unwrap();
        let unread = format!(
            "{}authentication required (authentication_required)",
            azlin_token::providers::routes::UNREAD_DEBIT_FAILURE
        );
        for (id, reason) in [
            (2i64, unread.as_str()),
            (
                3,
                "the provider charged 599, the checkout asks 5999 (minor units of EUR)",
            ),
        ] {
            ctl.client
                .execute(
                    "insert into payment_events(id, at, checkout_id, kind, amount_cents, reason) values(?, ?, 'ck_d', 'declined', 0, ?)",
                    args![id, azlin_proto::time::day_start(now()), reason],
                )
                .await
                .unwrap();
        }
        let doc = list_doc(
            &ctl,
            false,
            Some("declined"),
            azlin_proto::units::Days::new(30),
        )
        .await
        .unwrap();
        assert_eq!(doc.events.len(), 2, "{doc:?}");
        let text = list_text(&doc);
        assert!(
            text.contains("could not be read back from the provider"),
            "the unread debit failure is not named: {text}"
        );
        assert!(
            text.contains("the provider charged 599"),
            "the short payment is not named: {text}"
        );
        // a payment event of another kind carries no reason on its line
        let all = list_doc(&ctl, true, None, azlin_proto::units::Days::new(30))
            .await
            .unwrap();
        let line = list_text(&all)
            .lines()
            .find(|l| l.contains(" paid "))
            .map(str::to_string)
            .expect("the paid event");
        assert!(!line.contains(" - "), "{line}");
    });
}

/// MONEY3-4 (a fifth reader): azctl's count of a mandate's reversals - the number `payments
/// stop-mandate` warns by - counted a reversal a correction answered, which the token server's own count
/// of earlier reversals (the repeat that stops a mandate) leaves out.
#[test]
fn x_delta_money3_4_a_mandate_counts_only_the_reversals_that_stand() {
    let dir = tempfile::tempdir().unwrap();
    super::super::schema::tests::with_db(dir.path(), "trial", |ctl| async move {
        ctl.apply_schema().await.unwrap();
        seed_card(
            &ctl,
            "ck_m",
            "approved",
            Some(DAY),
            &[
                (1, "paid", 5999),
                (2, "chargeback", 5999),
                (3, "refund", 599),
            ],
        )
        .await;
        ctl.client
            .execute(
                "update checkouts set mandate_ref = 'md_1' where id = 'ck_m'",
                vec![],
            )
            .await
            .unwrap();
        assert_eq!(mandate_of(&ctl, "md_1").await.unwrap().reversals, 2);
        // the chargeback did not stand: its correction is booked
        ctl.client
            .execute(
                "insert into payment_events(at, checkout_id, kind, amount_cents, provider_ref, action) values(?, 'ck_m', 'paid', 5999, ?, ?)",
                args![DAY, restore_ref(2), azlin_token::payments::RESTORED_RETURN],
            )
            .await
            .unwrap();
        assert_eq!(
            mandate_of(&ctl, "md_1").await.unwrap().reversals,
            1,
            "a restored chargeback counted as a reversal of the mandate"
        );
    });
}

/// MONEY5-7 (the old code: azctl read a mandate as stopped by the bare action word, and the plan of a
/// restore said "mandate stays stopped: restore does not undo a stop" for every restore): a mandate's
/// stop sits on a reversal and goes with it when a correction answers that reversal. The stop of the
/// repeat (event 3) is lifted by restoring event 3 - the plan says the mandate runs again, `payments
/// show`'s mandate reads not stopped - and not by restoring event 2, a reversal it does not sit on:
/// that plan names the event the stop sits on and the mandate stays stopped.
#[test]
fn x_delta_money5_7_a_restore_lifts_the_stop_of_its_own_reversal_and_the_plan_says_so() {
    let dir = tempfile::tempdir().unwrap();
    super::super::schema::tests::with_db(dir.path(), "trial", |ctl| async move {
        ctl.apply_schema().await.unwrap();
        azlin_token::tax::ensure_tables(&ctl.client).await.unwrap();
        seed_card(
            &ctl,
            "ck_m",
            "approved",
            Some(DAY),
            &[
                (1, "paid", 5999),
                (2, "chargeback", 5999),
                (3, "refund", 599),
            ],
        )
        .await;
        ctl.client
            .execute(
                "update checkouts set mandate_ref = 'md_1' where id = 'ck_m'",
                vec![],
            )
            .await
            .unwrap();
        // the repeat: the webhook stopped the mandate on the second reversal
        ctl.client
            .execute(
                "update payment_events set action = ? where id = 3",
                args![STOP_MANDATE],
            )
            .await
            .unwrap();
        assert!(
            mandate_of(&ctl, "md_1").await.unwrap().stopped,
            "setup: the mandate is stopped"
        );
        // restoring the first reversal: the stop sits on #3, which stands
        let plan = restore(&ctl, 2, None, true, true).await.unwrap();
        assert!(
            plan.warnings
                .iter()
                .any(|w| w.contains("stays stopped") && w.contains("#3")),
            "{:?}",
            plan.warnings
        );
        restore(&ctl, 2, None, true, false).await.unwrap();
        assert!(
            mandate_of(&ctl, "md_1").await.unwrap().stopped,
            "the stop sits on #3, which was not restored"
        );
        // restoring the reversal the stop sits on: the plan says it runs again, and it does
        let plan = restore(&ctl, 3, None, true, true).await.unwrap();
        let step = plan
            .steps
            .iter()
            .find(|s| s.contains("runs again"))
            .unwrap_or_else(|| panic!("{plan:?}"));
        // X-DELTA-MONEY7-1: an app told `mandate_stopped` asks again since the client's revival (azul 9a110f79f): the plan never calls
        // the refusal final, names when the ask is made and for how long, and says what an older build did
        assert!(
            !step.contains("does not ask again") && !step.contains("final refusal"),
            "the plan calls a revivable refusal final: {step}"
        );
        assert!(
            step.contains("`mandate_stopped`")
                && step.contains("asks again at its next look when its period is due")
                && step.contains("once a week for 90 days after the stop")
                && step.contains("gets its months")
                && step.contains("an older build ended that grant for good"),
            "{step}"
        );
        assert!(
            !plan.warnings.iter().any(|w| w.contains("stays stopped")),
            "{:?}",
            plan.warnings
        );
        restore(&ctl, 3, None, true, false).await.unwrap();
        let m = mandate_of(&ctl, "md_1").await.unwrap();
        assert!(
            !m.stopped,
            "the reversal did not stand and its stop went with it: {m:?}"
        );
        // the word stays on the restored reversal as the record of what it was: the bare reading of
        // it - what `mandate_of` counted before - would still say stopped (the negative control)
        let bare = count(
            &ctl,
            "select count(*) as n from payment_events where action = ?",
            args![STOP_MANDATE],
        )
        .await
        .unwrap();
        assert_eq!(bare, 1, "the stop word is kept on the row");
        // and the operator can stop it again: the sale event is free to carry the stop
        let stop = stop_mandate(&ctl, 3, true, true).await.unwrap();
        assert!(stop.dry_run, "{stop:?}");
    });
}

/// MONEY5-1, the operator's half: the plan of a restore that approves a checkout again says how long an
/// app keeps asking for it - the one that already got NotPaid (once a week for 90 days) and the one that
/// has not claimed the drive yet (once a day, from the day it first saw the payment taken back, until
/// the hand-over's life has passed: 30 days, cash and claim-code pickups 120) - the client's own pacing,
/// pinned in the words the operator reads.
#[test]
fn x_delta_money5_1_the_restore_plan_says_how_long_an_app_keeps_asking() {
    let dir = tempfile::tempdir().unwrap();
    super::super::schema::tests::with_db(dir.path(), "trial", |ctl| async move {
        seed_wrongly_reversed(&ctl, "sepa_return").await;
        let plan = restore(&ctl, 2, None, true, true).await.unwrap();
        let step = plan
            .steps
            .iter()
            .find(|s| s.contains("approved again"))
            .expect("the approval's step");
        // the hand-over's life is the server's own, which is the contract's item (X-DELTA-MONEY6-7): the plan says the days
        // the purge keeps a sealed signup for, not a number written here
        let kept = azlin_token::payments::HANDOFF_KEPT_DAYS.get();
        let cash = azlin_token::payments::CASH_HANDOFF_KEPT_DAYS.get();
        for words in [
            "once a week for 90 days".to_string(),
            format!("has not claimed the drive yet keeps asking once a day, from the day it first saw the payment taken back, until the hand-over's life has passed: {kept} days, cash and claim-code pickups {cash}"),
        ] {
            assert!(step.contains(&words), "{step}");
        }
    });
}

/// MONEY3-6, through the command: `payments restore` dates the correction by the control database's
/// clock (`Dated::Database`), read in the transaction - the operator's computer is not the books'
/// clock. (The test's two clocks agree, so this asserts the wiring; the token server's own test
/// carries the case of a caller whose second is weeks away.)
#[test]
fn x_delta_money3_6_the_restore_command_dates_the_correction_by_the_database() {
    let dir = tempfile::tempdir().unwrap();
    super::super::schema::tests::with_db(dir.path(), "trial", |ctl| async move {
        seed_wrongly_reversed(&ctl, "chargeback").await;
        let day = || async {
            let rows = ctl
                .client
                .query(
                    "select cast(strftime('%s','now') as integer) - cast(strftime('%s','now') as integer) % 86400 as d",
                    vec![],
                )
                .await
                .unwrap();
            rows.first().map(|r| r.i64("d")).unwrap()
        };
        let before = day().await;
        restore(&ctl, 2, None, true, false).await.unwrap();
        let after = day().await;
        let rows = ctl
            .client
            .query(
                "select at from payment_events where kind = 'paid' and provider_ref = ?",
                args![restore_ref(2)],
            )
            .await
            .unwrap();
        let at = rows.first().map(|r| r.i64("at")).expect("the correction");
        assert!(
            at == before || at == after,
            "the correction carries day {at}, the database's is {before}"
        );
    });
}

/// MONEY2-7 (the old code: `payments settle` checked a typed amount against the reference rate and
/// `import-settlement` wrote every row's euros unchecked): a report whose `amount_gross` is far from
/// what the event was charged is refused row by row - listed with its reason, never written - and
/// the plausible row beside it is written.
#[test]
fn x_delta_money2_7_an_import_refuses_the_row_whose_euros_the_rate_does_not_bear_out() {
    let dir = tempfile::tempdir().unwrap();
    let report = dir.path().join("settlement.csv");
    std::fs::write(&report, EBANX).unwrap();
    super::super::schema::tests::with_db(dir.path(), "trial", |ctl| async move {
        ctl.apply_schema().await.unwrap();
        // ck_a was charged BRL 50.00 (about EUR 8): the report's EUR 60.05 is the payer's local
        // amount of another row, or a layout that changed; ck_b BRL 300.00 (about EUR 48): its EUR
        // 54.00 is plausible
        for (n, (checkout, hash, charged)) in [("ck_a", HASH1, 5000i64), ("ck_b", HASH2, 30000i64)]
            .into_iter()
            .enumerate()
        {
            let id = n as i64 + 1;
            ctl.client
                .execute(
                    "insert into checkouts(id, tier, method, months, amount_cents, status, created_at, currency, provider, provider_ref) values(?, '100GB', 'card', 12, ?, 'approved', 0, 'BRL', 'ebanx', ?)",
                    args![checkout, charged, format!("pr_{checkout}")],
                )
                .await
                .unwrap();
            ctl.client
                .execute(
                    "insert into payment_events(id, at, checkout_id, kind, amount_cents) values(?, ?, ?, 'paid', ?)",
                    args![id, DAY, checkout, charged],
                )
                .await
                .unwrap();
            ctl.client
                .execute(
                    "insert into payment_fx(event_id, currency, charged_cents) values(?, 'BRL', ?)",
                    args![id, charged],
                )
                .await
                .unwrap();
            ctl.client
                .execute(
                    "insert into provider_objects(provider, object_id, checkout_id, day) values('ebanx', ?, ?, 0)",
                    args![hash, checkout],
                )
                .await
                .unwrap();
        }
        let a = import_settlement(&ctl, "ebanx", &report, true, false)
            .await
            .unwrap();
        assert_eq!(
            eur_of(&ctl, 1).await,
            None,
            "the implausible row was written: {a:?}"
        );
        assert_eq!(
            eur_of(&ctl, 2).await,
            Some(5400),
            "the plausible row is written"
        );
        assert!(
            a.warnings
                .iter()
                .any(|w| w.contains("refused, not written") && w.contains("#1")),
            "{:?}",
            a.warnings
        );
        assert_eq!(a.result["refused"], 1, "{a:?}");
        // the report against the books: the refund and the chargeback rows have no event of ours
        let d = reconcile_doc(&ctl, "ebanx", &report).await.unwrap();
        assert_eq!(d.rows, 4, "{d:?}");
        assert_eq!(d.settled, 1, "the plausible row has its euros now: {d:?}");
        assert_eq!(d.to_import, 1, "the refused row still waits: {d:?}");
        assert_eq!(d.missing.len(), 2, "{d:?}");
        assert!(
            reconcile_text(&d).contains("the books lack"),
            "{}",
            reconcile_text(&d)
        );
    });
}

/// The vetting itself: a row far from the rate is refused, a near one passes, an event whose
/// charge is not on record is refused too (never written unchecked).
#[test]
fn vet_settlement_judges_every_row_against_the_events_charge() {
    let conv = CurrencyConverter::default();
    let mut charged = Charged::new();
    charged.insert(1, ("BRL".to_string(), 30_000));
    let (ok, refused) = vet_settlement(&[(1, 5_400)], &charged, &conv);
    assert_eq!((ok, refused.len()), (vec![(1, 5_400)], 0));
    let (ok, refused) = vet_settlement(&[(1, 30_000)], &charged, &conv);
    assert!(ok.is_empty() && refused.len() == 1, "{ok:?} {refused:?}");
    let (ok, refused) = vet_settlement(&[(9, 100)], &charged, &conv);
    assert!(
        ok.is_empty() && refused[0].contains("not on record"),
        "{refused:?}"
    );
}

/// MONEY2-12: `payments refund` of a payment that no provider took (cash by post) says where the
/// refund is booked now - the cash command - and not only "by hand".
#[test]
fn x_delta_money2_12_payments_refund_of_a_cash_payment_names_the_cash_command() {
    let dir = tempfile::tempdir().unwrap();
    super::super::schema::tests::with_db(dir.path(), "trial", |ctl| async move {
        ctl.apply_schema().await.unwrap();
        ctl.client
            .execute(
                "insert into checkouts(id, tier, method, months, amount_cents, status, created_at, currency) values('ck_cash', '100GB', 'cash', 12, 1188, 'approved', 0, 'EUR')",
                vec![],
            )
            .await
            .unwrap();
        ctl.client
            .execute(
                "insert into payment_events(id, at, checkout_id, kind, amount_cents) values(1, 86400, 'ck_cash', 'paid', 1188)",
                vec![],
            )
            .await
            .unwrap();
        let cfg = config::CtlConfig::default();
        let refused = refund(
            &cfg,
            &ctl,
            "trial",
            1,
            None,
            None,
            Said::Nothing,
            false,
            true,
            true,
        )
        .await
        .unwrap_err();
        assert!(
            format!("{refused:#}").contains("payments cash refund"),
            "{refused:#}"
        );
    });
}

/// X-DELTA-MONEY3-1 (the operator's half): the client asks a grant that ended by NotPaid again - once a
/// week, for 90 days after its end, and a Signed answer revives it (azul 1931539d5) - so a restore
/// after an app's look is no longer lost. The plan says so: an app that already got NotPaid asks again at its
/// next look when its period is due, and one whose grant ended longer than 90 days ago does not ask again. The old
/// sentence promised the months issued again and said nothing of the app that had stopped asking.
#[test]
fn x_delta_money3_1_the_restore_plan_says_when_an_app_that_got_notpaid_looks_again() {
    let dir = tempfile::tempdir().unwrap();
    super::super::schema::tests::with_db(dir.path(), "trial", |ctl| async move {
        ctl.apply_schema().await.unwrap();
        azlin_token::tax::ensure_tables(&ctl.client).await.unwrap();
        seed_card(
            &ctl,
            "ck_a",
            "reversed",
            Some(DAY),
            &[(1, "paid", 5999), (3, "chargeback", 5999)],
        )
        .await;
        let plan = restore(&ctl, 3, None, true, true).await.unwrap();
        let step = plan
            .steps
            .iter()
            .find(|s| s.contains("approved again"))
            .unwrap_or_else(|| panic!("{plan:?}"));
        assert!(
            step.contains("the months not issued yet are issued again"),
            "{step}"
        );
        // X-DELTA-MONEY7-1: the weekly ask is made at the drive's daily look and only when its period is due, so "within a
        // week of the restore" was true of a drive whose period is due alone
        assert!(
            step.contains("already got NotPaid")
                && step.contains("asks again at its next look when its period is due")
                && !step.contains("within a week"),
            "{step}"
        );
        assert!(
            step.contains("once a week for 90 days after the grant ended")
                && step.contains("Signed answer revives the grant and gets its months"),
            "{step}"
        );
        // a build from before the revival ended that grant for good, and so does an app whose grant ended longer than 90 days ago
        assert!(
            step.contains("an older build ended that grant for good")
                && step.contains("does not ask again"),
            "{step}"
        );
    });
}
