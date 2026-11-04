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
        vat_id_confirmed: None,
        charged: None,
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
    assert_eq!(checkout_rate_permille(t.get("GB").expect("GB")), Some(200));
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
    // one sale cannot bring any state near its threshold, wherever it was
    let tx = status_of(&s, "US-TX");
    assert_eq!(tx.level, Level::Ok);
    assert!(tx.note.contains("state"), "{}", tx.note);
    // Texas taxes 80 % of the price at 6.25 %, local rates on top
    assert_eq!(
        checkout_rate_permille(t.get("US-TX").expect("Texas")),
        Some(50)
    );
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

// ---- the table built into the crate (TAXWORLD23's research) ----

fn real() -> &'static Table {
    embedded().expect("the table built into the crate")
}

/// The `n`th sale of a day, with a checkout id of its own.
fn sale_n(country: &str, gross: Cents, day: &str, n: usize) -> Entry {
    let mut e = sale(country, gross, day);
    e.checkout_id = format!("ck_{country}_{day}_{n}");
    e
}

#[test]
fn the_built_in_table_is_taxworld23s_and_blocks_only_sanctioned_destinations() {
    let t = real();
    assert_eq!(t.schema_version, 1);
    assert_eq!(t.jurisdictions.len(), 200);
    for code in ["RU", "BY", "KP", "UA-43", "UA-40"] {
        assert!(sanctioned(code), "{code}");
    }
    // the EU Blocking Statute: no US-style embargo of Iran, Syria or Cuba
    for code in ["IR", "SY", "CU", "US", "GB", "CN", "UA", "XX"] {
        assert!(!sanctioned(code), "{code}");
    }
}

#[test]
fn a_us_state_is_safely_under_its_threshold_while_all_us_sales_together_are() {
    let one = vec![sale("US", 1_199, "2026-06-01")];
    let s = statuses(real(), &one, 0, &fx(), d("2026-10-15"), &[]);
    let dc = status_of(&s, "US-DC");
    assert_eq!(dc.level, Level::Ok);
    assert!(dc.note.contains("at most"), "{}", dc.note);
    assert_eq!(status_of(&s, "US").level, Level::NotTaxable);
}

#[test]
fn a_state_is_unknown_once_the_unrecorded_us_sales_could_cross_it_and_exact_once_recorded() {
    // 180 sales would be 90 % of the District of Columbia's 200 sales if all were there
    let many: Vec<Entry> = (0..180)
        .map(|n| sale_n("US", 1_199, "2026-06-01", n))
        .collect();
    let today = d("2026-10-15");
    let s = statuses(real(), &many, 0, &fx(), today, &[]);
    let dc = status_of(&s, "US-DC");
    assert_eq!(dc.level, Level::Unknown);
    assert!(dc.note.contains("state"), "{}", dc.note);
    // Texas counts turnover only (USD 500,000): far off even if every sale were there
    assert_eq!(status_of(&s, "US-TX").level, Level::Ok);
    // the buyers' states recorded (an optional field): DC is at 90 %, Texas has none
    let regions: BTreeMap<String, String> = many
        .iter()
        .map(|e| (e.checkout_id.clone(), "US-DC".to_string()))
        .collect();
    let s = statuses_with(real(), &many, &regions, 0, &fx(), today, &[]);
    let dc = status_of(&s, "US-DC");
    assert_eq!(dc.level, Level::Act);
    assert_eq!(dc.transactions, 180);
    assert!(alerts(&s).iter().any(|a| a.code == "US-DC"));
    let tx = status_of(&s, "US-TX");
    assert_eq!((tx.level, tx.transactions), (Level::Ok, 0));
}

#[test]
fn the_checkout_evidence_beyond_the_country_is_optional_and_per_jurisdiction() {
    let t = real();
    let fields = |code: &str| -> Vec<&'static str> {
        let j = t.get(code).unwrap_or_else(|| panic!("no row {code}"));
        evidence_fields(j).into_iter().map(|f| f.field).collect()
    };
    assert_eq!(fields("US-TX"), vec!["region", "postal_code"]);
    assert_eq!(fields("US-DC"), vec!["region"]);
    assert_eq!(fields("CA-QC"), vec!["region"]);
    // Crimea can only be refused when the region is known
    assert_eq!(fields("UA-43"), vec!["region"]);
    assert!(fields("US-NY").is_empty(), "not taxed: nothing to ask");
    assert!(fields("GB").is_empty());
}

#[test]
fn a_jurisdiction_without_sales_needs_no_exchange_rate() {
    let empty = Fx {
        per_eur: BTreeMap::new(),
    };
    let s = statuses(&table(), &[], 0, &empty, d("2026-10-15"), &[]);
    assert_eq!(status_of(&s, "NO").level, Level::Ok);
    assert_eq!(status_of(&s, "CH").level, Level::Ok);
}

/// ARCH27 K8-10: the checkout rate was rounded to a whole per mille: California's 7.25 % became
/// 73 per mille (7.3 %), Quebec's 9.975 % became 100 (10 %), New Jersey's 6.625 % 66. The rate is
/// exact now, and a rate the per-mille registration cannot hold is said to be one instead of
/// being rounded.
#[test]
fn k8_10_a_checkout_rate_of_7_25_percent_is_not_rounded_to_7_3() {
    use crate::money::Rate;
    let t = real();
    let ca = t.get("US-CA").expect("California");
    assert_eq!(checkout_rate(ca), Rate::ppm(72_500));
    assert_eq!(checkout_rate(ca).percent_text(), "7.25");
    assert_eq!(checkout_rate_permille(ca), None, "not 73");
    let qc = t.get("CA-QC").expect("Quebec");
    assert_eq!(checkout_rate(qc), Rate::ppm(99_750));
    assert_eq!(checkout_rate_permille(qc), None, "not 100");
    // a whole per mille stays one; the taxable share counts (Texas: 6.25 % on 80 %)
    assert_eq!(checkout_rate_permille(t.get("GB").expect("GB")), Some(200));
    assert_eq!(
        checkout_rate(t.get("US-TX").expect("Texas")),
        Rate::ppm(50_000)
    );
    assert_eq!(Rate::from_percent(6.625), Some(Rate::ppm(66_250)));
    assert_eq!(Rate::from_percent(f64::NAN), None);
    assert_eq!(Rate::from_percent(101.0), None);
    assert_eq!(Rate::per_mille(255).percent_text(), "25.5");
}
