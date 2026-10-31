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
    let mut forms = Forms::default();
    let a = compute_args(&forms).expect("the defaults");
    let pairs: Vec<(String, String)> = a.chunks(2).map(|c| (c[0].clone(), c[1].clone())).collect();
    let has = |k: &str, v: &str| pairs.iter().any(|(a, b)| a == k && b == v);
    assert!(has("--floor-fill", "30"), "{a:?}");
    assert!(has("--undercut", "200GB:25,2TB:10"), "{a:?}");
    assert!(has("--fill-permille", "300"), "{a:?}");
    forms.set(Field::PriceFloorFill, "130");
    assert!(compute_args(&forms).is_err(), "a fill above 100 %");
    forms.set(Field::PriceFloorFill, "30");
    forms.set(Field::PriceUndercut, "200GB:twenty");
    assert!(
        compute_args(&forms).is_err(),
        "an undercut is <tier>:<percent>"
    );
}

#[test]
fn applying_a_draft_and_scheduling_a_change_are_planned_first() {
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
    crate::l10n::in_english();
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
