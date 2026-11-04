use super::*;
use crate::booking::{book_reversal, book_sale, Context, SaleInput};
use crate::evidence::Evidence;

fn c(s: &str) -> Country {
    Country::parse(s).expect("a country code")
}

fn d(s: &str) -> Day {
    Day::parse(s).expect("a day")
}

fn q(s: &str) -> Quarter {
    Quarter::parse(s).expect("a quarter")
}

fn input(evidence: &str, gross: Cents, day: &str) -> SaleInput {
    SaleInput {
        day: d(day),
        kind: Kind::Sale,
        checkout_id: format!("ck_{day}_{gross}"),
        event_id: None,
        provider: None,
        method: Some("sepa".into()),
        provider_ref: None,
        gross,
        tier: "1TB".into(),
        months: 12,
        evidence: Evidence::decode(evidence).expect("evidence"),
        business_vat_id: None,
        vat_id_confirmed: None,
        charged: None,
    }
}

/// A sale with the OSS in effect since 2025-01-01.
fn sale(evidence: &str, gross: Cents, day: &str) -> Entry {
    book_sale(&input(evidence, gross, day), &registered())
}

/// A seller registered for the OSS since 2025 (named apart from `returns::oss`, which the glob
/// import brings in: a local `oss` shadowed it).
fn registered() -> Context {
    Context {
        oss_since: Some(d("2025-01-01")),
        totals: YearTotals::default(),
    }
}

/// A business buyer with `vat_id`.
fn business(vat_id: &str, gross: Cents, day: &str) -> Entry {
    let mut s = input("FR,FR,FR", gross, day);
    s.business_vat_id = Some(vat_id.into());
    s.vat_id_confirmed = Some("WAPIAAAAZxyz0123".into());
    book_sale(&s, &registered())
}

/// The full reversal of `e` on `day`.
fn reverse(e: &Entry, day: &str) -> Entry {
    book_reversal(e, d(day), e.gross, None, None)
}

#[test]
fn the_ustva_puts_german_sales_in_kz_81_oss_and_non_eu_in_kz_45_and_businesses_in_kz_21() {
    let first = sale("DE,DE,DE", 499, "2026-10-01");
    let entries = vec![
        sale("DE,DE,DE", 499, "2026-09-30"),
        first.clone(),
        sale("DE,DE,DE", 499, "2026-10-02"),
        sale("DE,DE,DE", 499, "2026-10-03"),
        reverse(&first, "2026-10-20"),
        sale("FR,FR,FR", 4990, "2026-10-05"),
        sale("CH,CH,CH", 4990, "2026-10-06"),
        business("FR12345678901", 4990, "2026-10-07"),
    ];
    let october = Period::Month(Month::new(2026, 10));
    let u = ustva(&entries, october, 1000, 0);
    // German gross 998 -> VAT 1.59, net 8.39 -> Kz 81 = 8 euros, the form's tax 8 x 19 % = 1.52
    assert_eq!(u.kz81_euros, 8);
    assert_eq!(u.kz81_tax_cents, 152);
    assert_eq!(u.booked_vat_cents, 160);
    // OSS net 41.58 (FR) + non-EU 49.90 (CH) = 91.48
    assert_eq!(u.kz45_euros, 91);
    assert_eq!(u.kz21_euros, 49);
    assert_eq!(u.kz66_cents, 1000);
    assert_eq!(u.kz83_cents, 152 - 1000);
    assert_eq!(u.entries, 7);
    assert!(u.other_rates.is_empty());
    let quarter = ustva(&entries, Period::Quarter(q("2026-Q4")), 0, 0);
    assert_eq!((quarter.kz81_euros, quarter.kz83_cents), (8, 152));
    let september = ustva(&entries, Period::Month(Month::new(2026, 9)), 0, 0);
    assert_eq!((september.kz81_euros, september.kz81_tax_cents), (4, 76));
}

/// TAX-PLAN §9's OSS example: AT, FR (one sale reversed in the quarter, one of the quarter before
/// reversed now), GR, and a German and a Swiss sale that stay out.
fn quarter_four() -> Vec<Entry> {
    let fr_q3 = sale("FR,FR,FR", 4990, "2026-09-10");
    let fr_oct = sale("FR,FR,FR", 4990, "2026-10-03");
    vec![
        fr_q3.clone(),
        sale("FR,FR,FR", 4990, "2026-09-11"),
        sale("AT,AT,AT", 4990, "2026-10-02"),
        fr_oct.clone(),
        sale("FR,FR,FR", 4990, "2026-10-04"),
        sale("FR,FR,FR", 499, "2026-11-05"),
        sale("GR,GR,GR", 2990, "2026-10-06"),
        reverse(&fr_q3, "2026-11-02"),
        reverse(&fr_oct, "2026-12-01"),
        sale("DE,DE,DE", 4990, "2026-10-07"),
        sale("CH,CH,CH", 4990, "2026-10-08"),
    ]
}

