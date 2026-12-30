//! The Prices page's documents, fetches, forms and actions (no window).

use super::*;
use crate::forms::{Field, Forms};
use crate::model::{parse, Body, Parsed};
use crate::pages::Filters;

macro_rules! fixture {
    ($name:literal) => {
        include_str!(concat!("../../fixtures/", $name))
    };
}

fn prices(text: &str) -> PricesBody {
    match parse(text, Some(0)) {
        Parsed::Doc(d) => match d.body {
            Body::Prices(b) => *b,
            other => panic!("not a prices document: {other:?}"),
        },
        other => panic!("not a document: {other:?}"),
    }
}

#[test]
fn every_prices_fixture_reads_as_its_document() {
    let PricesBody::Show(show) = prices(fixture!("prices-show.json")) else {
        panic!("prices show")
    };
    let active = show.active.as_ref().expect("an active ladder");
    assert_eq!((active.version, active.tiers.len()), (1, 8));
    assert_eq!(active.tiers[3].id, "1TB");
    assert_eq!(active.tiers[3].prices["EUR"].month_cents, 599);
    assert_eq!(show.drafts.len(), 2);
    let cap = show.capacity.as_ref().expect("the capacity status");
    assert_eq!(cap.used_permille, 726);
    assert!(cap.growth_alert);
    assert_eq!(show.missing_issuer_keys, ["20TB"]);
    let PricesBody::Compute(c) = prices(fixture!("prices-compute.json")) else {
        panic!("prices compute")
    };
    assert_eq!(c.tiers.len(), 12);
    assert_eq!(c.worst.len(), 3);
    assert_eq!(c.scenarios.len(), 3);
    assert!(c.charts.iter().all(|ch| ch.svg.starts_with("<svg")));
    let PricesBody::Plan(p) = prices(fixture!("prices-plan.json")) else {
        panic!("prices plan")
    };
    assert_eq!((p.version, p.against), (2, Some(1)));
    assert_eq!(p.new_tiers, ["50GB", "3TB", "6TB", "12TB"]);
    assert!(handles("prices show") && handles("prices compute") && handles("prices plan"));
    assert!(
        !handles("prices apply"),
        "an action, read as an action document"
    );
}

#[test]
fn each_tab_fetches_what_it_shows() {
    let mut f = Filters::default();
    let args =
        |f: &Filters| -> Vec<Vec<String>> { fetches(f).into_iter().map(|x| x.args).collect() };
    f.prices_tab = 0;
    assert_eq!(args(&f), [vec!["prices".to_string(), "show".to_string()]]);
    f.prices_tab = 1;
    f.prices_compute = vec!["--floor-fill".into(), "50".into()];
    let compute = args(&f);
    assert_eq!(
        compute[0][..2],
        ["prices".to_string(), "compute".to_string()]
    );
    assert!(
        compute[0].contains(&"--floor-fill".to_string()),
        "{compute:?}"
    );
    f.prices_tab = 2;
    assert_eq!(args(&f)[0], ["prices", "show"]);
}

#[test]
fn the_compute_fields_become_azctl_flags_and_bad_ones_are_refused() {
    let _words = crate::l10n::in_english();
    let mut forms = Forms::default();
    let a = compute_args(&forms).expect("the defaults");
    let pairs: Vec<(String, String)> = a.chunks(2).map(|c| (c[0].clone(), c[1].clone())).collect();
    let has = |k: &str, v: &str| pairs.iter().any(|(a, b)| a == k && b == v);
    assert!(has("--fill-permille", "300"), "{a:?}");
    assert!(has("--customers", "100"), "{a:?}");
    forms.set(Field::PriceFloorFill, "130");
    assert!(compute_args(&forms).is_err(), "a fill above 100 %");
    forms.set(Field::PriceFloorFill, "30");
    assert!(compute_args(&forms).expect("typed").contains(&"--floor-fill".to_string()));
    forms.set(Field::PriceUndercut, "200GB:twenty");
    assert!(
        compute_args(&forms).is_err(),
        "an undercut is <tier>:<percent>"
    );
}

