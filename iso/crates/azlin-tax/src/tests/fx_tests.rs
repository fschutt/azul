//! Sales in other currencies in the books: the euros their provider settled them for, and the
//! VAT returns' own euros at the rates § 16 (6) UStG names: the ECB's rate of the period's last
//! day (or the next publication) for the OSS, the BMF's monthly average (the mean of the ECB's
//! days, rounded to the ECB's decimals) for the UStVA, the provider's own rate only where neither
//! publishes one.

use azul_pay_methods::currency::parse_ecb;

use crate::booking::{book_reversal_in, book_sale, Context, SaleInput};
use crate::country::Country;
use crate::day::{Day, Quarter};
use crate::evidence::Evidence;
use crate::fx::{vat_view, EcbDays};
use crate::journal::{self, Charged, Entry, Kind, Scheme, GENESIS};
use crate::money::Cents;
use crate::returns;
use crate::threshold::YearTotals;

fn d(s: &str) -> Day {
    Day::parse(s).expect("a day")
}

fn ctx(oss: bool) -> Context {
    Context {
        oss_since: oss.then(|| d("2026-01-01")),
        totals: YearTotals::default(),
    }
}

fn input(evidence: &str, currency: &str, charged: Cents, eur: Cents, day: &str) -> SaleInput {
    SaleInput {
        day: d(day),
        kind: Kind::Sale,
        checkout_id: "ck_fx".into(),
        event_id: Some(1),
        provider: Some("stripe".into()),
        method: Some("card".into()),
        provider_ref: Some("pi_1".into()),
        gross: eur,
        tier: "1TB".into(),
        months: 12,
        evidence: Evidence::decode(evidence).expect("evidence"),
        business_vat_id: None,
        vat_id_confirmed: None,
        charged: Some(Charged {
            currency: currency.into(),
            gross: charged,
        }),
    }
}

/// A yearly 1TB plan bought on `day` for `charged` minor units of `currency` and settled for
/// `eur` cents, through the OSS, sealed as entry 1.
fn sale_in(evidence: &str, currency: &str, charged: Cents, eur: Cents, day: &str) -> Entry {
    journal::seal(
        book_sale(&input(evidence, currency, charged, eur, day), &ctx(true)),
        1,
        GENESIS,
    )
}

fn zloty(gross: Cents) -> Option<Charged> {
    Some(Charged {
        currency: "PLN".into(),
        gross,
    })
}

fn days(xml: &str) -> EcbDays {
    EcbDays::from_parsed(&parse_ecb(xml).expect("rates")).expect("days")
}

const Q4_END: &str = "<Cube><Cube time='2026-12-31'><Cube currency='PLN' rate='4.3000'/>\
<Cube currency='CHF' rate='0.9400'/></Cube><Cube time='2026-12-30'><Cube currency='PLN' rate='4.2000'/></Cube>\
<Cube time='2026-09-30'><Cube currency='PLN' rate='4.2000'/></Cube></Cube>";

#[test]
fn a_zloty_sale_books_the_euros_its_provider_settled_and_keeps_the_zloty() {
    let e = sale_in("PL,PL,PL", "PLN", 26_199, 5_994, "2026-10-20");
    assert_eq!(e.country, Country::parse("PL").expect("PL"));
    assert_eq!((e.scheme, e.rate_permille), (Scheme::Oss, 230));
    assert_eq!(e.gross, 5_994, "the books carry the euros that arrived");
    assert_eq!(e.vat, crate::money::vat_in_gross(5_994, 230));
    assert_eq!(e.charged, zloty(26_199));
}

#[test]
fn the_oss_return_reads_a_zloty_sale_at_the_ecb_rate_of_the_quarter_s_last_day() {
    let e = sale_in("PL,PL,PL", "PLN", 26_199, 5_994, "2026-10-20");
    let view = vat_view(std::slice::from_ref(&e), &days(Q4_END));
    assert!(view.missing.is_empty(), "{:?}", view.missing);
    // 261.99 zloty / 4.3000 = 60.93 euros, not the 59.94 the provider paid out
    assert_eq!(view.entries[0].gross, 6_093);
    assert_eq!(view.entries[0].vat, crate::money::vat_in_gross(6_093, 230));
    assert_eq!(view.entries[0].charged, zloty(26_199));
    let r = returns::oss(&view.entries, Quarter::new(2026, 4), &[]);
    assert_eq!(r.lines[0].gross_cents, 6_093);
}

#[test]
fn a_quarter_whose_last_day_has_no_rates_uses_the_next_publication() {
    let xml = "<Cube><Cube time='2027-01-04'><Cube currency='PLN' rate='4.4000'/></Cube>\
               <Cube time='2026-12-30'><Cube currency='PLN' rate='4.2000'/></Cube></Cube>";
    let e = sale_in("PL,PL,PL", "PLN", 26_199, 5_994, "2026-10-20");
    let view = vat_view(&[e], &days(xml));
    // 261.99 / 4.4000 = 59.54: the next day the ECB published, never the day before
    assert_eq!(view.entries[0].gross, 5_954);
}

