use super::*;
use crate::assets::Disposal;
use crate::booking::{book_reversal, book_sale, Context, SaleInput};
use crate::evidence::Evidence;
use crate::journal::Kind;
use crate::threshold::YearTotals;

fn d(s: &str) -> Day {
    Day::parse(s).expect("a day")
}

fn sale_of(evidence: &str, gross: Cents, day: &str) -> Entry {
    let input = SaleInput {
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
    };
    let ctx = Context {
        oss_since: Some(d("2025-01-01")),
        totals: YearTotals::default(),
    };
    book_sale(&input, &ctx)
}

fn sums(lines: &[Line]) -> Vec<(String, Cents, Cents)> {
    lines
        .iter()
        .map(|l| (l.account.clone(), l.debit, l.credit))
        .collect()
}

fn l(account: &str, debit: Cents, credit: Cents) -> (String, Cents, Cents) {
    (account.to_string(), debit, credit)
}

fn invoice(net: Cents, vat: Cents, t: Treatment, c: Category, day: &str) -> Invoice {
    Invoice {
        id: "1".into(),
        supplier: "Supplier".into(),
        number: "R-1".into(),
        day: d(day),
        service_from: None,
        service_to: None,
        net,
        vat,
        treatment: t,
        category: c,
        asset_id: None,
        paid: Some(d(day)),
        note: String::new(),
    }
}

fn asset(id: &str, cost: Cents, day: &str, method: Method, life: u32) -> Asset {
    Asset {
        id: id.into(),
        kind: "server".into(),
        label: format!("server {id}"),
        supplier: "Shop".into(),
        invoice_ref: "R-1".into(),
        acquired: d(day),
        cost,
        method,
        life_months: life,
        installed_in: None,
        disposal: None,
    }
}

#[test]
fn a_german_sale_books_its_gross_on_the_clearing_account_and_splits_out_the_vat() {
    let s = DatevSettings::skr04();
    let b = sale(&sale_of("DE,DE,DE", 1_190, "2026-10-05"), &s);
    assert_eq!(
        sums(&b.lines()),
        vec![
            l(skr04::CLEARING, 1_190, 0),
            l(skr04::REVENUE_19, 0, 1_000),
            l(skr04::OUTPUT_VAT_19, 0, 190)
        ]
    );
    assert_eq!(b.source, "sale:0");
}

#[test]
fn an_oss_sale_owes_its_vat_to_the_bzst_account() {
    let b = sale(
        &sale_of("FR,FR,FR", 1_200, "2026-10-05"),
        &DatevSettings::skr04(),
    );
    assert_eq!(
        sums(&b.lines()),
        vec![
            l(skr04::CLEARING, 1_200, 0),
            l(skr04::REVENUE_OSS, 0, 1_000),
            l(skr04::OUTPUT_VAT_OSS, 0, 200)
        ]
    );
}

#[test]
fn a_reversal_swaps_the_sides() {
    let s = DatevSettings::skr04();
    let original = sale_of("DE,DE,DE", 1_190, "2026-10-05");
    let back = book_reversal(&original, d("2026-10-20"), 1_190, None, None);
    assert_eq!(
        sums(&sale(&back, &s).lines()),
        vec![
            l(skr04::CLEARING, 0, 1_190),
            l(skr04::REVENUE_19, 1_000, 0),
            l(skr04::OUTPUT_VAT_19, 190, 0)
        ]
    );
}

#[test]
fn a_rented_servers_rent_books_on_the_automatic_13b_account_and_owes_and_deducts_the_same_vat() {
    let rent = invoice(
        51_400,
        0,
        Treatment::ReverseChargeEu,
        Category::Hosting,
        "2026-10-01",
    );
    let b = purchases(&[rent], &[]);
    assert_eq!(b.len(), 1);
    assert_eq!(
        sums(&b[0].lines()),
        vec![
            l(skr04::SERVICES_EU_13B, 51_400, 0),
            l(skr04::BANK, 0, 51_400),
            l(skr04::INPUT_VAT_13B, 9_766, 0),
            l(skr04::OUTPUT_VAT_13B, 0, 9_766)
        ]
    );
}

#[test]
fn an_invoice_paid_later_goes_through_the_payables() {
    let mut box_ = invoice(
        4_060,
        771,
        Treatment::Domestic19,
        Category::Hosting,
        "2026-10-02",
    );
    box_.paid = Some(d("2026-10-16"));
    let b = purchases(&[box_], &[]);
    assert_eq!(b.len(), 2);
    assert_eq!(
        sums(&b[0].lines()),
        vec![
            l(skr04::SERVICES_19, 4_060, 0),
            l(skr04::INPUT_VAT_19, 771, 0),
            l(skr04::PAYABLES, 0, 4_831)
        ]
    );
    assert_eq!(b[1].day, d("2026-10-16"));
    assert_eq!(
        sums(&b[1].lines()),
        vec![l(skr04::PAYABLES, 4_831, 0), l(skr04::BANK, 0, 4_831)]
    );
    // still open: it stays a payable
    let mut open = invoice(
        4_060,
        771,
        Treatment::Domestic19,
        Category::Hosting,
        "2026-10-02",
    );
    open.paid = None;
    assert_eq!(purchases(&[open], &[]).len(), 1);
}

