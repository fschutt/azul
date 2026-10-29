use super::*;
use crate::ledger::{Booking, Tax};

fn d(s: &str) -> Day {
    Day::parse(s).expect("a day")
}

fn b(day: &str, debit: &str, credit: &str, amount: Cents, tax: Tax, source: &str) -> Booking {
    Booking {
        day: d(day),
        doc: format!("{source}-{day}"),
        text: source.into(),
        debit: debit.into(),
        credit: credit.into(),
        amount,
        tax,
        source: source.into(),
    }
}

fn settings() -> Settings {
    Settings {
        hebesatz_percent: 400,
        ug: true,
        closing_costs_cents: 0,
    }
}

/// The capital paid in on founding.
fn capital(day: &str, cents: Cents) -> Booking {
    b(
        day,
        skr04::BANK,
        skr04::SUBSCRIBED_CAPITAL,
        cents,
        Tax::None,
        "manual:capital",
    )
}

/// A month of A rented server's rent, reverse-charged, from the bank.
fn rent(day: &str) -> Booking {
    b(
        day,
        skr04::SERVICES_EU_13B,
        skr04::BANK,
        51_400,
        Tax::ReverseCharge { foreign: false },
        "invoice:rent",
    )
}

/// German sales of `net` (19 % on top) paid out to the bank at once.
fn sales_paid_out(day: &str, net: Cents) -> Vec<Booking> {
    let vat = net * 19 / 100;
    vec![
        b(
            day,
            skr04::CLEARING,
            skr04::REVENUE_19,
            net + vat,
            Tax::OutputVat {
                rate_permille: 190,
                vat,
            },
            "sale:1",
        ),
        b(
            day,
            skr04::BANK,
            skr04::CLEARING,
            net + vat,
            Tax::None,
            "manual:payout",
        ),
    ]
}

/// A year of rent and EUR 20,000 net of sales: EUR 13,832 before taxes.
fn profitable_year(year: i64) -> Vec<Booking> {
    let mut out = Vec::new();
    for m in 1..=12 {
        out.push(rent(&format!("{year}-{m:02}-01")));
    }
    out.extend(sales_paid_out(&format!("{year}-12-15"), 2_000_000));
    out
}

/// Founded in November 2026 with EUR 1,000, a EUR 5,000 shareholder loan, two months of rent.
fn first_year_with_a_loss() -> Vec<Booking> {
    vec![
        capital("2026-11-02", 100_000),
        b(
            "2026-11-02",
            skr04::BANK,
            skr04::SHAREHOLDER_LIABILITIES,
            500_000,
            Tax::None,
            "manual:loan",
        ),
        rent("2026-11-01"),
        rent("2026-12-01"),
    ]
}

fn position<'a>(list: &'a [Position], key: &str) -> &'a Position {
    list.iter()
        .find(|p| p.key == key)
        .unwrap_or_else(|| panic!("no position {key} in {list:?}"))
}

#[test]
fn a_profitable_year_owes_corporate_and_trade_tax_and_fills_the_ug_reserve() {
    let mut all = vec![capital("2026-01-02", 100_000)];
    all.extend(profitable_year(2026));
    let y = close(&all, 2026, &settings());
    let t = &y.taxes;
    assert_eq!(t.profit_before_tax_cents, 1_383_200);
    // § 23 (1) KStG: 15 % of the income in whole euros
    assert_eq!(t.taxable_income_euros, 13_832);
    assert_eq!(t.corporate_tax_cents, 207_480);
    // § 4 SolZG: 5.5 %, cent fractions dropped
    assert_eq!(t.solidarity_cents, 11_411);
    // § 11 GewStG: down to whole 100 euros, no allowance for a corporation, 3.5 %, 400 %
    assert_eq!(t.trade_income_euros, 13_800);
    assert_eq!(t.trade_tax_base_cents, 48_300);
    assert_eq!(t.trade_tax_cents, 193_200);
    assert_eq!(y.net_income_cents, 1_383_200 - 412_091);
    // § 5a (3) GmbHG: a quarter of the surplus into the legal reserve
    assert_eq!(y.reserve.allocation_cents, 242_777);
    let eq = &y.balance_sheet.equity_liabilities;
    assert_eq!(position(eq, "A.I").cents, 100_000);
    assert_eq!(position(eq, "A.III").cents, 242_777);
    assert_eq!(position(eq, "A.IV").cents, 971_109 - 242_777);
    assert_eq!(position(eq, "B").cents, 412_091, "the tax provisions");
    assert_eq!(position(eq, "C").cents, 380_000, "the VAT owed");
    assert_eq!(position(&y.balance_sheet.assets, "B.IV").cents, 1_863_200);
    assert_eq!(
        y.balance_sheet.total_assets_cents,
        y.balance_sheet.total_equity_liabilities_cents
    );
    assert!(y.findings.is_empty(), "{:?}", y.findings);
}

