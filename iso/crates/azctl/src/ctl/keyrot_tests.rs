//! The pure parts of KEYROT16 (iso/STATUS.md §4.4 "Generations", D50): token-master
//! generation states, the rotation plan, the admin-token rotation's decisions (never lose both
//! tokens), payment events and authority requests. No Turso, no network.

use azlin_proto::master::{GenerationRow, MasterKey, DEFAULT_OVERLAP_SECS};
use serde_json::json;

use super::authority::{self, RequestRow};
use super::node_admin::{self, AfterPost, Resume};
use super::payments::{self, EventRow, MandateRow};
use super::secrets;

const T: i64 = 1_759_900_000;
const HOUR: i64 = 3600;
const DAY: i64 = 86_400;

fn m(gen: u32, fill: u8) -> MasterKey {
    MasterKey::new(gen, [fill; 32])
}

// ---- token-master generations ---------------------------------------------------------------------

#[test]
fn the_newest_generation_is_active_and_the_one_before_retires_after_the_overlap() {
    let (g0, g1) = (m(0, 1), m(1, 2));
    let rows = vec![
        GenerationRow::root(&g0, T - DAY),
        GenerationRow::vouched(&g0, &g1, T),
    ];
    let now = T + HOUR;
    let s = secrets::generation_states(&rows, now, DEFAULT_OVERLAP_SECS.to_i64());
    assert_eq!(s.len(), 2);
    assert_eq!((s[0].gen, s[0].state.as_str()), (0, "retiring"));
    assert_eq!(s[0].retires_at, Some(T + DEFAULT_OVERLAP_SECS.to_i64()));
    assert_eq!(s[0].vouch_ok, None, "a root has no vouch");
    assert_eq!((s[1].gen, s[1].state.as_str()), (1, "active"));
    assert_eq!((s[1].vouched_by, s[1].vouch_ok), (Some(0), Some(true)));
    assert_eq!(s[1].retires_at, None);
    assert_eq!(s[1].key_id.len(), 8);
    let later = T + DEFAULT_OVERLAP_SECS.to_i64() + 1;
    let s = secrets::generation_states(&rows, later, DEFAULT_OVERLAP_SECS.to_i64());
    assert_eq!(s[0].state, "retired");
}

#[test]
fn a_generation_nobody_with_the_master_vouched_for_is_shown_as_refused() {
    let (g0, g1) = (m(0, 1), m(1, 2));
    let rows = vec![
        GenerationRow::root(&g0, T - DAY),
        GenerationRow::vouched(&g0, &g1, T),
        GenerationRow::vouched(&m(1, 66), &m(2, 67), T + 60),
    ];
    let s = secrets::generation_states(&rows, T + HOUR, DEFAULT_OVERLAP_SECS.to_i64());
    assert_eq!(s[2].state, "refused");
    assert_eq!(s[2].vouch_ok, Some(false));
    assert_eq!(s[1].state, "active", "the forged one does not supersede");
}

#[test]
fn a_rows_epoch_word_splits_into_the_epoch_and_the_generation() {
    let words = vec![9, (1 << 20) | 9, (1 << 20) | 10, 10];
    let (epochs, gens) = secrets::epochs_and_generations(&words);
    assert_eq!(epochs, vec![9, 10]);
    assert_eq!(gens, vec![0, 1]);
}