#[test]
fn a_server_bought_from_an_eu_shop_is_an_asset_with_the_acquisition_vat() {
    let s1 = asset("s1", 300_000, "2026-10-01", Method::StraightLine, 36);
    let mut inv = invoice(
        300_000,
        0,
        Treatment::EuGoods,
        Category::Asset,
        "2026-10-01",
    );
    inv.asset_id = Some("s1".into());
    let b = purchases(&[inv], &[s1]);
    assert_eq!(
        sums(&b[0].lines()),
        vec![
            l(skr04::EQUIPMENT, 300_000, 0),
            l(skr04::BANK, 0, 300_000),
            l(skr04::INPUT_VAT_EU_GOODS, 57_000, 0),
            l(skr04::OUTPUT_VAT_EU_GOODS, 0, 57_000)
        ]
    );
}

#[test]
fn a_low_value_asset_bought_in_germany_books_on_the_gwg_account_with_input_vat() {
    let g = asset("g1", 50_000, "2026-03-02", Method::Immediate, 0);
    let mut inv = invoice(
        50_000,
        9_500,
        Treatment::Domestic19,
        Category::Asset,
        "2026-03-02",
    );
    inv.asset_id = Some("g1".into());
    let b = purchases(&[inv], &[g]);
    assert_eq!(
        sums(&b[0].lines()),
        vec![
            l(skr04::GWG, 50_000, 0),
            l(skr04::INPUT_VAT_19, 9_500, 0),
            l(skr04::BANK, 0, 59_500)
        ]
    );
}

#[test]
fn foreign_vat_charged_by_mistake_is_a_cost_of_its_own() {
    let inv = invoice(
        1_000,
        210,
        Treatment::ForeignVat,
        Category::Software,
        "2026-10-08",
    );
    let b = purchases(&[inv], &[]);
    assert_eq!(b.len(), 2);
    assert_eq!(b[1].debit, skr04::NON_DEDUCTIBLE_VAT);
    assert_eq!(b[1].amount, 210);
}

#[test]
fn the_years_write_off_books_each_asset_on_its_accounts_at_the_year_end() {
    let all = vec![asset("s1", 360_000, "2026-01-01", Method::StraightLine, 36)];
    let b = depreciation(&assets::register(&all, 2026));
    assert_eq!(b.len(), 1);
    assert_eq!(b[0].day, d("2026-12-31"));
    assert_eq!(
        sums(&b[0].lines()),
        vec![
            l(skr04::DEPRECIATION, 120_000, 0),
            l(skr04::EQUIPMENT, 0, 120_000)
        ]
    );
}

#[test]
fn a_disposal_books_the_book_value_out_and_the_proceeds_with_vat() {
    let mut k = asset("k1", 36_000, "2026-01-10", Method::StraightLine, 36);
    k.kind = "disk".into();
    k.disposal = Some(Disposal {
        day: d("2027-06-05"),
        proceeds: 5_000,
        reason: "sold for parts".into(),
    });
    let b = depreciation(&assets::register(&[k], 2027));
    // the write-off through June, the book value out at a loss, the proceeds with 19 %
    assert_eq!(b.len(), 3);
    assert_eq!((b[0].amount, b[0].day), (6_000, d("2027-06-05")));
    assert_eq!(
        sums(&b[1].lines()),
        vec![
            l(skr04::ASSET_OUT_LOSS, 18_000, 0),
            l(skr04::EQUIPMENT, 0, 18_000)
        ]
    );
    assert_eq!(
        sums(&b[2].lines()),
        vec![
            l(skr04::BANK, 5_950, 0),
            l(skr04::ASSET_SALE_LOSS, 0, 5_000),
            l(skr04::OUTPUT_VAT_19, 0, 950)
        ]
    );
}

#[test]
fn tax_payments_clear_the_prepayments_and_the_oss_vat_and_a_refund_comes_back() {
    let b = tax_payments(&[
        TaxPayment {
            day: d("2026-11-10"),
            what: TaxPaid::Ustva,
            amount: 1_000,
            reference: "ustva 2026-10".into(),
        },
        TaxPayment {
            day: d("2027-01-31"),
            what: TaxPaid::Oss,
            amount: 1_494,
            reference: "oss 2026-Q4".into(),
        },
        TaxPayment {
            day: d("2026-12-10"),
            what: TaxPaid::Ustva,
            amount: -771,
            reference: "ustva 2026-11".into(),
        },
    ]);
    assert_eq!(
        sums(&b[0].lines()),
        vec![
            l(skr04::VAT_PREPAYMENTS, 1_000, 0),
            l(skr04::BANK, 0, 1_000)
        ]
    );
    assert_eq!(b[1].debit, skr04::OUTPUT_VAT_OSS);
    assert_eq!(
        sums(&b[2].lines()),
        vec![l(skr04::VAT_PREPAYMENTS, 0, 771), l(skr04::BANK, 771, 0)]
    );
}

