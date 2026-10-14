use super::*;
use crate::day::Month;
use crate::ledger::{Booking, Tax};
use crate::purchases::{Category, Invoice, Treatment};
use crate::skr04;
use crate::yearend::{self, Settings};

fn d(s: &str) -> Day {
    Day::parse(s).expect("a day")
}

fn b(day: &str, debit: &str, credit: &str, amount: Cents, tax: Tax) -> Booking {
    Booking {
        day: d(day),
        doc: format!("D-{day}"),
        text: "t".into(),
        debit: debit.into(),
        credit: credit.into(),
        amount,
        tax,
        source: "manual:1".into(),
    }
}

/// The year-end tests' profitable year.
fn profitable() -> YearEnd {
    let mut all = vec![b(
        "2026-01-02",
        skr04::BANK,
        skr04::SUBSCRIBED_CAPITAL,
        100_000,
        Tax::None,
    )];
    for m in 1..=12 {
        all.push(b(
            &format!("2026-{m:02}-01"),
            skr04::SERVICES_EU_13B,
            skr04::BANK,
            51_400,
            Tax::ReverseCharge { foreign: false },
        ));
    }
    all.push(b(
        "2026-12-15",
        skr04::CLEARING,
        skr04::REVENUE_19,
        2_380_000,
        Tax::OutputVat {
            rate_permille: 190,
            vat: 380_000,
        },
    ));
    all.push(b(
        "2026-06-10",
        skr04::CORP_TAX,
        skr04::BANK,
        100_000,
        Tax::None,
    ));
    yearend::close(&all, 2026, &Settings::default())
}

fn company() -> Company {
    Company {
        name: "Azlin UG (haftungsbeschränkt)".into(),
        street: "Musterweg 1".into(),
        zip: "80331".into(),
        city: "München".into(),
        tax_number: "9143012345678".into(),
        vat_id: "DE123456789".into(),
        phone: String::new(),
        email: String::new(),
        register_court: "Amtsgericht München".into(),
        register_number: "HRB 123456".into(),
    }
}

#[test]
fn the_corporate_tax_return_adds_the_taxes_back_and_credits_the_prepayments() {
    let r = corporate_tax_return(&profitable());
    // the surplus plus the corporate tax, surcharge and trade tax, which are not deductible
    assert_eq!(r.net_income_cents, 971_109);
    assert_eq!(r.non_deductible_taxes_cents, 412_091);
    assert_eq!(r.income_cents, 1_383_200);
    assert_eq!(r.taxable_income_euros, 13_832);
    assert_eq!(
        (r.corporate_tax_cents, r.solidarity_cents),
        (207_480, 11_411)
    );
    assert_eq!(r.prepaid_cents, 100_000);
    assert_eq!(r.remaining_cents, 207_480 + 11_411 - 100_000);
    assert!(r.lines.iter().any(|l| l.label.contains("Einkommen")));
}

#[test]
fn the_trade_tax_return_states_the_base_amount_and_the_municipalitys_tax() {
    let r = trade_tax_return(&profitable(), 400);
    assert_eq!(r.trade_income_euros, 13_800);
    assert_eq!(r.base_cents, 48_300);
    assert_eq!(r.trade_tax_cents, 193_200);
    assert_eq!(r.hebesatz_percent, 400);
}

#[test]
fn the_annual_vat_return_sums_the_year_and_settles_against_the_prepayments() {
    let rent = |m: u32| Invoice {
        id: format!("r{m}"),
        supplier: "Rack Rental".into(),
        number: format!("WS-{m}"),
        day: Month::new(2026, m).first_day(),
        service_from: Some(Month::new(2026, m).first_day()),
        service_to: Some(Month::new(2026, m).last_day()),
        net: 51_400,
        vat: 0,
        treatment: Treatment::ReverseChargeEu,
        category: Category::Hosting,
        asset_id: None,
        paid: None,
        note: String::new(),
    };
    let invoices: Vec<Invoice> = (1..=12).map(rent).collect();
    let r = vat_annual(&[], &invoices, 2026, 1_000);
    assert_eq!((r.ustva.kz46_euros, r.ustva.kz47_cents), (6_168, 117_192));
    assert_eq!(r.ustva.kz83_cents, 0, "owed and deducted");
    assert_eq!(r.prepaid_cents, 1_000);
    assert_eq!(
        r.remaining_cents, -1_000,
        "the year's UStVAs paid more than it owes"
    );
}

#[test]
fn the_deposit_holds_the_micro_balance_sheet_and_the_statements_below_it() {
    let dep = deposit(&profitable(), &company());
    assert_eq!(dep.due, d("2027-12-31"));
    let html = &dep.html;
    assert!(html.contains("Azlin UG (haftungsbeschränkt)"));
    assert!(html.contains("Amtsgericht München"));
    assert!(html.contains("HRB 123456"));
    assert!(html.contains("Bilanz zum 31.12.2026"));
    assert!(html.contains("Gezeichnetes Kapital"));
    // § 264 (1) Satz 5 HGB: no notes, the statements go below the balance sheet
    assert!(html.contains("Haftungsverhältnisse"));
    assert!(html.contains("Organmitglieder"));
    // a micro company deposits no income statement (§ 326 (2) HGB)
    assert!(!html.contains("Umsatzerlöse"));
    assert!(dep.lines.iter().any(|l| l.0 == "A" && l.2 == 0));
}

#[test]
fn the_transparency_register_checklist_names_what_to_enter_and_stores_nothing() {
    let steps = transparency_checklist(&company());
    assert!(steps.iter().any(|s| s.contains("transparenzregister.de")));
    assert!(steps.iter().any(|s| s.contains("§ 19 (1) GwG")));
    assert!(steps.iter().any(|s| s.contains("never stored")));
}
