use super::*;
use crate::booking::{book_sale, Context, SaleInput};
use crate::evidence::Evidence;
use crate::journal::{Entry, Kind};
use crate::threshold::YearTotals;

const STUB: &str = include_str!("data/jurisdictions_stub.toml");

fn d(s: &str) -> Day {
    Day::parse(s).expect("a day")
}

fn table() -> Table {
    parse(STUB).expect("the stub parses")
}

fn fx() -> Fx {
    let mut per_eur = BTreeMap::new();
    per_eur.insert("GBP".to_string(), 0.85);
    per_eur.insert("NOK".to_string(), 11.5);
    per_eur.insert("CHF".to_string(), 0.94);
    per_eur.insert("SGD".to_string(), 1.45);
    per_eur.insert("USD".to_string(), 1.08);
    Fx { per_eur }
}

/// A consumer's sale of `gross` cents in `country` on `day`.
fn sale(country: &str, gross: Cents, day: &str) -> Entry {
    let ev = format!("{country},{country},{country}");
    let input = SaleInput {
        day: d(day),
        kind: Kind::Sale,
        checkout_id: format!("ck_{country}_{day}"),
        event_id: None,
        provider: None,
        method: Some("card".into()),
        provider_ref: None,
        gross,
        tier: "1TB".into(),
        months: 12,
        evidence: Evidence::decode(&ev).expect("evidence"),
        business_vat_id: None,
    };
    let ctx = Context {
        oss_since: Some(d("2026-01-01")),
        totals: YearTotals::default(),
    };
    book_sale(&input, &ctx)
}

fn status_of<'a>(all: &'a [Status], code: &str) -> &'a Status {
    all.iter()
        .find(|s| s.code == code)
        .unwrap_or_else(|| panic!("no status for {code}"))
}

#[test]
fn the_table_parses_in_taxworld23s_format() {
    let t = table();
    assert_eq!(t.schema_version, 1);
    assert_eq!(t.jurisdictions.len(), 9);
    let gb = t.get("GB").expect("the UK");
    assert!((gb.rate_percent - 20.0).abs() < 1e-9);
    assert!(gb.register_from_first_sale);
    assert_eq!(gb.filing_channel, "api");
    assert!(t.get("XX").is_none());
}

#[test]
fn the_uk_wants_registration_from_the_first_sale_and_its_vat_at_checkout_once_registered() {
    let t = table();
    let sales = vec![sale("GB", 1_199, "2026-10-01")];
    let open = statuses(&t, &sales, 0, &fx(), d("2026-10-15"), &[]);
    let gb = status_of(&open, "GB");
    assert_eq!(gb.level, Level::Register);
    assert!(alerts(&open)
        .iter()
        .any(|a| a.code == "GB" && a.text.contains("register")));
    let done = statuses(&t, &sales, 0, &fx(), d("2026-10-15"), &["GB".to_string()]);
    assert_eq!(status_of(&done, "GB").level, Level::Registered);
    assert_eq!(checkout_rate_permille(t.get("GB").expect("GB")), 200);
}

#[test]
fn an_alert_comes_before_norways_threshold_is_crossed() {
    let t = table();
    // EUR 2,000 net is 23,000 NOK of 50,000: under half
    let some: Vec<Entry> = (0..4)
        .map(|i| sale("NO", 50_000, &format!("2026-0{}-01", i + 3)))
        .collect();
    let s = statuses(&t, &some, 0, &fx(), d("2026-10-15"), &[]);
    assert_eq!(status_of(&s, "NO").level, Level::Ok);
    // twice that is 92 %: act now
    let more: Vec<Entry> = (0..8)
        .map(|i| sale("NO", 50_000, &format!("2026-0{}-01", i % 7 + 3)))
        .collect();
    let s = statuses(&t, &more, 0, &fx(), d("2026-10-15"), &[]);
    let no = status_of(&s, "NO");
    assert_eq!(no.level, Level::Act);
    assert!((no.share - 0.92).abs() < 0.01, "{}", no.share);
    assert!(alerts(&s).iter().any(|a| a.code == "NO"));
}