#[test]
fn the_rotation_gives_the_token_server_the_new_master_before_anything_trusts_it() {
    let plan = secrets::rotation_plan(&secrets::RotationFacts {
        env: "trial",
        dev: false,
        from_gen: 0,
        blocks: vec!["b1".into(), "b2".into()],
        epochs: vec![9, 10],
        access_keys: 3,
        pending: None,
        transition: true,
        dry_run: true,
    });
    assert!(plan.dry_run && plan.is_destructive() && !plan.done);
    assert_eq!(plan.action, "secrets rotate");
    let d = &plan.details;
    assert_eq!(d["generation"], json!({"from": 0, "to": 1}));
    assert_eq!(d["epochs"], json!([9, 10]));
    assert_eq!(d["blocks"], json!(["b1", "b2"]));
    assert_eq!(d["access_keys"], 3);
    assert_eq!(d["overlap_secs"], DEFAULT_OVERLAP_SECS.to_i64());
    assert_eq!(d["token_server"], "push (secrets push token-server)");
    let at = |needle: &str| plan.steps.iter().position(|s| s.contains(needle));
    let push = at("secrets push token-server").expect("a push step");
    let activate = at("transaction").expect("an activation step");
    assert!(push < activate, "the token server first: {:?}", plan.steps);
    assert!(at("root").is_some(), "the transition publishes the root");
    // a token-server write that began before the activation carries the old generation: every row
    // is signed once more after it, while the old generation still works
    let again = at("sign every row again").expect("a second signing pass");
    assert!(activate < again, "after the activation: {:?}", plan.steps);
    let dev = secrets::rotation_plan(&secrets::RotationFacts {
        env: "dev",
        dev: true,
        from_gen: 1,
        blocks: vec!["b1".into()],
        epochs: vec![9, 10],
        access_keys: 0,
        pending: Some(2),
        transition: false,
        dry_run: true,
    });
    assert_eq!(dev.details["generation"], json!({"from": 1, "to": 2}));
    assert_eq!(dev.details["token_server"], "restart (dev)");
    let warned = dev.warnings.iter().any(|w| w.contains("unfinished"));
    assert!(warned, "{:?}", dev.warnings);
}

// ---- the admin-token rotation: never lose both tokens -----------------------------------------------

#[test]
fn a_node_that_took_the_new_token_promotes_it_and_one_that_refused_keeps_the_old() {
    assert_eq!(node_admin::after_post(Some(200), ""), AfterPost::Promote);
    for refused in [400, 401, 403, 404] {
        let a = node_admin::after_post(Some(refused), "no");
        assert!(matches!(a, AfterPost::DiscardNext(_)), "{refused}: {a:?}");
    }
}

/// K6 (TESTREVIEW27, K3-7): a 409 ("node.toml was not changed") may come after a write to
/// several ESPs that failed after the first: the booted ESP holds the new token's hash. Before the
/// fix every 409 but "may have written" discarded the new token, and the node booted with a token
/// stored nowhere. Every 409 keeps both now; the next run asks the node which one it takes.
#[test]
fn a_409_from_a_partial_esp_write_keeps_both_tokens() {
    for said in [
        r#"{"error":"node.toml was not changed: /boot/efi2: Input/output error"}"#,
        r#"{"error":"node.toml was not changed: fw_cfg"}"#,
        "",
    ] {
        let a = node_admin::after_post(Some(409), said);
        assert!(
            matches!(a, AfterPost::KeepBoth(_)),
            "K6: a 409 ({said}) discards the new token: {a:?}"
        );
    }
}

#[test]
fn an_answer_that_leaves_the_outcome_open_keeps_both_tokens() {
    for open in [None, Some(500), Some(502)] {
        let a = node_admin::after_post(open, "");
        assert!(matches!(a, AfterPost::KeepBoth(_)), "{open:?}: {a:?}");
    }
    let late = concat!(
        r#"{"error":"node.toml was not changed: init did not answer in time; "#,
        r#"it may have written node.toml"}"#
    );
    let a = node_admin::after_post(Some(409), late);
    assert!(matches!(a, AfterPost::KeepBoth(_)), "{a:?}");
}

#[test]
fn an_interrupted_rotation_is_finished_by_asking_the_node_which_token_it_takes() {
    assert_eq!(node_admin::resume(true, false), Resume::Current);
    assert_eq!(node_admin::resume(false, true), Resume::Pending);
    assert_eq!(node_admin::resume(true, true), Resume::Current);
    assert_eq!(node_admin::resume(false, false), Resume::Neither);
    let a = node_admin::new_token();
    let b = node_admin::new_token();
    assert!(a.len() >= 32 && a != b);
}