#[test]
fn the_income_statement_has_the_eight_lines_of_a_micro_company() {
    let mut all = vec![capital("2026-01-02", 100_000)];
    all.extend(profitable_year(2026));
    let y = close(&all, 2026, &settings());
    let keys: Vec<&str> = y
        .income_statement
        .lines
        .iter()
        .map(|p| p.key.as_str())
        .collect();
    assert_eq!(keys, vec!["1", "2", "3", "4", "5", "6", "7", "8"]);
    let gu = &y.income_statement.lines;
    assert_eq!(position(gu, "1").cents, 2_000_000);
    assert_eq!(
        position(gu, "3").cents,
        -616_800,
        "the rent is a purchased service"
    );
    assert_eq!(position(gu, "7").cents, -412_091);
    assert_eq!(position(gu, "8").cents, 971_109);
    assert!(y.micro.micro);
}

#[test]
fn a_first_year_loss_owes_no_tax_and_an_equity_used_up_shows_as_a_deficit() {
    let y = close(&first_year_with_a_loss(), 2026, &settings());
    assert_eq!(y.net_income_cents, -102_800);
    assert_eq!(y.taxes.corporate_tax_cents + y.taxes.trade_tax_cents, 0);
    assert_eq!(y.reserve.allocation_cents, 0);
    let bs = &y.balance_sheet;
    // § 268 (3) HGB: the equity a loss used up appears on the assets' side
    assert_eq!(position(&bs.assets, "E").cents, 2_800);
    assert_eq!(position(&bs.equity_liabilities, "A").cents, 0);
    assert_eq!(position(&bs.equity_liabilities, "C").cents, 500_000);
    assert_eq!(bs.total_assets_cents, 500_000);
    assert_eq!(bs.total_assets_cents, bs.total_equity_liabilities_cents);
    // the capital is lost: § 49 (3) GmbHG and the over-indebtedness test (§ 19 InsO)
    assert!(
        y.findings.iter().any(|f| f.contains("49 (3)")),
        "{:?}",
        y.findings
    );
    assert!(
        y.findings.iter().any(|f| f.contains("19 InsO")),
        "{:?}",
        y.findings
    );
}

#[test]
fn the_loss_is_carried_forward_into_the_next_years_taxes_and_reserve() {
    let mut all = first_year_with_a_loss();
    all.extend(profitable_year(2027));
    let y = close(&all, 2027, &settings());
    let t = &y.taxes;
    assert_eq!(t.loss_used_cents, 102_800);
    assert_eq!(t.taxable_income_euros, 12_804);
    assert_eq!(
        (t.corporate_tax_cents, t.solidarity_cents),
        (192_060, 10_563)
    );
    assert_eq!(t.trade_income_euros, 12_800);
    assert_eq!(t.trade_tax_cents, 179_200);
    assert_eq!(y.net_income_cents, 1_001_377);
    // a quarter of the surplus less the loss carried from the year before
    assert_eq!(y.reserve.loss_carried_before_cents, 102_800);
    assert_eq!(y.reserve.allocation_cents, 224_644);
    let eq = &y.balance_sheet.equity_liabilities;
    assert_eq!(position(eq, "A.IV").cents, -102_800 + 1_001_377 - 224_644);
    assert_eq!(
        y.balance_sheet.total_assets_cents,
        y.balance_sheet.total_equity_liabilities_cents
    );
}

