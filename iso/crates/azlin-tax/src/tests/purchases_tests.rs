use super::*;
use crate::day::{Month, Period, Quarter};
use crate::returns;

fn d(s: &str) -> Day {
    Day::parse(s).expect("a day")
}

fn invoice(supplier: &str, day: &str, net: Cents, vat: Cents, t: Treatment) -> Invoice {
    Invoice {
        id: format!("{supplier}-{day}"),
        supplier: supplier.into(),
        number: format!("{supplier}-{day}"),
        day: d(day),
        service_from: None,
        service_to: None,
        net,
        vat,
        treatment: t,
        category: Category::Hosting,
        asset_id: None,
        paid: None,
        note: String::new(),
    }
}

fn october() -> Period {
    Period::Month(Month::new(2026, 10))
}

/// A rented server's rent for a month, invoiced on its first day.
fn rent(month: u32, day: &str) -> Invoice {
    let mut i = invoice("Rack Rental", day, 51_400, 0, Treatment::ReverseChargeEu);
    let m = Month::new(2026, month);
    i.service_from = Some(m.first_day());
    i.service_to = Some(m.last_day());
    i
}

#[test]
fn treatments_parse_from_the_inventorys_words() {
    assert_eq!(
        Treatment::parse("reverse-charge"),
        Some(Treatment::ReverseChargeEu)
    );
    assert_eq!(
        Treatment::parse("reverse-charge-eu"),
        Some(Treatment::ReverseChargeEu)
    );
    assert_eq!(
        Treatment::parse("reverse-charge-foreign"),
        Some(Treatment::ReverseChargeForeign)
    );
    assert_eq!(
        Treatment::parse("reverse-charge-non-eu"),
        Some(Treatment::ReverseChargeForeign)
    );
    assert_eq!(Treatment::parse("domestic-19"), Some(Treatment::Domestic19));
    assert_eq!(Treatment::parse("domestic-7"), Some(Treatment::Domestic7));
    assert_eq!(Treatment::parse("eu-goods"), Some(Treatment::EuGoods));
    assert_eq!(Treatment::parse("exempt"), Some(Treatment::Exempt));
    assert_eq!(Treatment::parse("none"), Some(Treatment::NoVat));
    assert_eq!(Treatment::parse("foreign-vat"), Some(Treatment::ForeignVat));
    assert_eq!(Treatment::parse("vat-free-please"), None);
    for t in Treatment::ALL {
        assert_eq!(Treatment::parse(t.as_str()), Some(t), "{t:?} round-trips");
    }
}

#[test]
fn a_rented_servers_rent_is_a_reverse_charge_service_of_the_month_it_was_rendered() {
    // § 13b (1) UStG: the tax arises at the end of the month the service was rendered
    let v = purchase_vat(&[rent(10, "2026-10-01")], october());
    assert_eq!(
        (v.kz46_euros, v.kz47_cents, v.kz67_cents),
        (514, 9_766, 9_766)
    );
    assert_eq!((v.kz66_cents, v.kz84_euros), (0, 0));
    assert_eq!(v.invoices, 1);
}

#[test]
fn a_rent_invoiced_in_advance_waits_for_its_month_unless_it_was_paid_first() {
    let mut early = rent(11, "2026-10-25");
    assert_eq!(tax_month(&early), Month::new(2026, 11));
    assert_eq!(
        purchase_vat(std::slice::from_ref(&early), october()).invoices,
        0
    );
    // § 13b (4) Satz 2 UStG: paid before the service, the tax arises with the payment
    early.paid = Some(d("2026-10-26"));
    assert_eq!(tax_month(&early), Month::new(2026, 10));
}

#[test]
fn a_us_service_is_reverse_charge_under_13b_2_in_kz_84_and_85() {
    // § 13b (2) Nr. 1 UStG: with the invoice, at the latest the month after the service
    let mut turso = invoice(
        "Turso",
        "2026-10-03",
        2_900,
        0,
        Treatment::ReverseChargeForeign,
    );
    turso.category = Category::Software;
    turso.service_from = Some(d("2026-09-03"));
    turso.service_to = Some(d("2026-10-02"));
    let v = purchase_vat(&[turso.clone()], october());
    assert_eq!((v.kz84_euros, v.kz85_cents, v.kz67_cents), (29, 551, 551));
    assert_eq!(v.kz46_euros, 0);
    // invoiced late: the month after the service at the latest
    turso.day = d("2026-12-15");
    assert_eq!(tax_month(&turso), Month::new(2026, 11));
}

#[test]
fn a_german_invoice_deducts_its_stated_vat_in_kz_66() {
    // § 15 (1) Satz 1 Nr. 1 UStG: the invoice is there and the service rendered
    let mut box_ = invoice("Box Host", "2026-10-02", 4_060, 771, Treatment::Domestic19);
    box_.service_from = Some(d("2026-10-01"));
    box_.service_to = Some(d("2026-10-31"));
    let v = purchase_vat(&[box_], october());
    assert_eq!(v.kz66_cents, 771);
}

#[test]
fn a_yearly_domain_paid_up_front_is_deducted_when_paid() {
    let mut domain = invoice("Registrar", "2026-10-05", 1_500, 285, Treatment::Domestic19);
    domain.category = Category::Domain;
    domain.service_from = Some(d("2026-10-05"));
    domain.service_to = Some(d("2027-10-04"));
    domain.paid = Some(d("2026-10-05"));
    assert_eq!(tax_month(&domain), Month::new(2026, 10));
    domain.paid = None;
    assert_eq!(
        tax_month(&domain),
        Month::new(2027, 10),
        "unpaid: once rendered"
    );
}

