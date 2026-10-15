use super::*;
use crate::day::Day;
use crate::assets::{self, Asset, Method};
use crate::ledger::{Booking, Tax};
use crate::purchases::{Category, Invoice, Treatment};

fn d(s: &str) -> Day {
    Day::parse(s).expect("a day")
}

fn rent() -> Booking {
    Booking {
        day: d("2026-10-01"),
        doc: "WS-1001".into(),
        text: "Rack Rental B.V.; rent \"October\"".into(),
        debit: "5923".into(),
        credit: "1800".into(),
        amount: 51_400,
        tax: Tax::ReverseCharge { foreign: false },
        source: "invoice:7".into(),
    }
}

#[test]
fn the_bookings_csv_has_one_line_per_account_side_with_names_and_the_voucher() {
    let text = bookings_csv(&[rent()]);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(
        lines[0],
        "day;voucher;text;account;account_name;debit;credit;vat;source"
    );
    // the rent and its § 13b VAT, owed and deducted: four lines
    assert_eq!(lines.len(), 1 + 4);
    assert_eq!(
        lines[1],
        "2026-10-01;WS-1001;\"Rack Rental B.V.; rent \"\"October\"\"\";5923;Sonstige Leistungen eines \
         im anderen EU-Land ansässigen Unternehmers 19 % Vorsteuer und 19 % Umsatzsteuer;514.00;;\
         reverse_charge;invoice:7"
    );
    assert!(lines[3].starts_with("2026-10-01;WS-1001;"));
    assert!(lines[3].contains(";1407;"));
    assert!(text.ends_with('\n'));
}

#[test]
fn the_register_csv_lists_each_asset_with_its_years_figures() {
    let s = Asset {
        id: "s1".into(),
        kind: "server".into(),
        label: "Dell R740xd".into(),
        supplier: "Example B.V.".into(),
        invoice_ref: "INV-77".into(),
        acquired: d("2026-10-15"),
        cost: 360_000,
        method: Method::StraightLine,
        life_months: 36,
        installed_in: None,
        disposal: None,
    };
    let text = register_csv(&assets::register(&[s], 2026));
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(
        lines[0],
        "id;kind;label;supplier;invoice;acquired;method;life_months;cost;opening;addition;\
         depreciation;disposal;proceeds;closing;disposed;asset_account;depreciation_account"
    );
    assert_eq!(
        lines[1],
        "s1;server;Dell R740xd;Example B.V.;INV-77;2026-10-15;straight-line;36;3600.00;0.00;\
         3600.00;300.00;0.00;0.00;3300.00;;0690;6220"
    );
}

#[test]
fn the_invoices_csv_names_each_invoice_and_its_vat_month() {
    let inv = Invoice {
        id: "7".into(),
        supplier: "Rack Rental B.V.".into(),
        number: "WS-1001".into(),
        day: d("2026-09-28"),
        service_from: Some(d("2026-10-01")),
        service_to: Some(d("2026-10-31")),
        net: 51_400,
        vat: 0,
        treatment: Treatment::ReverseChargeEu,
        category: Category::Hosting,
        asset_id: None,
        paid: None,
        note: "rent October".into(),
    };
    let text = invoices_csv(&[inv]);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(
        lines[0],
        "id;supplier;invoice;day;service_from;service_to;net;vat;treatment;category;vat_month;\
         paid;asset;note"
    );
    assert_eq!(
        lines[1],
        "7;Rack Rental B.V.;WS-1001;2026-09-28;2026-10-01;2026-10-31;514.00;0.00;\
         reverse-charge-eu;hosting;2026-10;;;rent October"
    );
}