#[test]
fn input_vat_without_sales_is_a_receivable() {
    let mut all = first_year_with_a_loss();
    all.push(b(
        "2026-12-02",
        skr04::SERVICES_19,
        skr04::BANK,
        4_831,
        Tax::InputVat {
            rate_permille: 190,
            vat: 771,
        },
        "invoice:box",
    ));
    let y = close(&all, 2026, &settings());
    assert_eq!(position(&y.balance_sheet.assets, "B.II").cents, 771);
}

#[test]
fn tax_prepayments_lower_the_provisions_not_the_tax() {
    let mut all = vec![capital("2026-01-02", 100_000)];
    all.extend(profitable_year(2026));
    all.push(b(
        "2026-06-10",
        skr04::CORP_TAX,
        skr04::BANK,
        100_000,
        Tax::None,
        "manual:kst",
    ));
    all.push(b(
        "2026-06-15",
        skr04::TRADE_TAX,
        skr04::BANK,
        50_000,
        Tax::None,
        "manual:gewst",
    ));
    let y = close(&all, 2026, &settings());
    assert_eq!(y.taxes.corporate_tax_cents, 207_480);
    assert_eq!(
        y.taxes.corporate_provision_cents,
        207_480 + 11_411 - 100_000
    );
    assert_eq!(y.taxes.trade_provision_cents, 193_200 - 50_000);
    assert_eq!(y.net_income_cents, 971_109);
    let provisions: Cents = y.closing.iter().map(|b| b.amount).sum();
    assert_eq!(provisions, 207_480 + 11_411 - 100_000 + 193_200 - 50_000);
}

#[test]
fn posted_closing_bookings_are_not_computed_twice() {
    let mut all = vec![capital("2026-01-02", 100_000)];
    all.extend(profitable_year(2026));
    let before = close(&all, 2026, &settings());
    assert!(!before.posted);
    all.extend(before.closing.clone());
    let after = close(&all, 2026, &settings());
    assert!(after.posted);
    assert_eq!(after.net_income_cents, before.net_income_cents);
    assert_eq!(after.balance_sheet, before.balance_sheet);
    assert!(after.closing.is_empty(), "nothing left to post");
}

#[test]
fn the_closing_costs_are_a_provision_before_the_taxes() {
    let mut all = vec![capital("2026-01-02", 100_000)];
    all.extend(profitable_year(2026));
    let mut s = settings();
    s.closing_costs_cents = 5_000;
    let y = close(&all, 2026, &s);
    assert_eq!(y.taxes.profit_before_tax_cents, 1_383_200 - 5_000);
    assert!(y
        .closing
        .iter()
        .any(|b| b.debit == skr04::CLOSING_COSTS && b.credit == skr04::CLOSING_COST_PROVISION));
}

#[test]
fn the_corporate_tax_rate_falls_from_2028() {
    assert_eq!(corporate_tax_permille(2027), 150);
    assert_eq!(corporate_tax_permille(2028), 140);
    assert_eq!(corporate_tax_permille(2032), 100);
    assert_eq!(corporate_tax_permille(2040), 100);
}

#[test]
fn a_large_loss_carried_offsets_a_million_in_full_and_then_seventy_percent() {
    // § 10d (2) EStG for 2024 to 2027
    assert_eq!(loss_offset(50_000_000, 10_000_000, 700), 10_000_000);
    assert_eq!(
        loss_offset(300_000_000, 500_000_000, 700),
        100_000_000 + 140_000_000
    );
    assert_eq!(loss_offset(-5, 100, 700), 0);
}

// cents written as euros and cents (449_999_00 is EUR 449,999.00)
#[allow(clippy::inconsistent_digit_grouping)]
#[test]
fn the_micro_company_test_uses_the_2024_thresholds() {
    // § 267a (1) HGB: at most two of EUR 450,000 total assets, EUR 900,000 revenue, 10 staff
    assert!(micro_company(449_999_00, 900_000_00, 0));
    assert!(
        micro_company(500_000_00, 800_000_00, 0),
        "only one exceeded"
    );
    assert!(!micro_company(500_000_00, 950_000_00, 0));
}