#[test]
fn every_booking_balances_and_the_balances_sum_to_zero() {
    let s = DatevSettings::skr04();
    let mut all = sales(
        &[
            sale_of("DE,DE,DE", 1_190, "2026-10-05"),
            sale_of("FR,FR,FR", 1_200, "2026-10-06"),
        ],
        &s,
    );
    all.extend(purchases(
        &[
            invoice(
                51_400,
                0,
                Treatment::ReverseChargeEu,
                Category::Hosting,
                "2026-10-01",
            ),
            invoice(900, 0, Treatment::Exempt, Category::Bank, "2026-10-31"),
        ],
        &[],
    ));
    for b in &all {
        let lines = b.lines();
        let debit: Cents = lines.iter().map(|l| l.debit).sum();
        let credit: Cents = lines.iter().map(|l| l.credit).sum();
        assert_eq!(debit, credit, "{b:?}");
    }
    let bal = balances(&all, d("2026-01-01"), d("2026-12-31"));
    assert_eq!(bal.values().sum::<Cents>(), 0);
    assert_eq!(bal.get(skr04::BANK), Some(&-52_300));
    assert!(check(&all).is_empty(), "{:?}", check(&all));
}

#[test]
fn the_trial_balance_names_each_account() {
    let all = purchases(
        &[invoice(
            900,
            0,
            Treatment::Exempt,
            Category::Bank,
            "2026-10-31",
        )],
        &[],
    );
    let t = trial_balance(&all, d("2026-01-01"), d("2026-12-31"));
    let bank = t
        .iter()
        .find(|l| l.account == skr04::BANK)
        .expect("the bank");
    assert_eq!(
        (bank.name.as_str(), bank.credit, bank.balance),
        ("Bank", 900, -900)
    );
    let fees = t
        .iter()
        .find(|l| l.account == skr04::BANK_FEES)
        .expect("the fees");
    assert_eq!(fees.name, "Nebenkosten des Geldverkehrs");
}

#[test]
fn a_booking_outside_the_chart_or_without_its_voucher_is_flagged() {
    let bad = Booking {
        day: d("2026-10-01"),
        doc: String::new(),
        text: "?".into(),
        debit: "12345".into(),
        credit: skr04::BANK.into(),
        amount: 100,
        tax: Tax::None,
        source: "manual:1".into(),
    };
    let found = check(&[bad]);
    assert_eq!(found.len(), 2, "{found:?}");
}

#[test]
fn a_manual_booking_reads_back_from_its_stored_json() {
    let b = Booking {
        day: d("2026-11-02"),
        doc: "KA-1".into(),
        text: "Stammkapital eingezahlt".into(),
        debit: skr04::BANK.into(),
        credit: skr04::SUBSCRIBED_CAPITAL.into(),
        amount: 100_000,
        tax: Tax::InputVat {
            rate_permille: 190,
            vat: 0,
        },
        source: "manual:1".into(),
    };
    let text = serde_json::to_string(&b).expect("json");
    assert!(text.contains(r#""kind":"input_vat""#), "{text}");
    let back: Booking = serde_json::from_str(&text).expect("back");
    assert_eq!(back, b);
    let plain: Booking = serde_json::from_str(
        r#"{"day":20759,"doc":"KA-1","text":"x","debit":"1800","credit":"2900","amount":100}"#,
    )
    .expect("tax and source default");
    assert_eq!(plain.tax, Tax::None);
}

#[test]
fn a_sale_where_we_are_registered_owes_the_foreign_vat_on_its_own_account() {
    let input = SaleInput {
        day: d("2026-10-05"),
        kind: Kind::Sale,
        checkout_id: "ck_gb".into(),
        event_id: None,
        provider: None,
        method: Some("card".into()),
        provider_ref: None,
        gross: 1_200,
        tier: "1TB".into(),
        months: 12,
        evidence: Evidence::decode("GB,GB,GB").expect("evidence"),
        business_vat_id: None,
        vat_id_confirmed: None,
        charged: None,
    };
    let ctx = Context {
        oss_since: Some(d("2025-01-01")),
        totals: YearTotals::default(),
    };
    let gb = Country::parse("GB").expect("GB");
    let e = crate::booking::book_sale_with(&input, &ctx, &[(gb, 200)]);
    let b = sale(&e, &DatevSettings::skr04());
    assert_eq!(
        sums(&b.lines()),
        vec![
            l(skr04::CLEARING, 1_200, 0),
            l(skr04::REVENUE_NON_EU, 0, 1_000),
            l(skr04::FOREIGN_VAT, 0, 200)
        ]
    );
}
