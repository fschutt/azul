//! The operator's side of prices: a plan names the version a draft would get, what changes for
//! new customers, the margins by fill and stage and the issuer keys new tiers need; a change for
//! existing customers needs its notice; the report is one offline page.

use std::collections::BTreeSet;

use azlin_proto::ladder::{self, LadderParams};
use azlin_proto::placement::fixture;
use azlin_proto::prices::{self, Book, Ladder, Sold, SoldTier};

use super::prices::*;

const T0: i64 = 1_791_255_600; // 2026-10-06T03:00:00Z
const DAY: i64 = 86_400;
const TB: u64 = 1_000_000_000_000;

fn decided(version: u64, from: i64) -> Ladder {
    let mut l = prices::seed("decided").expect("seed");
    l.version = version;
    l.active_from = Some(from);
    l
}

/// The book of `ladders`, each signed with one key.
fn book(ladders: &[Ladder]) -> Book {
    let key = fixture::map_key(0);
    let trust = azlin_proto::placement::sign::key_trust(
        Some(&key.issuer()),
        &[],
        &[fixture::vouched(&key, 0)],
    );
    let rows: Vec<_> = ladders
        .iter()
        .map(|l| prices::sign_ladder(&key, l, 0).expect("signs"))
        .collect();
    let (b, refused) = Book::from_rows(&trust, &rows, &[], T0);
    assert!(refused.is_empty(), "{refused:?}");
    b
}

fn draft(name: &str) -> Draft {
    Draft {
        ladder: prices::seed(name).expect("seed"),
        params: None,
        competitors_version: None,
    }
}

#[test]
fn a_date_or_now_reads_as_a_time() {
    assert_eq!(when("now", T0).expect("now"), T0);
    assert_eq!(
        when("2026-11-01", T0).expect("a day"),
        azlin_proto::time::parse_iso("2026-11-01T00:00:00Z").expect("iso")
    );
    assert_eq!(
        when("2026-11-01T12:00:00Z", T0).expect("a time"),
        azlin_proto::time::parse_iso("2026-11-01T12:00:00Z").expect("iso")
    );
    assert!(when("next tuesday", T0).is_err());
}