#[test]
fn switzerland_counts_the_worldwide_turnover_once_there_is_a_swiss_sale() {
    let t = table();
    let swiss = vec![sale("CH", 1_200, "2026-09-01")];
    // EUR 60,000 worldwide is 56,400 CHF of 100,000
    let s = statuses(&t, &swiss, 6_000_000, &fx(), d("2026-10-15"), &[]);
    assert_eq!(status_of(&s, "CH").level, Level::Watch);
    // without a Swiss sale the threshold does not matter yet
    let s = statuses(&t, &[], 6_000_000, &fx(), d("2026-10-15"), &[]);
    assert_eq!(status_of(&s, "CH").level, Level::Ok);
}

#[test]
fn singapore_needs_both_its_local_and_its_worldwide_threshold() {
    let t = table();
    let local = vec![sale("SG", 1_500_000, "2026-05-01")];
    // the local leg is low even with a worldwide turnover over SGD 1 million
    let s = statuses(&t, &local, 80_000_000, &fx(), d("2026-10-15"), &[]);
    let sg = status_of(&s, "SG");
    assert_eq!(sg.level, Level::Ok);
    assert!(sg.share < 0.25, "{}", sg.share);
}

#[test]
fn a_us_state_needs_the_buyers_state_which_the_books_do_not_record_yet() {
    let t = table();
    let s = statuses(
        &t,
        &[sale("US", 1_199, "2026-06-01")],
        0,
        &fx(),
        d("2026-10-15"),
        &[],
    );
    let tx = status_of(&s, "US-TX");
    assert_eq!(tx.level, Level::Unknown);
    assert!(tx.note.contains("state"), "{}", tx.note);
    // Texas taxes 80 % of the price at 6.25 %, local rates on top
    assert_eq!(checkout_rate_permille(t.get("US-TX").expect("Texas")), 50);
    assert_eq!(status_of(&s, "US").level, Level::NotTaxable);
}

#[test]
fn only_sanctioned_destinations_are_blocked() {
    let t = table();
    assert!(t.blocked("KP"));
    assert!(!t.blocked("US") && !t.blocked("GB") && !t.blocked("NO"));
    let s = statuses(&t, &[], 0, &fx(), d("2026-10-15"), &[]);
    assert_eq!(status_of(&s, "KP").level, Level::Blocked);
}

#[test]
fn a_currency_without_an_exchange_rate_is_said_and_not_guessed() {
    let t = table();
    let empty = Fx {
        per_eur: BTreeMap::new(),
    };
    let s = statuses(
        &t,
        &[sale("NO", 62_500, "2026-06-01")],
        0,
        &empty,
        d("2026-10-15"),
        &[],
    );
    let no = status_of(&s, "NO");
    assert_eq!(no.level, Level::Unknown);
    assert!(no.note.contains("NOK"), "{}", no.note);
}

#[test]
fn the_eu_and_germany_stay_with_the_oss_and_the_ustva() {
    let s = statuses(
        &table(),
        &[sale("FR", 1_200, "2026-06-01")],
        0,
        &fx(),
        d("2026-10-15"),
        &[],
    );
    assert!(s.iter().all(|x| x.code != "FR" && x.code != "DE"));
}

#[test]
fn the_registration_checklist_says_how_where_and_what_to_verify() {
    let steps = checklist(table().get("GB").expect("GB"));
    let all = steps.join("\n");
    assert!(all.contains("NETP"));
    assert!(all.contains("quarterly"));
    assert!(all.contains("HMRC VAT (MTD) API"));
    assert!(all.contains("verify: production credentials"));
    let ch = checklist(table().get("CH").expect("CH")).join("\n");
    assert!(ch.contains("representative"));
}

#[test]
fn the_uk_return_goes_to_the_mtd_api_as_its_json_body() {
    let body = uk_mtd_return("26A1", 100_000, 20_000, 5_000, 0);
    assert_eq!(
        body,
        "{\"periodKey\":\"26A1\",\"vatDueSales\":200.00,\"vatDueAcquisitions\":0.00,\
         \"totalVatDue\":200.00,\"vatReclaimedCurrPeriod\":0.00,\"netVatDue\":200.00,\
         \"totalValueSalesExVAT\":1000,\"totalValuePurchasesExVAT\":50,\
         \"totalValueGoodsSuppliedExVAT\":0,\"totalAcquisitionsExVAT\":0,\"finalised\":true}"
    );
}