#[test]
fn an_oss_correction_of_an_earlier_quarter_reads_that_quarter_s_rate() {
    let sale = sale_in("PL,PL,PL", "PLN", 26_199, 5_994, "2026-09-20");
    let refund = book_reversal_in(&sale, d("2026-11-02"), 10_000, Some(2_280), Some(9), None);
    let refund = journal::seal(refund, 2, &sale.hash);
    assert_eq!(refund.corrects_period, Some(Quarter::new(2026, 3)));
    let view = vat_view(&[sale, refund], &days(Q4_END));
    // 100.00 zloty / 4.2000 (2026-09-30) = 23.81 euros
    assert_eq!(view.entries[1].gross, -2_381);
}

#[test]
fn a_domestic_sale_in_another_currency_reads_the_month_s_mean_of_the_ecb_rates() {
    // a Polish consumer under the threshold pays German VAT: § 16 (6) S. 1 UStG
    let e = book_sale(
        &input("PL,PL,PL", "PLN", 26_199, 5_994, "2026-10-20"),
        &ctx(false),
    );
    assert_eq!(e.scheme, Scheme::Domestic);
    let xml = "<Cube><Cube time='2026-10-02'><Cube currency='PLN' rate='4.3000'/></Cube>\
               <Cube time='2026-10-05'><Cube currency='PLN' rate='4.4001'/></Cube>\
               <Cube time='2026-09-30'><Cube currency='PLN' rate='9.9999'/></Cube></Cube>";
    let view = vat_view(&[e], &days(xml));
    // the mean of 4.3000 and 4.4001 is 4.35005, 4.3501 at the ECB's four decimals, as the BMF
    // publishes it; 261.99 / 4.3501 = 60.23
    assert_eq!(view.entries[0].gross, 6_023);
    let used = view
        .rates
        .iter()
        .find(|r| r.currency == "PLN")
        .expect("the rate used");
    assert_eq!(
        (used.per_eur_micro, used.rule),
        (4_350_100, "bmf_monthly_average")
    );
}

#[test]
fn a_currency_neither_the_ecb_nor_the_bmf_publishes_is_declared_at_the_provider_s_rate_and_said_so()
{
    // a Colombian buyer: outside the EU, Kz 45 in euros, and no official rate for the peso
    let e = sale_in("CO,CO,CO", "COP", 21_370_700, 5_990, "2026-10-20");
    assert_eq!(e.scheme, Scheme::NonEu);
    let view = vat_view(&[e], &days(Q4_END));
    assert!(view.missing.is_empty(), "{:?}", view.missing);
    assert_eq!(
        view.entries[0].gross, 5_990,
        "the provider's euros: § 16 (6) S. 3 UStG"
    );
    assert_eq!(view.by_settlement, [1]);
}

#[test]
fn an_oss_sale_without_the_rate_it_needs_is_missing_never_guessed() {
    let e = sale_in("PL,PL,PL", "PLN", 26_199, 5_994, "2026-10-20");
    let view = vat_view(&[e], &EcbDays::default());
    assert_eq!(view.missing.len(), 1);
    assert!(
        view.missing[0].contains("PLN") && view.missing[0].contains("2026-12-31"),
        "{:?}",
        view.missing
    );
}

#[test]
fn a_euro_entry_passes_unchanged() {
    let mut s = input("FR,FR,FR", "EUR", 4_990, 4_990, "2026-10-20");
    s.charged = None;
    let e = journal::seal(book_sale(&s, &ctx(true)), 1, GENESIS);
    let view = vat_view(std::slice::from_ref(&e), &EcbDays::default());
    assert_eq!(view.entries, [e]);
    assert!(view.missing.is_empty() && view.by_settlement.is_empty());
}

#[test]
fn a_refund_of_a_zloty_sale_mirrors_it_in_zloty_and_in_the_euros_of_the_refund() {
    let sale = sale_in("PL,PL,PL", "PLN", 26_199, 5_994, "2026-10-20");
    let r = book_reversal_in(&sale, d("2026-11-02"), 10_000, Some(2_280), Some(9), None);
    assert_eq!(r.charged, zloty(-10_000));
    assert_eq!(r.gross, -2_280);
    // without the provider's euros: the sale's own euros, in proportion (5994 x 10000 / 26199)
    let r = book_reversal_in(&sale, d("2026-11-02"), 10_000, None, Some(9), None);
    assert_eq!(r.gross, -2_288);
    // never more than was sold
    let r = book_reversal_in(&sale, d("2026-11-02"), 99_999, Some(9_999), Some(9), None);
    assert_eq!(
        (r.gross, r.charged.map(|c| c.gross)),
        (-5_994, Some(-26_199))
    );
}

#[test]
fn a_foreign_entry_is_hashed_with_its_currency_and_a_euro_entry_as_ever() {
    let e = sale_in("PL,PL,PL", "PLN", 26_199, 5_994, "2026-10-20");
    let canonical = e.canonical();
    assert!(canonical.starts_with("azlin-tax-journal-v2"), "{canonical}");
    assert!(canonical.contains("PLN"));
    let mut other = e.clone();
    other.charged = zloty(1);
    assert_ne!(other.compute_hash(), e.hash);
    let mut s = input("FR,FR,FR", "EUR", 4_990, 4_990, "2026-10-20");
    s.charged = None;
    let euro = journal::seal(book_sale(&s, &ctx(true)), 1, GENESIS);
    assert!(euro.canonical().starts_with("azlin-tax-journal-v1"));
}