// ---- payment events -----------------------------------------------------------------------------------

fn event(id: i64, kind: &str, action: Option<&str>, at: i64) -> EventRow {
    EventRow {
        id,
        at,
        checkout_id: format!("ck_{id}"),
        kind: kind.into(),
        amount_cents: 499,
        currency: "EUR".into(),
        vat_country: Some("DE".into()),
        provider_ref: None,
        reason: None,
        action: action.map(String::from),
        open: payments::is_open(kind, action),
        tier: Some("1TB".into()),
        method: Some("sepa".into()),
        mandate_ref: Some("MD1".into()),
        checkout_status: Some("reversed".into()),
    }
}

/// ARCH27 K8-13: `payments` showed every amount as euros (a zloty refund as EUR 21.50, a yen
/// chargeback of 1000 as EUR 10.00) and added them all into the euros reversed. An amount is shown
/// in its checkout's currency now, and the reversals are summed per currency.
#[test]
fn k8_13_a_reversal_in_zloty_is_shown_and_summed_in_zloty_not_as_euros() {
    let pln = EventRow {
        currency: "PLN".into(),
        amount_cents: 2150,
        ..event(9, "refund", None, 300)
    };
    let jpy = EventRow {
        currency: "JPY".into(),
        amount_cents: 1000,
        ..event(10, "chargeback", None, 400)
    };
    let events = vec![event(1, "chargeback", None, 100), pln, jpy];
    let s = payments::summary(&events);
    assert_eq!(s.reversals, 3);
    assert_eq!(s.reversed_cents, 499, "the euros alone");
    let shown: Vec<String> = s
        .reversed
        .iter()
        .map(azlin_tax::money::Money::text)
        .collect();
    assert_eq!(shown, ["EUR 4.99", "JPY 1000", "PLN 21.50"]);
    let doc = payments::ListDoc {
        all: true,
        kind: None,
        days: azlin_proto::units::Days::new(90),
        total: events.len() as i64,
        events,
        summary: s,
        truncated: false,
    };
    let text = payments::list_text(&doc);
    assert!(
        text.contains("PLN 21.50") && text.contains("JPY 1000"),
        "{text}"
    );
    assert!(
        !text.contains("EUR 21.50") && !text.contains("EUR 10.00"),
        "{text}"
    );
    assert_eq!(
        payments::money(-50, "eur"),
        "EUR -0.50",
        "a reversal's sign"
    );
}