/// `country rate gross net vat booked_vat entries`.
fn line_text(l: &OssLine) -> String {
    let (country, rate, gross) = (l.country, l.rate_permille, l.gross_cents);
    let (net, vat, booked, n) = (l.net_cents, l.vat_cents, l.booked_vat_cents, l.entries);
    format!("{country} {rate} {gross} {net} {vat} {booked} {n}")
}

fn declared_q3() -> Vec<Declared> {
    vec![Declared {
        country: c("FR"),
        quarter: q("2026-Q3"),
        vat_cents: 1664,
    }]
}

#[test]
fn the_oss_return_has_a_line_per_member_state_and_rate_and_corrects_the_earlier_quarter() {
    let r = oss(&quarter_four(), q("2026-Q4"), &declared_q3());
    let lines: Vec<String> = r.lines.iter().map(line_text).collect();
    assert_eq!(
        lines,
        [
            "AT 200 4990 4158 832 832 1",
            "FR 200 5489 4574 915 915 4",
            "GR 240 2990 2411 579 579 1",
        ]
    );
    assert_eq!(
        r.corrections,
        vec![OssCorrection {
            country: c("FR"),
            period: q("2026-Q3"),
            delta_vat_cents: -832,
            declared_before_cents: Some(1664),
            corrected_cents: Some(832),
        }]
    );
    let balances: Vec<String> = r
        .balances
        .iter()
        .map(|b| format!("{} {}", b.country, b.vat_cents))
        .collect();
    assert_eq!(balances.join(", "), "AT 832, FR 83, GR 579");
    assert_eq!(r.total_vat_cents, 1494);
    assert!(!r.nil);
}

#[test]
fn the_bzst_csv_lists_each_member_state_its_lines_and_then_the_corrections() {
    // the format of the BZSt portal's help, "Import von Umsätzen ... OSS EU-Regelung"
    let r = oss(&quarter_four(), q("2026-Q4"), &declared_q3());
    let want = "#v2.0\n\
                1,AT\n\
                2,AT,STANDARD,20.00,41.58,8.32\n\
                1,FR\n\
                2,FR,STANDARD,20.00,45.74,9.15\n\
                1,EL\n\
                2,EL,STANDARD,24.00,24.11,5.79\n\
                6,FR,2026,3,16.64,8.32\n";
    assert_eq!(oss_csv(&r).as_deref(), Ok(want));
}

#[test]
fn a_quarter_without_sales_is_a_nil_return() {
    let r = oss(&[], q("2026-Q4"), &[]);
    assert!(r.nil);
    assert_eq!(r.total_vat_cents, 0);
    assert_eq!(oss_csv(&r).as_deref(), Ok("#v2.0\n"));
}

#[test]
fn a_correction_needs_the_figures_filed_before() {
    let r = oss(&quarter_four(), q("2026-Q4"), &[]);
    assert_eq!(r.corrections[0].declared_before_cents, None);
    let err = oss_csv(&r).expect_err("no figures for FR 2026-Q3");
    assert!(err.contains("FR 2026-Q3"), "{err}");
}

#[test]
fn a_negative_balance_does_not_reduce_the_total() {
    let fr_q3 = sale("FR,FR,FR", 4990, "2026-09-10");
    let entries = vec![
        fr_q3.clone(),
        reverse(&fr_q3, "2026-10-10"),
        sale("AT,AT,AT", 4990, "2026-10-02"),
    ];
    let declared = [Declared {
        country: c("FR"),
        quarter: q("2026-Q3"),
        vat_cents: 832,
    }];
    let r = oss(&entries, q("2026-Q4"), &declared);
    let fr = r.balances.iter().find(|b| b.country == c("FR"));
    assert_eq!(fr.map(|b| b.vat_cents), Some(-832));
    assert_eq!(r.total_vat_cents, 832, "Part 5 has no negatives");
}

#[test]
fn the_gross_method_stays_within_a_cent_where_the_single_splits_drift() {
    let entries: Vec<Entry> = (0..1000)
        .map(|_| sale("FR,FR,FR", 499, "2026-10-10"))
        .collect();
    let r = oss(&entries, q("2026-Q4"), &[]);
    let line = &r.lines[0];
    assert_eq!(line.gross_cents, 499_000);
    assert_eq!(line.vat_cents, 83_167);
    assert_eq!(line.net_cents, 415_833);
    assert_eq!(line.booked_vat_cents, 83_000, "0.83 x 1000");
    // the BZSt checks the VAT against net x rate (EUR 5.00 tolerance)
    let off = (line.vat_cents * 1000 - line.net_cents * 200).abs();
    assert!(off <= 1000, "{off} thousandths of a cent");
}