#[test]
fn the_plan_of_a_draft_names_its_version_its_changes_and_the_keys_new_tiers_need() {
    let b = book(&[decided(1, 0)]);
    let keys: BTreeSet<String> = [
        "100GB", "200GB", "500GB", "1TB", "2TB", "5TB", "10TB", "20TB",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    let p = plan_doc(
        "default",
        &draft("default"),
        &b,
        &[],
        &MapCapacity::NoMap,
        &Sold::default(),
        &keys,
        2026,
        T0,
        T0,
    );
    assert!(p.ok, "{:?}", p.error);
    assert_eq!(p.version, 2);
    assert_eq!(p.against, Some(1));
    assert_eq!(p.ladder.active_from, Some(T0));
    assert_eq!(p.new_tiers, ["50GB", "3TB", "6TB", "12TB"]);
    assert_eq!(p.missing_issuer_keys, ["50GB", "3TB", "6TB", "12TB"]);
    let change = |id: &str| {
        p.tiers
            .iter()
            .find(|t| t.id == id)
            .map(|t| t.change.clone())
            .unwrap_or_default()
    };
    assert_eq!(change("1TB"), "dearer");
    assert_eq!(change("20TB"), "cheaper");
    assert_eq!(change("50GB"), "new");
    assert!(
        p.warnings.iter().any(|w| w.contains("new customers only")),
        "{:?}",
        p.warnings
    );
}

#[test]
fn a_plan_warns_about_tiers_that_lose_money_at_full_fill_and_tiers_that_do_not_fit() {
    let b = book(&[decided(1, 0)]);
    let map = {
        let mut m = fixture::first("eu1", azlin_proto::placement::map::Rule::ONE_SERVER, 0);
        m.dcs.push(azlin_proto::placement::map::Dc {
            id: 1,
            name: "ams1".into(),
            metro: "ams".into(),
        });
        m.servers.push(azlin_proto::placement::map::Server {
            id: 1,
            dc: 1,
            name: "s1".into(),
            sign_pubkey: "c2lnbg==".into(),
            cluster_addr: "10.0.0.1:7000".into(),
            ..fixture::server(1, 1)
        });
        for id in 1..=12 {
            m.disks.push(azlin_proto::placement::map::Disk {
                id,
                server: 1,
                tag: format!("t{id}"),
                capacity_gb: 16_000,
                state: azlin_proto::placement::map::DiskState::In,
                weight_milli: 1000,
            });
        }
        m
    };
    let cap = prices::capacity_of(&map);
    let mut sold = Sold::default();
    sold.tiers.insert(
        "1TB".into(),
        SoldTier {
            drives: 110,
            quota_bytes: 110 * TB,
        },
    );
    let keys = BTreeSet::new();
    let p = plan_doc(
        "default",
        &draft("default"),
        &b,
        &[],
        &MapCapacity::Known(cap),
        &sold,
        &keys,
        2026,
        T0,
        T0,
    );
    let lossy = p
        .warnings
        .iter()
        .any(|w| w.contains("10TB") && w.contains("100 % fill"));
    assert!(lossy, "{:?}", p.warnings);
    assert_eq!(p.closed, ["20TB"], "20 TB does not fit 18 TB left");
}

#[test]
fn the_margins_cover_four_fills_on_every_stage() {
    let l = decided(1, 0);
    let m = tier_margins(&l, &LadderParams::default());
    assert_eq!(m.len(), l.tiers.len());
    let one = m.iter().find(|t| t.tier == "1TB").expect("1TB");
    assert_eq!(one.stages.len(), ladder::STAGES.len());
    let stage0 = &one.stages[0];
    assert_eq!(stage0.stage, "0");
    let fills: Vec<u32> = stage0.fills.iter().map(|f| f.fill_permille).collect();
    assert_eq!(fills, FILLS);
    let at30 = stage0
        .fills
        .iter()
        .find(|f| f.fill_permille == 300)
        .expect("30 %");
    let want = ladder::margin(
        1000,
        5999,
        ladder::Period::Year,
        300,
        675,
        &LadderParams::default(),
    );
    assert_eq!(at30.year, want);
}

#[test]
fn a_change_that_costs_customers_more_needs_its_notice() {
    let v2 = {
        let mut l = decided(2, T0);
        if let Some(t) = l.tiers.iter_mut().find(|t| t.id == "1TB") {
            t.prices.insert(
                "EUR".into(),
                prices::TierPrice {
                    month_cents: 699,
                    year_cents: 6999,
                },
            );
        }
        l
    };
    let b = book(&[decided(1, 0), v2]);
    let short = schedule_plan(&b, &[], 1, 2, &[], T0, T0 + 30 * DAY, "", T0);
    assert!(short.is_err(), "30 days is too short");
    let ok = schedule_plan(
        &b,
        &[],
        1,
        2,
        &[],
        T0,
        T0 + prices::NOTICE_DAYS.to_i64() * DAY,
        "",
        T0,
    )
    .expect("two months");
    assert_eq!(ok.id, 1);
    assert_eq!((ok.from_version, ok.to_version), (1, 2));
    assert!(
        schedule_plan(&b, &[], 1, 9, &[], T0, T0 + 90 * DAY, "", T0).is_err(),
        "no version 9"
    );
    assert!(
        schedule_plan(&b, &[], 1, 2, &[], T0 - DAY, T0 + 90 * DAY, "", T0).is_err(),
        "an announcement is not dated back"
    );
}

// ---- the prices in other currencies, frozen when a version is signed ----

use azul_pay_methods::currency::{CurrencyConverter, ECB_DATE};

fn keys_all() -> BTreeSet<String> {
    [
        "100GB", "200GB", "500GB", "1TB", "2TB", "5TB", "10TB", "20TB",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect()
}

fn plan_of_decided() -> PlanDoc {
    let b = book(&[decided(1, 0)]);
    plan_doc(
        "decided",
        &draft("decided"),
        &b,
        &[],
        &MapCapacity::NoMap,
        &Sold::default(),
        &keys_all(),
        2026,
        T0,
        T0,
    )
}

#[test]
fn a_plan_freezes_the_euro_rows_into_the_named_currencies_at_the_given_rates() {
    let currencies = vec!["PLN".to_string(), "CHF".to_string()];
    let p = frozen_plan(
        plan_of_decided(),
        &CurrencyConverter::default(),
        &currencies,
    );
    assert!(p.ok, "{:?}", p.error);
    let pln = p
        .ladder
        .tier("1TB")
        .and_then(|t| t.price("PLN"))
        .cloned()
        .expect("zloty");
    assert_eq!((pln.month_cents, pln.year_cents), (2599, 26_199));
    let lines: Vec<&str> = p.rates.iter().map(|r| r.currency.as_str()).collect();
    assert_eq!(lines, ["CHF", "PLN"]);
    let r = p.rates.iter().find(|r| r.currency == "PLN").expect("PLN");
    assert_eq!(
        (r.per_eur.as_str(), r.date.as_str()),
        ("4.370000", ECB_DATE)
    );
    assert!(
        p.warnings
            .iter()
            .any(|w| w.contains(ECB_DATE) && w.contains("prices rates")),
        "{:?}",
        p.warnings
    );
    assert!(
        plan_text(&p).contains("PLN"),
        "the plan shows the frozen currencies"
    );
}

#[test]
fn a_currency_without_a_rate_refuses_the_plan() {
    let p = frozen_plan(
        plan_of_decided(),
        &CurrencyConverter::default(),
        &["XYZ".to_string()],
    );
    assert!(!p.ok);
    assert!(
        p.error.as_deref().is_some_and(|e| e.contains("XYZ")),
        "{:?}",
        p.error
    );
}

#[test]
fn the_currencies_to_freeze_are_all_none_or_a_list() {
    let conv = CurrencyConverter::default();
    let all = currencies_of(None, &conv).expect("all");
    for c in ["PLN", "CHF", "SEK", "JPY", "BRL", "INR"] {
        assert!(all.iter().any(|x| x == c), "{c}: {all:?}");
    }
    assert!(
        !all.iter().any(|x| x == "EUR"),
        "the ladder's own currency is no frozen row"
    );
    assert_eq!(currencies_of(Some("all"), &conv).expect("all"), all);
    assert!(currencies_of(Some("none"), &conv).expect("none").is_empty());
    assert_eq!(
        currencies_of(Some("pln, CHF"), &conv).expect("list"),
        ["PLN", "CHF"]
    );
    assert!(
        currencies_of(Some("PL"), &conv).is_err(),
        "not a currency code"
    );
    assert!(
        currencies_of(Some("XYZ"), &conv).is_err(),
        "a currency without a rate"
    );
}

#[test]
fn a_rate_the_operator_types_reads_as_exact_millionths() {
    assert_eq!(
        rate_arg("PLN=4.37").expect("rate"),
        ("PLN".to_string(), 4_370_000)
    );
    assert_eq!(
        rate_arg("jpy=177.82").expect("rate"),
        ("JPY".to_string(), 177_820_000)
    );
    for bad in [
        "PLN=4,37", "PLN=", "PLN", "PLN=-1", "PLN=0", "PLN=1e3", "EUR=1.1",
    ] {
        assert!(rate_arg(bad).is_err(), "{bad}");
    }
}

#[test]
fn the_operator_s_stored_rates_replace_the_built_in_ones() {
    let stored = vec![StoredRate {
        currency: "PLN".into(),
        per_eur_micro: 4_500_000,
        date: "2026-11-02".into(),
        source: "ECB euro foreign exchange reference rates".into(),
    }];
    let conv = converter_with(&stored).expect("converter");
    assert_eq!(conv.rate("PLN").map(|r| r.per_eur_micro), Some(4_500_000));
    assert_eq!(
        conv.rate("CHF").map(|r| r.date.as_str()),
        Some(ECB_DATE),
        "the others stay built in"
    );
    let bad = vec![StoredRate {
        per_eur_micro: 0,
        ..stored[0].clone()
    }];
    assert!(
        converter_with(&bad).is_err(),
        "a broken stored rate is an error, never skipped"
    );
}

/// TESTREVIEW27 (prices_tests.rs:99): `prices apply` signs the draft its plan showed, or nothing.
/// A draft edited after the plan was confirmed is refused before anything is signed; the plan
/// names the draft's fingerprint for the confirmed run to carry.
#[test]
fn prices_apply_signs_the_planned_draft() {
    let dir = tempfile::tempdir().unwrap();
    let master = azlin_proto::master::MasterKey::new(0, [3; 32]);
    let vars = [("AZLIN_SECRET_TRIAL_TOKEN_MASTER", master.entry())];
    super::schema::tests::with_db_vars(dir.path(), "trial", &vars, |ctl| async move {
        ctl.apply_schema().await.unwrap();
        let cfg = super::config::CtlConfig::default();
        super::prices::draft_seed(&ctl, false, true).await.unwrap();
        let planned = super::prices::draft(&ctl, "decided").await.unwrap();
        let shown = super::prices::draft_hash(&planned);
        // the draft edited after the plan
        let mut edited = planned.clone();
        edited.competitors_version = Some(planned.competitors_version.unwrap_or(0) + 1);
        let body = serde_json::to_string(&edited).unwrap();
        ctl.client
            .execute(
                "update price_drafts set body = ? where name = 'decided'",
                azlin_proto::args![body],
            )
            .await
            .unwrap();
        assert_ne!(
            super::prices::draft_hash(&super::prices::draft(&ctl, "decided").await.unwrap()),
            shown
        );
        let run = super::prices::apply(
            &cfg,
            &ctl,
            "trial",
            "decided",
            None,
            None,
            None,
            true,
            false,
            Some(&shown),
        )
        .await;
        let why = run.err().map(|e| format!("{e:#}")).unwrap_or_default();
        assert!(why.contains("changed after it was previewed"), "{why}");
        // counted, not taken for none when the count fails (TESTREVIEW27 prices_tests.rs:458)
        let signed = ctl
            .client
            .query("select count(*) as n from price_ladders", vec![])
            .await
            .expect("the ladders are counted");
        let n = signed.first().map(|r| r.i64("n"));
        assert_eq!(n, Some(0), "nothing signed");
        // the plan of the draft as it is now names its fingerprint, or is refused for another
        // reason than the draft
        match super::prices::apply(
            &cfg, &ctl, "trial", "decided", None, None, None, true, true, None,
        )
        .await
        {
            Ok(plan) => assert_eq!(
                plan.details["draft_hash"],
                serde_json::json!(super::prices::draft_hash(&edited)),
                "{}",
                plan.details
            ),
            Err(e) => {
                let e = format!("{e:#}");
                assert!(!e.contains("changed after it was previewed"), "{e}");
            }
        }
    });
}

/// CHAOSBLOCK28 cli: `prices show` names the capacity also before the token server reported it
/// (no ladder active yet): the line was left out, which reads as nothing to say.
#[test]
fn prices_show_names_a_capacity_not_reported_yet() {
    let doc = ShowDoc {
        active: None,
        versions: vec![],
        changes: vec![],
        scheduled: vec![],
        refused: vec![],
        drafts: vec![],
        capacity: None,
        capacity_at: None,
        margins: vec![],
        missing_issuer_keys: vec![],
        year: 2026,
        open_decisions: vec![],
    };
    assert!(
        show_text(&doc).contains("capacity: not reported yet"),
        "{}",
        show_text(&doc)
    );
    let reported = ShowDoc {
        capacity: Some(
            serde_json::json!({"sold_bytes": 1_000_000_000_000u64, "limit_bytes": 2_000_000_000_000u64, "used_permille": 500}),
        ),
        ..doc
    };
    assert!(
        show_text(&reported).contains("capacity: 1.0 TB of 2.0 TB sold"),
        "{}",
        show_text(&reported)
    );
}

// ---- the issuer keys of an applied ladder, the stored rates, the positive path of apply -------

/// The draft `decided`, seeded, and its hash as the plan names it.
async fn seeded(ctl: &super::control::Ctl) -> (Draft, String) {
    ctl.apply_schema().await.unwrap();
    draft_seed(ctl, false, true).await.unwrap();
    let d = super::prices::draft(ctl, "decided").await.unwrap();
    let hash = draft_hash(&d);
    (d, hash)
}

/// Makes the map key of `trial` on this computer, with a root key that the test holds.
async fn trial_key(ctl: &super::control::Ctl) {
    use super::map::{key_init_with, Root};
    key_init_with(ctl, "trial", Root::Open(&fixture::root()))
        .await
        .expect("the key");
}

/// Somebody had stolen the map key and left price list 2 in the database. The key is replaced, and nobody takes the list any more, but it
/// holds the number 2. The operator's next list gets 3, and the plan says why.
#[test]
fn the_next_list_passes_over_a_number_that_a_bad_row_holds() {
    let dir = tempfile::tempdir().unwrap();
    super::schema::tests::with_db(dir.path(), "dev", |ctl| async move {
        let (_, hash) = seeded(&ctl).await;
        let cfg = super::config::CtlConfig::default();
        let sell = |dry_run: bool| {
            let planned = Some(hash.as_str());
            apply(
                &cfg, &ctl, "dev", "decided", None, None, None, true, dry_run, planned,
            )
        };
        sell(false).await.expect("list 1");
        let his = fixture::map_key_of(&fixture::root_of(2), 0, 5);
        let his = prices::sign_ladder(&his, &decided(2, 0), 0).unwrap();
        ctl.client
            .execute(
                "insert into price_ladders(version, body, hash, key_gen, sig, created_at) values(2, ?, ?, 0, ?, 0)",
                azlin_proto::args![his.body, his.hash, his.sig],
            )
            .await
            .unwrap();
        let plan = sell(true).await.expect("a plan");
        let said = plan.text();
        assert!(said.contains("price_ladders:2 does not count"), "{said}");
        let done = sell(false).await.expect("list 3");
        assert_eq!(done.result["version"], 3);
    });
}

/// REVIEW28 C6-TS3: the positive path of `prices apply`, which the refusal test never ran: the
/// right hash signs the draft as version 1 and stores it; with its issuer keys served there is no
/// key step, and a dev server reads its state itself.
#[test]
fn c6_ts3_apply_signs_the_planned_draft_and_stores_it() {
    let dir = tempfile::tempdir().unwrap();
    super::schema::tests::with_db(dir.path(), "dev", |ctl| async move {
        let (d, hash) = seeded(&ctl).await;
        let year = azlin_proto::time::parts(azinit::util::now()).0;
        for tier in &d.ladder.tiers {
            let insert = "insert into issuer_keys(tier, year, pubkey_pem) values(?, ?, 'pem')";
            let row = azlin_proto::args![tier.id.clone(), year];
            ctl.client.execute(insert, row).await.unwrap();
        }
        let cfg = super::config::CtlConfig::default();
        let done = apply(
            &cfg,
            &ctl,
            "dev",
            "decided",
            None,
            None,
            None,
            true,
            false,
            Some(&hash),
        )
        .await
        .expect("the planned draft is applied");
        assert!(done.done, "{done:?}");
        assert_eq!(done.result["version"], 1);
        assert!(done.result["issuer_keys"].is_null(), "{}", done.result);
        assert!(
            done.result["next"].is_null(),
            "a dev server reads its own state"
        );
        let n = ctl
            .client
            .query("select count(*) as n from price_ladders", vec![])
            .await
            .unwrap();
        assert_eq!(
            n.first().map(|r| r.i64("n")),
            Some(1),
            "the ladder is stored"
        );
        // its tiers are the ones issuer keys are needed for from now on
        let ids = ladder_tier_ids(&ctl, "dev").await.unwrap();
        assert_eq!(ids.len(), d.ladder.tiers.len(), "{ids:?}");
    });
}

/// REVIEW28 C6-13: the issuer keys of a new tier were made after the ladder was stored, and a
/// failure there was only a field of the JSON; the text said "signed ... next: push". It is a
/// warning now, the result names it, and the command to run next is the keys'.
#[test]
fn c6_13_a_failed_key_step_is_said_where_the_operator_reads() {
    let dir = tempfile::tempdir().unwrap();
    // the dev environment has no token server state here: the key step cannot be made
    super::schema::tests::with_db(dir.path(), "dev", |ctl| async move {
        let (_, hash) = seeded(&ctl).await;
        let cfg = super::config::CtlConfig::default();
        let year = azlin_proto::time::parts(azinit::util::now()).0;
        let done = apply(
            &cfg,
            &ctl,
            "dev",
            "decided",
            None,
            None,
            None,
            true,
            false,
            Some(&hash),
        )
        .await
        .expect("the ladder is signed whatever the key step does");
        let warned = done
            .warnings
            .iter()
            .any(|w| w.contains("is signed and stored") && w.contains("could not be made"));
        assert!(warned, "{:?}", done.warnings);
        assert!(
            done.result["issuer_keys"]["error"].is_string(),
            "{}",
            done.result
        );
        assert_eq!(
            done.result["next"],
            format!("azctl secrets issuer-keys --year {year}")
        );
        let n = ctl
            .client
            .query("select count(*) as n from price_ladders", vec![])
            .await
            .unwrap();
        assert_eq!(
            n.first().map(|r| r.i64("n")),
            Some(1),
            "the ladder stays signed"
        );
    });
}

/// REVIEW28-delta MONEY-APPS-18: `prices apply` whose issuer keys could not be made wrote
/// "ISSUER KEYS NOT MADE" and exited 0, so `azctl prices apply && azctl secrets push token-server`
/// pushed without the new tier's key. The action is done in part: the document says `degraded`,
/// the text says "done in part" and the run exits 1.
#[test]
fn x_delta_money_apps_18_apply_with_issuer_keys_not_made_is_done_in_part() {
    let dir = tempfile::tempdir().unwrap();
    // the dev environment has no token server state here: the key step cannot be made
    super::schema::tests::with_db(dir.path(), "dev", |ctl| async move {
        let (_, hash) = seeded(&ctl).await;
        let cfg = super::config::CtlConfig::default();
        assert!(!super::out::degraded(), "setup: a run that is whole so far");
        let done = apply(
            &cfg,
            &ctl,
            "dev",
            "decided",
            None,
            None,
            None,
            true,
            false,
            Some(&hash),
        )
        .await
        .expect("the ladder is signed whatever the key step does");
        assert!(
            done.result["issuer_keys"]["error"].is_string(),
            "{}",
            done.result
        );
        assert!(done.degraded, "done in part: {done:?}");
        assert!(super::out::done_line(&done).contains("done in part"));
        assert_eq!(super::out::exit_for(0), 1, "the run exits 1");
    });
}

/// The control of the above: with its issuer keys served the apply is whole and the run exits 0.
#[test]
fn x_delta_money_apps_18_apply_with_its_issuer_keys_is_whole() {
    let dir = tempfile::tempdir().unwrap();
    super::schema::tests::with_db(dir.path(), "dev", |ctl| async move {
        let (d, hash) = seeded(&ctl).await;
        let year = azlin_proto::time::parts(azinit::util::now()).0;
        for tier in &d.ladder.tiers {
            let insert = "insert into issuer_keys(tier, year, pubkey_pem) values(?, ?, 'pem')";
            let row = azlin_proto::args![tier.id.clone(), year];
            ctl.client.execute(insert, row).await.unwrap();
        }
        let cfg = super::config::CtlConfig::default();
        let done = apply(
            &cfg,
            &ctl,
            "dev",
            "decided",
            None,
            None,
            None,
            true,
            false,
            Some(&hash),
        )
        .await
        .expect("applied");
        assert!(!done.degraded, "{done:?}");
        assert_eq!(super::out::exit_for(0), 0);
    });
}

#[test]
fn c6_13_what_to_run_after_apply_follows_what_happened() {
    assert_eq!(
        next_after_apply(false, true, 2026).as_deref(),
        Some("azctl secrets issuer-keys --year 2026"),
        "keys first when they could not be made"
    );
    assert_eq!(
        next_after_apply(false, false, 2026).as_deref(),
        Some("azctl secrets push token-server")
    );
    assert_eq!(
        next_after_apply(true, false, 2026),
        None,
        "a dev server reads its state"
    );
    let w = issuer_keys_warning(7, 2026, &["4TB".to_string(), "8TB".to_string()], "no state");
    for part in ["version 7", "2026", "4TB, 8TB", "no state", "not sold"] {
        assert!(w.contains(part), "{part}: {w}");
    }
}

/// REVIEW28 C6-13: a book that did not read was "nothing signed", so keys were made for the
/// seeds' tiers only and a tier of a signed ladder stayed without its key.
#[test]
fn c6_13_a_book_that_did_not_read_is_an_error_not_the_seeds_tiers() {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    let broken = Arc::new(AtomicBool::new(false));
    let flag = broken.clone();
    let fail: super::faulty_db_tests::Fail = Arc::new(move |body: &str| {
        flag.load(Ordering::SeqCst) && body.contains("from price_ladders")
    });
    let dir = tempfile::tempdir().unwrap();
    super::faulty_db_tests::with_faulty_db(dir.path(), "trial", &[], fail, |ctl| async move {
        ctl.apply_schema().await.unwrap();
        let seeds = ladder_tier_ids(&ctl, "trial")
            .await
            .expect("an empty book: the seeds' tiers");
        assert!(!seeds.is_empty());
        broken.store(true, Ordering::SeqCst);
        let err = ladder_tier_ids(&ctl, "trial")
            .await
            .expect_err("a book that did not read is an error");
        assert!(!format!("{err:#}").is_empty());
    });
}

/// REVIEW28-delta MONEY-APPS-19: `ladder_tier_ids` dropped the refusals of the book it read
/// (`let (b, _) = book(..)`), so a book whose signed ladders all fail the operator's key chain gave
/// the seeds' tiers - C6-13's failure for another cause: keys for the seeds' tiers, none for the
/// tiers of the ladders that are signed. The token server refuses the same rows. It is an error
/// naming the rows now; a book with one verified ladder beside a refused row still answers with
/// the verified ladder's tiers (the control), and an empty book still gives the seeds'.
#[test]
fn x_delta_money_apps_19_a_book_whose_ladders_all_fail_the_chain_is_an_error_not_the_seeds_tiers() {
    let dir = tempfile::tempdir().unwrap();
    super::schema::tests::with_db(dir.path(), "trial", |ctl| async move {
        ctl.apply_schema().await.unwrap();
        let seeds = ladder_tier_ids(&ctl, "trial").await.expect("an empty book");
        assert!(!seeds.is_empty());
        // a signed row nothing vouches for
        let row = "insert into price_ladders(version, body, hash, key_gen, sig, created_at) values(7, '{}', 'not-a-hash', 0, 'not-a-signature', 0)";
        ctl.client.execute(row, vec![]).await.unwrap();
        trial_key(&ctl).await;
        let err = ladder_tier_ids(&ctl, "trial")
            .await
            .expect_err("a book that refused every ladder is not an empty book");
        let said = format!("{err:#}");
        assert!(
            said.contains("1 signed price ladder row(s) do not verify")
                && said.contains("version 7")
                && said.contains("check the operator key chain"),
            "{said}"
        );
        assert_eq!(super::out::kind_of(&err), super::out::REFUSED, "{said}");
    });
}

/// The control of the above: one ladder that verifies and a refused row beside it - the verified
/// ladder's tiers, as before (the token server sells the verified ladder).
#[test]
fn x_delta_money_apps_19_a_refused_row_beside_a_verified_ladder_leaves_its_tiers() {
    let dir = tempfile::tempdir().unwrap();
    super::schema::tests::with_db(dir.path(), "dev", |ctl| async move {
        let (d, hash) = seeded(&ctl).await;
        let cfg = super::config::CtlConfig::default();
        apply(
            &cfg,
            &ctl,
            "dev",
            "decided",
            None,
            None,
            None,
            true,
            false,
            Some(&hash),
        )
        .await
        .expect("applied");
        let row = "insert into price_ladders(version, body, hash, key_gen, sig, created_at) values(99, '{}', 'not-a-hash', 0, 'not-a-signature', 0)";
        ctl.client.execute(row, vec![]).await.unwrap();
        let ids = ladder_tier_ids(&ctl, "dev")
            .await
            .expect("the verified ladder's");
        assert_eq!(ids.len(), d.ladder.tiers.len(), "{ids:?}");
    });
}

/// REVIEW28 C6-14: `prices rates --reset` was a delete and the inserts as independent statements:
/// an insert that failed left the stored rates gone and the next signed version frozen at the
/// built-in ones. One transaction: the stored rates stay.
#[test]
fn c6_14_a_reset_whose_store_fails_keeps_the_stored_rates() {
    let dir = tempfile::tempdir().unwrap();
    super::schema::tests::with_db(dir.path(), "trial", |ctl| async move {
        ctl.apply_schema().await.unwrap();
        let stored = "insert into price_rates(currency, per_eur_micro, date, source, updated_at) \
                      values('PLN', 4370000, '2026-11-01', 'the operator', 0)";
        ctl.client.execute(stored, vec![]).await.unwrap();
        let refuse =
            "create trigger refuse_chf before insert on price_rates when new.currency = 'CHF' \
                      begin select raise(abort, 'the database refuses CHF'); end";
        ctl.client.execute(refuse, vec![]).await.unwrap();
        let update = RatesUpdate {
            set: vec!["CHF=0.94".to_string()],
            reset: true,
            ..RatesUpdate::default()
        };
        let err = rates_update(&ctl, &update, false, true)
            .await
            .expect_err("the franc is refused");
        assert!(format!("{err:#}").contains("refuses CHF"), "{err:#}");
        let left = ctl
            .client
            .query("select currency from price_rates order by currency", vec![])
            .await
            .unwrap();
        let currencies: Vec<String> = left.iter().map(|r| r.str("currency")).collect();
        assert_eq!(
            currencies,
            ["PLN"],
            "the reset was undone with the failed store"
        );
    });
}

/// X-DELTA-OPS-CMD-32: the plan of a draft delete names the draft, and the plan of a rates reset
/// names the stored rates it forgets; a rates plan that only stores some destroys nothing and is
/// no destructive plan (the old code set `destructive` by hand and listed no target).
#[test]
fn x_delta_ops_cmd_32_the_plans_of_a_draft_delete_and_a_rates_reset_name_what_goes() {
    let dir = tempfile::tempdir().unwrap();
    super::schema::tests::with_db(dir.path(), "trial", |ctl| async move {
        ctl.apply_schema().await.unwrap();
        let del = draft_delete(&ctl, "spring", true, true)
            .await
            .expect("a plan");
        assert!(del.is_destructive() && del.dry_run, "{del:?}");
        assert_eq!(del.targets().len(), 1, "{:?}", del.targets());
        assert!(
            del.targets()[0].words.contains("spring"),
            "{:?}",
            del.targets()
        );
        let reset = RatesUpdate {
            reset: true,
            ..Default::default()
        };
        let plan = rates_update(&ctl, &reset, true, true)
            .await
            .expect("a plan");
        assert!(plan.is_destructive(), "{plan:?}");
        assert_eq!(plan.targets().len(), 1, "{:?}", plan.targets());
        assert!(
            plan.targets()[0].words.contains("exchange rate"),
            "{:?}",
            plan.targets()
        );
        let store = RatesUpdate {
            set: vec!["PLN=4.37".to_string()],
            ..Default::default()
        };
        let plan = rates_update(&ctl, &store, true, true)
            .await
            .expect("a plan");
        assert!(
            !plan.is_destructive() && plan.targets().is_empty(),
            "{plan:?}"
        );
    });
}

// ---- the signed rows and the key that checks them ----------------------------------------------

/// The tables of signed prices, each with the column that numbers its rows.
const SIGNED: [(&str, &str); 3] = [
    ("price_ladders", "version"),
    ("price_changes", "id"),
    ("competitor_tables", "version"),
];

/// Writes row 7 of `table` with `sig` where the signature stands: whoever can write to the database
/// can do that.
async fn plant(ctl: &super::control::Ctl, table: &str, number: &str, sig: Option<&str>) {
    let insert = format!(
        "insert into {table}({number}, body, hash, key_gen, sig, created_at) values(7, '{{}}', 'not-a-hash', 0, ?, 0)"
    );
    ctl.client
        .execute(&insert, azlin_proto::args![sig.map(String::from)])
        .await
        .expect("the row");
}

/// Reads `table` as the commands do and answers how many rows were refused. None of them counted.
async fn refused_rows(ctl: &super::control::Ctl, table: &str) -> anyhow::Result<usize> {
    if table == "competitor_tables" {
        let (good, refused) = competitor_tables(ctl, "trial").await?;
        assert!(good.is_empty(), "{table}: {good:?}");
        return Ok(refused.len());
    }
    let (good, refused) = super::prices::book(ctl, "trial").await?;
    assert!(
        good.ladders.is_empty() && good.changes.is_empty(),
        "{table}: {good:?}"
    );
    Ok(refused.len())
}

/// `r` stopped because this computer has no map key, and the error says which one and where to get
/// it.
fn names_the_missing_key<T>(r: anyhow::Result<T>, what: &str) {
    let Err(e) = r else {
        panic!("{what}: a row that nobody checked was taken for no row")
    };
    let said = format!("{e:#}");
    assert_eq!(
        super::out::kind_of(&e),
        super::out::NOT_CONFIGURED,
        "{said}"
    );
    assert!(
        said.contains("no map key of trial")
            && said.contains("copy `trial/map-key` from the keychain of the computer that made it"),
        "{what}: {said}"
    );
}

/// In a new environment nobody has signed a price and nobody has made the map key: every reader of
/// the prices ended with "no map key", also `prices apply`, which makes the key.
#[test]
fn without_a_price_row_no_key_is_asked_for_and_no_price_is_set() {
    let dir = tempfile::tempdir().unwrap();
    super::schema::tests::with_db(dir.path(), "trial", |ctl| async move {
        ctl.apply_schema().await.unwrap();
        for (table, _) in SIGNED {
            let refused = refused_rows(&ctl, table).await.expect("nothing to check");
            assert_eq!(refused, 0, "{table}");
        }
        let shown = show(&ctl, "trial").await.expect("nothing to check");
        let text = show_text(&shown);
        assert!(text.starts_with("no price is set"), "{text}");
    });
}

/// The prices were signed on another computer. This one cannot say whether they are ours, so it says
/// that, and not that there are none.
#[test]
fn a_signed_price_on_a_computer_without_the_map_key_is_refused_and_the_key_is_named() {
    let dir = tempfile::tempdir().unwrap();
    super::schema::tests::with_db(dir.path(), "trial", |ctl| async move {
        ctl.apply_schema().await.unwrap();
        let row = prices::sign_ladder(&fixture::map_key(0), &decided(1, 0), 0)
            .expect("signed on the other computer");
        ctl.client
            .execute(
                "insert into price_ladders(version, body, hash, key_gen, sig, created_at) values(1, ?, ?, ?, ?, 0)",
                azlin_proto::args![row.body, row.hash, row.key_gen, row.sig],
            )
            .await
            .expect("the row");
        names_the_missing_key(super::prices::book(&ctl, "trial").await, "the book");
        names_the_missing_key(active_ladder(&ctl, "trial").await, "the active ladder");
        names_the_missing_key(ladder_tier_ids(&ctl, "trial").await, "the tiers");
        names_the_missing_key(show(&ctl, "trial").await, "prices show");
    });
}

/// Somebody who can write to the database adds a price without a signature, or with one of his own.
#[test]
fn an_unsigned_or_wrongly_signed_price_is_refused_with_the_map_key_and_without_it() {
    let dir = tempfile::tempdir().unwrap();
    super::schema::tests::with_db(dir.path(), "trial", |ctl| async move {
        ctl.apply_schema().await.unwrap();
        let rows = || {
            let sigs = [None, Some("not-a-signature")];
            SIGNED
                .into_iter()
                .flat_map(move |at| sigs.into_iter().map(move |sig| (at, sig)))
        };
        for ((table, number), sig) in rows() {
            plant(&ctl, table, number, sig).await;
            names_the_missing_key(refused_rows(&ctl, table).await, table);
            forget(&ctl, table).await;
        }
        trial_key(&ctl).await;
        for ((table, number), sig) in rows() {
            plant(&ctl, table, number, sig).await;
            let refused = refused_rows(&ctl, table).await.expect("the key is here");
            assert_eq!(refused, 1, "{table} {sig:?}");
            forget(&ctl, table).await;
        }
    });
}

async fn forget(ctl: &super::control::Ctl, table: &str) {
    ctl.client
        .execute(&format!("delete from {table}"), vec![])
        .await
        .expect("deleted");
}

/// A table that is gone is no table without rows, whether this computer has the map key or not.
#[test]
fn prices_that_cannot_be_read_are_an_error_and_never_no_price() {
    let dir = tempfile::tempdir().unwrap();
    super::schema::tests::with_db(dir.path(), "trial", |ctl| async move {
        ctl.apply_schema().await.unwrap();
        for with_key in [false, true] {
            if with_key {
                trial_key(&ctl).await;
            }
            for (table, _) in SIGNED {
                ctl.client
                    .execute(&format!("drop table {table}"), vec![])
                    .await
                    .expect("dropped");
                let e = refused_rows(&ctl, table)
                    .await
                    .expect_err("the table is gone");
                let said = format!("{e:#}");
                assert!(
                    said.contains(table) && said.contains("azctl schema apply"),
                    "{said}"
                );
                ctl.apply_schema().await.unwrap();
            }
        }
    });
}

/// `prices compute` and `prices draft compute` take the seed table when no competitor table is
/// signed. A table that this computer cannot check or read is not that: they counted with the seed
/// and said that none is signed.
#[test]
fn prices_are_computed_from_the_seed_only_when_no_competitor_table_is_there() {
    let dir = tempfile::tempdir().unwrap();
    super::schema::tests::with_db(dir.path(), "trial", |ctl| async move {
        ctl.apply_schema().await.unwrap();
        let (flags, scenario) = (ParamFlags::default(), ScenarioInput::default());
        let computed = || compute(Some(&ctl), "trial", None, &flags, None, &scenario);
        let drafted = || draft_compute(&ctl, "trial", "computed", None, &flags, None, true, true);
        let doc = computed().await.expect("no table is signed");
        assert!(!doc.competitors_signed);
        drafted().await.expect("no table is signed");

        plant(&ctl, "competitor_tables", "version", Some("a signature")).await;
        names_the_missing_key(computed().await, "prices compute");
        names_the_missing_key(drafted().await, "prices draft compute");

        // with the key here the row is checked, and it is none of ours
        trial_key(&ctl).await;
        for e in [computed().await.map(|_| ()), drafted().await.map(|_| ())] {
            let e = e.expect_err("nobody of ours signed it");
            assert_eq!(super::out::kind_of(&e), super::out::REFUSED, "{e:#}");
            assert!(format!("{e:#}").contains("competitor table 7"), "{e:#}");
        }
        let shown = competitors_show(&ctl, "trial").await.expect("the page");
        let text = competitors_text(&shown);
        assert!(text.contains("REFUSED competitor_tables 7"), "{text}");
        assert!(!text.contains("is signed"), "{text}");

        ctl.client
            .execute("drop table competitor_tables", vec![])
            .await
            .expect("dropped");
        for said in [
            computed().await.map(|_| ()).expect_err("no table"),
            drafted().await.map(|_| ()).expect_err("no table"),
        ] {
            let said = format!("{said:#}");
            assert!(said.contains("azctl schema apply"), "{said}");
        }
    });
}

/// Somebody spoils the newest competitor table. The one before it is still signed and is taken, and
/// both commands say that a newer one was left out. Asked for by its number it is no surprise.
#[test]
fn an_older_competitor_table_is_taken_with_a_word_about_the_newer_one() {
    let dir = tempfile::tempdir().unwrap();
    super::schema::tests::with_db(dir.path(), "trial", |ctl| async move {
        ctl.apply_schema().await.unwrap();
        trial_key(&ctl).await;
        competitors_apply(&ctl, "trial", None, true, false)
            .await
            .expect("table 1 is signed");
        let (flags, scenario) = (ParamFlags::default(), ScenarioInput::default());
        let computed = |version| compute(Some(&ctl), "trial", None, &flags, version, &scenario);
        let drafted = || draft_compute(&ctl, "trial", "computed", None, &flags, None, true, true);
        assert!(computed(None).await.expect("table 1").warnings.is_empty());
        assert!(drafted().await.expect("table 1").warnings.is_empty());

        plant(&ctl, "competitor_tables", "version", Some("a signature")).await;
        let doc = computed(None).await.expect("table 1 again");
        assert!(doc.competitors_signed);
        assert_eq!(doc.competitors.version, 1);
        let text = compute_text(&doc);
        assert!(text.contains("warning: competitor table 7"), "{text}");
        assert!(text.contains("the older table 1 is used"), "{text}");
        let draft = drafted().await.expect("table 1 again");
        assert_eq!(draft.warnings, doc.warnings);
        assert!(computed(Some(1)).await.expect("asked").warnings.is_empty());
    });
}

/// A plan says which tiers the room of the cluster map would close. A map that this computer cannot
/// check is not "no map", and it stops no price: the plan names the reason and goes on.
#[test]
fn a_plan_names_why_the_cluster_map_gives_no_capacity() {
    let dir = tempfile::tempdir().unwrap();
    super::schema::tests::with_db(dir.path(), "trial", |ctl| async move {
        seeded(&ctl).await;
        let warnings = || async {
            let p = plan(&ctl, "trial", "decided", None, None).await;
            p.expect("a plan").warnings.join("\n")
        };
        let said = warnings().await;
        assert!(said.contains("no signed cluster map"), "{said}");

        let insert = "insert into cluster_maps(cluster, epoch, body, hash, key_gen, sig, created_at) values(?, 1, '{}', '', 0, '', 0)";
        let row = azlin_proto::args![super::map::DEFAULT_CLUSTER];
        ctl.client.execute(insert, row).await.expect("the row");
        let said = warnings().await;
        assert!(said.contains("no map key of trial"), "{said}");
        assert!(said.contains("costs of stage 0"), "{said}");
        assert!(!said.contains("no signed cluster map"), "{said}");
    });
}

/// The plan and `prices show` name the tiers whose issuer key is not served yet. When the table of
/// the keys cannot be read they end: every tier looked like one without a key, and `prices apply`
/// planned to make them all.
#[test]
fn issuer_keys_that_cannot_be_read_are_an_error_and_never_missing_keys() {
    let dir = tempfile::tempdir().unwrap();
    super::schema::tests::with_db(dir.path(), "trial", |ctl| async move {
        seeded(&ctl).await;
        let p = plan(&ctl, "trial", "decided", None, None).await;
        assert!(!p.expect("a plan").missing_issuer_keys.is_empty());
        ctl.client
            .execute("drop table issuer_keys", vec![])
            .await
            .expect("dropped");
        let planned = plan(&ctl, "trial", "decided", None, None).await;
        let shown = show(&ctl, "trial").await;
        for e in [planned.map(|_| ()), shown.map(|_| ())] {
            let said = format!("{:#}", e.expect_err("the table is gone"));
            assert!(said.contains("azctl schema apply"), "{said}");
        }
    });
}

/// The local environment asks nobody to make a key first.
#[test]
fn the_first_prices_apply_in_dev_makes_the_map_key() {
    let dir = tempfile::tempdir().unwrap();
    super::schema::tests::with_db(dir.path(), "dev", |ctl| async move {
        let (_, hash) = seeded(&ctl).await;
        assert!(
            super::map::own_card("dev").is_none(),
            "setup: nobody has made a key"
        );
        let cfg = super::config::CtlConfig::default();
        apply(
            &cfg,
            &ctl,
            "dev",
            "decided",
            None,
            None,
            None,
            true,
            false,
            Some(&hash),
        )
        .await
        .expect("signed with the key it made");
        assert!(super::map::own_card("dev").is_some(), "the key is here");
        let (book, refused) = super::prices::book(&ctl, "dev")
            .await
            .expect("the key is here");
        assert_eq!(book.ladders.len(), 1, "{refused:?}");
    });
}
