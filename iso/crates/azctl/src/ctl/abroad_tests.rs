//! `finance jurisdictions`' document, from the azlin-tax stub table (no Turso, no network).

use super::*;
use azlin_tax::booking::{book_sale, Context, SaleInput};
use azlin_tax::evidence::Evidence;
use azlin_tax::journal::Kind;
use azlin_tax::threshold::YearTotals;

const STUB: &str = include_str!("../../../azlin-tax/src/tests/data/jurisdictions_stub.toml");

fn d(s: &str) -> Day {
    Day::parse(s).expect("a day")
}

fn uk_sale(day: &str) -> Entry {
    let input = SaleInput {
        day: d(day),
        kind: Kind::Sale,
        checkout_id: "ck_gb".into(),
        event_id: None,
        provider: None,
        method: Some("card".into()),
        provider_ref: None,
        gross: 1_199,
        tier: "1TB".into(),
        months: 1,
        evidence: Evidence::decode("GB,GB,GB").expect("evidence"),
        business_vat_id: None,
        vat_id_confirmed: None,
        charged: None,
    };
    let ctx = Context {
        oss_since: Some(d("2026-01-01")),
        totals: YearTotals::default(),
    };
    book_sale(&input, &ctx)
}

#[test]
fn the_ecbs_daily_xml_gives_the_rates_per_euro() {
    let xml = "<gesmes:Envelope><Cube><Cube time='2026-10-14'>\
               <Cube currency='USD' rate='1.0812'/><Cube currency='GBP' rate='0.8490'/>\
               <Cube currency=\"NOK\" rate=\"11.52\"/>\
               </Cube></Cube></gesmes:Envelope>";
    let r = ecb_rates(xml).expect("the rates");
    assert_eq!(r.len(), 3);
    assert!((r["USD"] - 1.0812).abs() < 1e-9);
    assert!((r["NOK"] - 11.52).abs() < 1e-9);
}

#[test]
fn an_ecb_file_with_a_broken_rate_is_refused_not_half_read() {
    let xml = "<Cube><Cube time='2026-10-14'><Cube currency='USD' rate='1.0812'/>\
               <Cube currency='XX' rate='abc'/></Cube></Cube>";
    assert!(ecb_rates(xml).is_err());
}

#[test]
fn a_uk_sale_raises_the_registration_alert_until_the_registration_is_set() {
    let table = jurisdictions::parse(STUB).expect("the stub");
    let entries = vec![uk_sale("2026-10-02")];
    let fx = Fx::default();
    let doc = jurisdictions_doc(
        &table,
        "stub",
        &entries,
        &BTreeMap::new(),
        (&fx, "finance.toml"),
        d("2026-10-15"),
        Some("gb"),
    );
    assert!(doc.alerts.iter().any(|a| a.code == "GB"));
    assert_eq!(doc.code.as_deref(), Some("GB"));
    assert_eq!(doc.checkout_rate_permille, Some(200));
    assert!(doc.checklist.iter().any(|s| s.contains("NETP")));
    let mut settings = BTreeMap::new();
    settings.insert("registered:GB".to_string(), "200".to_string());
    let after = jurisdictions_doc(
        &table,
        "stub",
        &entries,
        &settings,
        (&fx, "finance.toml"),
        d("2026-10-15"),
        None,
    );
    assert_eq!(after.registered, vec!["GB".to_string()]);
    assert!(!after.alerts.iter().any(|a| a.code == "GB"));
}

#[test]
fn the_worldwide_turnover_counts_the_last_twelve_months() {
    let entries = vec![uk_sale("2025-10-01"), uk_sale("2026-10-02")];
    assert_eq!(worldwide(&entries, d("2026-10-15")), 1_199);
}

#[test]
fn a_us_states_page_names_the_optional_evidence_it_would_need() {
    let table = jurisdictions::parse(STUB).expect("the stub");
    let fx = Fx::default();
    let doc = jurisdictions_doc(
        &table,
        "stub",
        &[],
        &BTreeMap::new(),
        (&fx, "finance.toml"),
        d("2026-10-15"),
        Some("us-tx"),
    );
    let fields: Vec<&str> = doc.evidence_fields.iter().map(|f| f.field).collect();
    assert_eq!(fields, vec!["region", "postal_code"]);
    assert!(doc.notes.iter().any(|n| n.contains("upper bound")));
}

#[test]
fn without_a_table_file_the_built_in_one_is_read() {
    let (table, source) = load_table(&JurisdictionsConfig::default()).expect("the built-in table");
    assert_eq!(source, "built into azlin-tax");
    assert!(table.blocked("RU"));
}

/// The stub with the United Kingdom's rate at `percent` (its row is the third; the others stay).
fn stub_with_gb_at(percent: &str) -> String {
    let (head, tail) = STUB.split_once("code = \"GB\"").expect("the GB row");
    let tail = tail.replacen(
        "rate_percent = 20.0",
        &format!("rate_percent = {percent}"),
        1,
    );
    format!("{head}code = \"GB\"{tail}")
}

/// REVIEW28 C6-TS5: the branch of a rate that is no whole per mille (7.25 % is 72.5), which the
/// stub's GB at 20 % never reached: no per-mille registration is offered, and the text says why.
#[test]
fn c6_ts5_a_rate_that_is_not_a_whole_per_mille_cannot_be_registered_yet() {
    let table = jurisdictions::parse(&stub_with_gb_at("7.25")).expect("the stub");
    let fx = Fx::default();
    let doc = jurisdictions_doc(
        &table,
        "stub",
        &[],
        &BTreeMap::new(),
        (&fx, "finance.toml"),
        d("2026-10-15"),
        Some("gb"),
    );
    assert_eq!(
        doc.checkout_rate_permille, None,
        "7.25 % is not a whole per mille"
    );
    assert_eq!(doc.checkout_rate_percent.as_deref(), Some("7.25"));
    let text = jurisdictions_text(&doc);
    assert!(
        text.contains("its rate of 7.25 % is not a whole per mille"),
        "{text}"
    );
    assert!(
        !text.contains("finance settings --register GB:"),
        "no registration is offered: {text}"
    );
    // the whole per mille next to it still offers one
    let whole = jurisdictions::parse(&stub_with_gb_at("7.3")).expect("the stub");
    let doc = jurisdictions_doc(
        &whole,
        "stub",
        &[],
        &BTreeMap::new(),
        (&fx, "finance.toml"),
        d("2026-10-15"),
        Some("gb"),
    );
    assert_eq!(doc.checkout_rate_permille, Some(73));
    assert!(jurisdictions_text(&doc).contains("finance settings --register GB:73"));
}