#[test]
fn the_zm_sums_the_reverse_charge_services_by_vat_id() {
    let entries = vec![
        business("FR12345678901", 4990, "2026-10-01"),
        business("FR12345678901", 4990, "2026-11-01"),
        business("ATU12345678", 2990, "2026-10-02"),
        business("ATU12345678", 2990, "2026-09-02"),
        sale("FR,FR,FR", 4990, "2026-10-03"),
    ];
    let lines = zm(&entries, q("2026-Q4"));
    let got: Vec<String> = lines
        .iter()
        .map(|l| format!("{} {} {}", l.vat_id, l.net_cents, l.entries))
        .collect();
    assert_eq!(got.join(", "), "ATU12345678 2990 1, FR12345678901 9980 2");
}

#[test]
fn the_threshold_totals_count_consumers_in_other_member_states_per_year() {
    let entries = vec![
        sale("FR,FR,FR", 4990, "2025-05-01"),
        sale("FR,FR,FR", 4990, "2026-02-01"),
        sale("AT,AT,AT", 4990, "2026-03-01"),
        sale("DE,DE,DE", 4990, "2026-03-02"),
        sale("CH,CH,CH", 4990, "2026-03-03"),
    ];
    let t = threshold_totals(&entries, 2026);
    assert_eq!(t.previous, 4158);
    assert_eq!(t.current, 4158 * 2);
}

#[test]
fn the_non_eu_sales_and_the_turnover_count_their_window() {
    let entries = vec![
        sale("CH,CH,CH", 4990, "2026-05-01"),
        sale("CH,CH,CH", 2990, "2026-06-01"),
        sale("US,US,US", 499, "2026-06-02"),
        sale("CH,CH,CH", 999, "2024-01-01"),
        sale("DE,DE,DE", 499, "2026-06-03"),
    ];
    let from = d("2026-01-01");
    let to = d("2026-10-10");
    let got = non_eu_sales(&entries, from, to);
    assert_eq!(got, vec![(c("CH"), 7980), (c("US"), 499)]);
    assert_eq!(turnover(&entries, from, to), 7980 + 499 + 419);
}

#[test]
fn the_summary_sums_by_month_and_country_and_counts_what_needs_review() {
    let oct = sale("DE,DE,DE", 499, "2026-10-01");
    let entries = vec![
        oct.clone(),
        sale("FR,FR,LT", 4990, "2026-10-02"),
        sale("DE,DE,DE", 499, "2026-11-01"),
        reverse(&oct, "2026-11-02"),
        sale("-,-,-", 499, "2026-11-03"),
        sale("DE,DE,DE", 499, "2027-01-01"),
    ];
    let s = summary(&entries, d("2026-10-01"), d("2026-12-31"));
    let month = |m: &MonthSum| format!("{} {} {}", m.month, m.gross_cents, m.sales);
    let months: Vec<String> = s
        .months
        .iter()
        .map(|m| format!("{} {}", month(m), m.reversals))
        .collect();
    assert_eq!(months.join(", "), "2026-10 5489 2 0, 2026-11 499 2 1");
    let country = |x: &CountrySum| format!("{} {}", x.country, x.scheme.as_str());
    let countries: Vec<String> = s
        .countries
        .iter()
        .map(|x| format!("{} {}", country(x), x.gross_cents))
        .collect();
    assert_eq!(countries.join(", "), "DE domestic 998, FR oss 4990");
    assert_eq!((s.gross_cents, s.sales, s.reversals), (5988, 4, 1));
    assert_eq!(s.vat_cents, 80 + 832 + 80 - 80 + 80);
    assert_eq!((s.review, s.conflicts), (1, 1));
}

#[test]
fn a_sale_taxed_where_we_are_registered_outside_the_eu_is_not_taxable_here() {
    let mut s = input("GB,GB,GB", 1_200, "2026-10-05");
    s.checkout_id = "ck_gb".into();
    let e = crate::booking::book_sale_with(&s, &registered(), &[(c("GB"), 200)]);
    let u = ustva(&[e], Period::Month(Month::new(2026, 10)), 0, 0);
    // its net, without the UK VAT, in Kz 45; nothing owed in Germany
    assert_eq!((u.kz45_euros, u.kz81_euros, u.kz83_cents), (10, 0, 0));
}