/// TESTREVIEW27 (report 6, MAJOR on 1945ca38): the K8-13 test above built its `EventRow`s with the
/// currency already in them, so the read half never ran: `c.currency as currency` in the event
/// query and `currency_of` on the checkout. Here `payments list` and `payments show` read a
/// control database holding a zloty checkout with two refunds and an old checkout without the
/// column's value (euros): each amount comes back in its own currency, and the reversals are
/// summed once per currency.
#[test]
fn k8_13_payments_list_reads_each_events_currency_from_its_checkout() {
    let dir = tempfile::tempdir().unwrap();
    super::schema::tests::with_db(dir.path(), "trial", |ctl| async move {
        ctl.apply_schema().await.unwrap();
        let at = azlin_proto::time::day_start(azinit::util::now());
        for (id, currency) in [("ck_pl", Some("pln")), ("ck_old", None)] {
            ctl.client
                .execute(
                    "insert into checkouts (id, tier, method, months, amount_cents, status, created_at, currency) \
                     values (?, '1TB', 'card', 1, 9900, 'reversed', ?, ?)",
                    azlin_proto::args![id, at, currency],
                )
                .await
                .unwrap();
        }
        for (id, ck, kind, cents) in [
            (1i64, "ck_pl", "refund", 2150i64),
            (2, "ck_pl", "refund", 350),
            (3, "ck_old", "chargeback", 499),
        ] {
            ctl.client
                .execute(
                    "insert into payment_events (id, at, checkout_id, kind, amount_cents) values (?, ?, ?, ?, ?)",
                    azlin_proto::args![id, at, ck, kind, cents],
                )
                .await
                .unwrap();
        }
        let doc = payments::list_doc(&ctl, false, None, azlin_proto::units::Days::new(90))
            .await
            .unwrap();
        let read: Vec<(i64, &str)> = doc
            .events
            .iter()
            .map(|e| (e.id, e.currency.as_str()))
            .collect();
        assert_eq!(read, [(3, "EUR"), (2, "PLN"), (1, "PLN")], "{read:?}");
        let sums: Vec<String> = doc
            .summary
            .reversed
            .iter()
            .map(azlin_tax::money::Money::text)
            .collect();
        assert_eq!(sums, ["EUR 4.99", "PLN 25.00"], "one sum per currency");
        assert_eq!(doc.summary.reversed_cents, 499, "the euros alone");
        let text = payments::list_text(&doc);
        assert!(
            text.contains("PLN 21.50") && text.contains("EUR 4.99"),
            "{text}"
        );
        assert!(!text.contains("EUR 21.50"), "{text}");

        let shown = payments::show_doc(&ctl, 1).await.unwrap();
        assert_eq!(shown.event.currency, "PLN");
        assert_eq!(
            shown.checkout.as_ref().map(|c| c.currency.as_str()),
            Some("PLN"),
            "the checkout's own currency, read by currency_of"
        );
        assert!(payments::show_text(&shown).contains("PLN 21.50"));
        let old = payments::show_doc(&ctl, 3).await.unwrap();
        assert_eq!(
            old.checkout.map(|c| c.currency),
            Some("EUR".to_string()),
            "a checkout from before the column is in euros"
        );
    });
}

#[test]
fn a_reversal_without_an_action_is_open_and_a_payment_never_is() {
    assert!(payments::is_open("chargeback", None));
    assert!(payments::is_open("sepa_return", Some("")));
    let accepted = Some(azlin_token::payments::ACCEPTED);
    assert!(!payments::is_open("chargeback", accepted));
    assert!(!payments::is_open("paid", None));
    assert!(!payments::is_open("declined", None));
}

#[test]
fn the_list_shows_open_reversals_first_then_the_newest_and_sums_them() {
    let mut events = vec![
        event(1, "chargeback", Some("accepted"), T - 3 * DAY),
        event(2, "paid", None, T - DAY),
        event(3, "sepa_return", None, T - 2 * DAY),
        event(4, "refund", None, T - HOUR),
    ];
    payments::sort_events(&mut events);
    let ids: Vec<i64> = events.iter().map(|e| e.id).collect();
    assert_eq!(ids, vec![4, 3, 2, 1]);
    let s = payments::summary(&events);
    assert_eq!((s.open, s.reversals, s.reversed_cents), (2, 3, 3 * 499));
}

#[test]
fn the_actions_offered_are_the_plans_accept_the_loss_or_stop_the_mandate() {
    let open = event(3, "sepa_return", None, T);
    let free = MandateRow {
        reference: "MD1".into(),
        checkouts: 2,
        reversals: 1,
        stopped: false,
    };
    assert_eq!(
        payments::actions_for(&open, Some(&free)),
        vec!["accept".to_string(), "stop-mandate".to_string()]
    );
    let stopped = MandateRow {
        stopped: true,
        ..free.clone()
    };
    let only_accept = payments::actions_for(&open, Some(&stopped));
    assert_eq!(only_accept, vec!["accept".to_string()]);
    let done = event(1, "chargeback", Some("accepted"), T);
    let only_stop = payments::actions_for(&done, Some(&free));
    assert_eq!(only_stop, vec!["stop-mandate".to_string()]);
    let nothing = payments::actions_for(&done, None);
    assert!(nothing.is_empty(), "no mandate, nothing open");
    let paid = event(2, "paid", None, T);
    let none = payments::actions_for(&paid, Some(&free));
    assert!(none.is_empty(), "no refund, no lock");
    let notes = payments::notes().join(" ");
    assert!(notes.contains("D37") && notes.contains("§18.2"), "{notes}");
}