/// A1-11: the Compute tab kept its own copy of the ladder's defaults (cost per TB 6.75, the
/// undercut, the endings, the floor) and sent all five as flags, so they overrode the library's
/// defaults and a parameters file from then on: after a recalibration `prices draft compute`
/// still built the draft - and the version `prices apply` signs - from the stale constants. The
/// fields start empty and a flag goes only for a field the person typed.
#[test]
fn a1_11_a_ladder_parameter_is_sent_only_when_typed() {
    let _words = crate::l10n::in_english();
    let ladder = ["--floor-fill", "--floor-margin", "--cost-per-tb", "--undercut", "--endings"];
    let mut forms = Forms::default();
    for f in [
        Field::PriceFloorFill,
        Field::PriceFloorMargin,
        Field::PriceCostPerTb,
        Field::PriceUndercut,
        Field::PriceEndings,
    ] {
        assert_eq!(forms.get(f), "", "AzCtl keeps no copy of the library's default");
    }
    let a = compute_args(&forms).expect("the what-if defaults");
    for flag in ladder {
        assert!(!a.contains(&flag.to_string()), "{flag} sent without being typed: {a:?}");
    }
    // a saved draft is built from the library's defaults too
    let draft = crate::actions::prices_draft_compute("computed", &a).expect("a plan");
    assert_eq!(draft.args, ["prices", "draft", "compute", "computed"]);
    // only what is typed overrides: with its value, trimmed
    forms.set(Field::PriceCostPerTb, " 7.5 ");
    forms.set(Field::PriceEndings, "49, 99");
    let a = compute_args(&forms).expect("typed");
    let at = |flag: &str| a.iter().position(|x| x == flag).map(|i| a[i + 1].clone());
    assert_eq!(at("--cost-per-tb"), Some("7.5".to_string()));
    assert_eq!(at("--endings"), Some("49, 99".to_string()));
    assert_eq!(at("--floor-fill"), None);
    // a typed value that does not read is still refused
    forms.set(Field::PriceFloorMargin, "lots");
    assert!(compute_args(&forms).is_err());
}

#[test]
fn applying_a_draft_and_scheduling_a_change_are_planned_first() {
    let _words = crate::l10n::in_english();
    let r = crate::actions::prices_apply("default", "").expect("a plan");
    assert_eq!(r.plan_args(), ["prices", "apply", "default", "--dry-run"]);
    assert_eq!(r.label(), "prices apply");
    let r = crate::actions::prices_apply("default", "2026-11-01").expect("a plan");
    assert_eq!(
        r.plan_args(),
        [
            "prices",
            "apply",
            "default",
            "--from",
            "2026-11-01",
            "--dry-run"
        ]
    );
    assert!(crate::actions::prices_apply("", "").is_err());
    let r = crate::actions::prices_schedule("1", "2", "2026-12-20", "").expect("a plan");
    assert_eq!(
        r.plan_args(),
        [
            "prices",
            "schedule",
            "--from-version",
            "1",
            "--to-version",
            "2",
            "--effective",
            "2026-12-20",
            "--dry-run"
        ]
    );
    assert!(crate::actions::prices_schedule("x", "2", "2026-12-20", "").is_err());
    let seed = crate::actions::prices_draft_seed();
    assert_eq!(seed.plan_args(), ["prices", "draft", "seed", "--dry-run"]);
}

#[test]
fn the_capacity_rows_say_which_tiers_are_sold_and_which_wait() {
    let PricesBody::Show(show) = prices(fixture!("prices-show.json")) else {
        panic!("prices show")
    };
    let _words = crate::l10n::in_english();
    let rows = capacity_lines(show.capacity.as_ref().expect("status"));
    let twenty = rows.iter().find(|r| r.0 == "20TB").expect("20TB");
    assert_eq!(twenty.1, "temporarily unavailable (full)");
    let one = rows.iter().find(|r| r.0 == "1TB").expect("1TB");
    assert_eq!(one.1, "sold");
}

/// TESTREVIEW27 (prices_tests.rs:99): the confirmed run signs the draft its plan showed. The
/// plan names the draft's fingerprint and the confirm's run carries it (azctl refuses a draft
/// edited since and signs nothing: azctl's prices_tests); a plan that names none runs as planned.
#[test]
fn prices_apply_signs_the_planned_draft() {
    let r = crate::actions::prices_apply("decided", "2026-11-01").expect("a plan");
    let plan = crate::model::ActionDoc {
        dry_run: true,
        details: serde_json::json!({ "draft_hash": "9e0b", "version": 3 }),
        ..crate::model::ActionDoc::default()
    };
    assert_eq!(
        r.planned(&plan).run_args(),
        [
            "prices",
            "apply",
            "decided",
            "--from",
            "2026-11-01",
            "--draft-hash",
            "9e0b",
            "--yes"
        ]
    );
    let none = r.planned(&crate::model::ActionDoc::default());
    assert_eq!(
        none.run_args(),
        [
            "prices",
            "apply",
            "decided",
            "--from",
            "2026-11-01",
            "--yes"
        ]
    );
}