#[test]
fn disks_bought_from_a_dutch_shop_are_an_intra_eu_acquisition_in_kz_89_and_61() {
    // § 1a UStG, § 13 (1) Nr. 6 UStG: with the invoice, the form computes 19 % of Kz 89
    let mut disks = invoice(
        "Disk Shop B.V.",
        "2026-10-12",
        120_000,
        0,
        Treatment::EuGoods,
    );
    disks.category = Category::Asset;
    disks.asset_id = Some("k1".into());
    let v = purchase_vat(&[disks], october());
    assert_eq!(
        (v.kz89_euros, v.kz89_tax_cents, v.kz61_cents),
        (1_200, 22_800, 22_800)
    );
}

#[test]
fn bank_fees_and_insurance_carry_no_vat_and_no_kennzahl() {
    let mut bank = invoice("Bank", "2026-10-31", 900, 0, Treatment::Exempt);
    bank.category = Category::Bank;
    let v = purchase_vat(&[bank], october());
    assert_eq!(
        v,
        PurchaseVat {
            invoices: 1,
            ..PurchaseVat::default()
        }
    );
}

#[test]
fn foreign_vat_charged_by_mistake_is_not_deducted_and_is_flagged() {
    let wrong = invoice("Some B.V.", "2026-10-08", 1_000, 210, Treatment::ForeignVat);
    let v = purchase_vat(std::slice::from_ref(&wrong), october());
    assert_eq!((v.kz66_cents, v.not_deductible_cents), (0, 210));
    let f = check(&wrong);
    assert!(f.iter().any(|f| f.contains("not deductible")), "{f:?}");
}

#[test]
fn a_reverse_charge_invoice_that_shows_vat_is_flagged() {
    let wrong = invoice(
        "Rack Rental",
        "2026-10-01",
        51_400,
        9_766,
        Treatment::ReverseChargeEu,
    );
    assert!(!check(&wrong).is_empty());
}

#[test]
fn a_german_invoice_whose_vat_is_not_19_percent_of_its_net_is_flagged() {
    let off = invoice("Box Host", "2026-10-02", 4_060, 500, Treatment::Domestic19);
    assert!(!check(&off).is_empty());
    // a cent or two of rounding over the invoice's lines is fine
    let close = invoice("Box Host", "2026-10-02", 4_060, 772, Treatment::Domestic19);
    assert!(check(&close).is_empty(), "{:?}", check(&close));
}

#[test]
fn a_quarter_sums_its_three_months() {
    let all = vec![
        rent(10, "2026-10-01"),
        rent(11, "2026-11-01"),
        rent(12, "2026-12-01"),
    ];
    let q = purchase_vat(&all, Period::Quarter(Quarter::new(2026, 4)));
    assert_eq!((q.kz46_euros, q.invoices), (1_542, 3));
    assert_eq!(q.kz47_cents, 29_298);
}

#[test]
fn the_purchase_kennzahlen_reach_the_ustva_and_only_the_deductible_vat_lowers_kz_83() {
    let mut box_ = invoice("Box Host", "2026-10-02", 4_060, 771, Treatment::Domestic19);
    box_.service_to = Some(d("2026-10-31"));
    let purchases = purchase_vat(&[rent(10, "2026-10-01"), box_], october());
    let u = returns::ustva_with(&[], october(), &purchases, 0);
    assert_eq!(
        (u.kz46_euros, u.kz47_cents, u.kz67_cents),
        (514, 9_766, 9_766)
    );
    assert_eq!(u.kz66_cents, 771);
    // the reverse charge owes and deducts the same; the German VAT is a refund
    assert_eq!(u.kz83_cents, -771);
    // the old entry point still takes Kz 66 as given
    let given = returns::ustva(&[], october(), 1_000, 0);
    assert_eq!(
        (given.kz66_cents, given.kz83_cents, given.kz46_euros),
        (1_000, -1_000, 0)
    );
}

#[test]
fn the_known_suppliers_carry_their_vat_treatment_and_category() {
    let cf = known_supplier("cloudflare").expect("Cloudflare");
    assert_eq!(
        (cf.treatment, cf.category, cf.country),
        (Treatment::ReverseChargeForeign, Category::Hosting, "US")
    );
    let apple = known_supplier("Apple Distribution International Ltd.").expect("Apple");
    assert_eq!(apple.treatment, Treatment::ReverseChargeEu);
    assert_eq!(
        known_supplier("bundesanzeiger").map(|s| s.treatment),
        Some(Treatment::Domestic19)
    );
    assert!(
        known_supplier("a rented server").is_none(),
        "a server provider's treatment is the operator's to pick"
    );
    assert_eq!(
        known_supplier("turso").map(|s| s.treatment),
        Some(Treatment::ReverseChargeForeign)
    );
    assert_eq!(
        known_supplier("stripe").map(|s| s.treatment),
        Some(Treatment::Exempt)
    );
    assert!(known_supplier("a shop nobody knows").is_none());
}

#[test]
fn every_category_books_on_an_account_and_reverse_charged_infrastructure_on_the_automatic_one() {
    for c in Category::ALL {
        assert_eq!(Category::parse(c.as_str()), Some(c));
    }
    assert_eq!(
        expense_account(Category::Hosting, Treatment::ReverseChargeEu),
        skr04::SERVICES_EU_13B
    );
    assert_eq!(
        expense_account(Category::Hosting, Treatment::ReverseChargeForeign),
        skr04::SERVICES_FOREIGN_13B
    );
    assert_eq!(
        expense_account(Category::Hosting, Treatment::Domestic19),
        skr04::SERVICES_19
    );
    assert_eq!(
        expense_account(Category::Bank, Treatment::Exempt),
        skr04::BANK_FEES
    );
    assert_eq!(
        expense_account(Category::Legal, Treatment::Domestic19),
        skr04::LEGAL
    );
}