// ---- authority requests ---------------------------------------------------------------------------------

#[test]
fn a_request_is_open_overdue_or_answered_with_the_whole_days_left() {
    let at = |responded, deadline| authority::status_of(responded, deadline, T);
    assert_eq!(at(None, None), ("open", None));
    assert_eq!(at(None, Some(T + 3 * DAY + 5)), ("open", Some(3)));
    assert_eq!(at(None, Some(T - 1)), ("overdue", Some(-1)));
    assert_eq!(at(None, Some(T - 2 * DAY)), ("overdue", Some(-2)));
    assert_eq!(at(Some(T), Some(T - DAY)), ("answered", None));
}

#[test]
fn a_deadline_is_a_date_an_rfc3339_time_or_unix_seconds() {
    let end_of_day = azlin_proto::time::parse_iso("2026-10-20T23:59:59Z");
    assert_eq!(authority::parse_when("2026-10-20"), end_of_day);
    let exact = azlin_proto::time::parse_iso("2026-10-20T12:00:00Z");
    assert_eq!(authority::parse_when("2026-10-20T12:00:00Z"), exact);
    assert_eq!(authority::parse_when("1760000000"), Some(1_760_000_000));
    assert_eq!(authority::parse_when("next week"), None);
}

#[test]
fn the_scope_names_drives_buckets_and_links() {
    let ids = authority::scope_ids("d_abc, d-abc  lnk123\nd_def");
    assert_eq!(
        ids,
        vec![
            ("d_abc".to_string(), "drive"),
            ("d-abc".to_string(), "bucket"),
            ("lnk123".to_string(), "link"),
            ("d_def".to_string(), "drive"),
        ]
    );
    assert!(authority::scope_ids("  ,  ").is_empty());
}

fn request(gag: bool, deadline: Option<i64>, responded: Option<i64>) -> RequestRow {
    let (status, days_left) = authority::status_of(responded, deadline, T);
    RequestRow {
        id: 1,
        received_at: T - DAY,
        authority: "LKA Berlin".into(),
        legal_basis: "§ 100j StPO".into(),
        scope: "d_x".into(),
        deadline,
        gag_order: gag,
        decision: None,
        provided: None,
        responded_at: responded,
        notes: None,
        status: status.into(),
        days_left,
    }
}

#[test]
fn the_legal_notes_say_what_the_plan_says_and_warn_of_a_gag_order_and_a_missed_deadline() {
    let plain = authority::notes(&request(false, None, None)).join(" ");
    assert!(plain.contains("§18.2") && plain.contains("D41"), "{plain}");
    assert!(plain.contains("court order"), "no early purge: {plain}");
    assert!(!plain.contains("gag order"), "{plain}");
    let gagged = authority::notes(&request(true, Some(T - DAY), None)).join(" ");
    assert!(gagged.contains("gag order"), "{gagged}");
    assert!(gagged.contains("deadline passed"), "{gagged}");
}

/// X-DELTA-OPS-CMD-32: the plan of a token-master rotation names the key it retires (the old code
/// set `destructive` by hand and listed no target, so the confirm said nothing about what goes).
#[test]
fn x_delta_ops_cmd_32_the_rotation_plan_names_the_master_it_retires() {
    use super::target::TargetKind;
    let plan = secrets::rotation_plan(&secrets::RotationFacts {
        env: "trial",
        dev: false,
        from_gen: 4,
        blocks: vec!["b1".into()],
        epochs: vec![9, 10],
        access_keys: 0,
        pending: None,
        transition: false,
        dry_run: true,
    });
    assert!(plan.is_destructive(), "{plan:?}");
    assert_eq!(plan.targets().len(), 1, "{:?}", plan.targets());
    assert_eq!(plan.targets()[0].kind, TargetKind::Key);
    let words = &plan.targets()[0].words;
    assert!(
        words.contains("trial") && words.contains("generation 4") && words.contains("generation 5"),
        "{words}"
    );
}
