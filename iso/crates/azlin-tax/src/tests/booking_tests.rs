use super::*;
use crate::day::Quarter;
use crate::evidence::Rule;

fn c(s: &str) -> Country {
    Country::parse(s).expect("a country code")
}

fn d(s: &str) -> Day {
    Day::parse(s).expect("a day")
}

/// A 1 TB sale of `gross` cents on `day` with the evidence `declared,ip,instrument`.
fn sale(evidence: &str, gross: Cents, day: &str) -> SaleInput {
    SaleInput {
        day: d(day),
        kind: Kind::Sale,
        checkout_id: "ck_1".into(),
        event_id: Some(1),
        provider: Some("gocardless".into()),
        method: Some("sepa".into()),
        provider_ref: Some("PM1".into()),
        gross,
        tier: "1TB".into(),
        months: if gross >= 4990 { 12 } else { 1 },
        evidence: Evidence::decode(evidence).expect("evidence"),
        business_vat_id: None,
        vat_id_confirmed: None,
        charged: None,
    }
}

fn book(evidence: &str, gross: Cents, day: &str, ctx: &Context) -> Entry {
    book_sale(&sale(evidence, gross, day), ctx)
}

/// `FR oss 200`: the country, the scheme and the rate.
fn what(e: &Entry) -> String {
    format!("{} {} {}", e.country, e.scheme.as_str(), e.rate_permille)
}

/// `(gross, net, vat)`.
fn amounts(e: &Entry) -> (Cents, Cents, Cents) {
    (e.gross, e.net, e.vat)
}

/// The OSS in effect since 2026-01-01.
fn oss() -> Context {
    oss_since("2026-01-01")
}

fn oss_since(day: &str) -> Context {
    Context {
        oss_since: Some(d(day)),
        totals: YearTotals::default(),
    }
}

/// No OSS; the cross-border totals of last year and of this year so far.
fn threshold(previous: Cents, current: Cents) -> Context {
    Context {
        oss_since: None,
        totals: YearTotals { previous, current },
    }
}

#[test]
fn a_german_consumer_pays_german_vat_in_the_ustva() {
    let e = book("DE,DE,DE", 499, "2026-10-10", &oss());
    assert_eq!(what(&e), "DE domestic 190");
    assert_eq!(amounts(&e), (499, 419, 80));
    assert_eq!(e.month.to_string(), "2026-10");
    assert_eq!(e.quarter, Quarter::new(2026, 4));
    assert_eq!(e.service, "Azlin Storage 1TB, 1 month");
    assert_eq!(e.rule, Rule::TwoItems);
    assert_eq!(e.kind, Kind::Sale);
    assert_eq!((e.seq, e.hash.as_str()), (0, ""), "unsealed");
}

#[test]
fn with_the_oss_a_french_consumer_pays_french_vat() {
    let e = book("FR,FR,FR", 4990, "2026-10-10", &oss());
    assert_eq!(what(&e), "FR oss 200");
    assert_eq!(amounts(&e), (4990, 4158, 832));
    assert_eq!(e.service, "Azlin Storage 1TB, 12 months");
}

#[test]
fn under_the_threshold_a_french_consumer_pays_german_vat() {
    let e = book("FR,FR,FR", 4990, "2026-10-10", &threshold(0, 0));
    assert_eq!(what(&e), "FR domestic 190");
    assert_eq!(amounts(&e), (4990, 4193, 797));
}

#[test]
fn the_sale_that_crosses_eur_10000_is_taxed_in_the_buyers_country() {
    // EUR 41.93 net at German VAT brings EUR 9,990.00 to EUR 10,031.93
    let crossing = book("FR,FR,FR", 4990, "2026-10-10", &threshold(0, 999_000));
    assert_eq!(what(&crossing), "FR oss 200");
    let last_year = book("FR,FR,FR", 4990, "2026-10-10", &threshold(1_000_001, 0));
    assert_eq!(what(&last_year), "FR oss 200");
    let reaching = book("FR,FR,FR", 4990, "2026-10-10", &threshold(0, 995_807));
    assert_eq!(what(&reaching), "FR domestic 190", "exactly EUR 10,000");
}

#[test]
fn the_oss_registration_takes_effect_on_its_day() {
    let ctx = oss_since("2026-10-10");
    let before = book("FR,FR,FR", 499, "2026-10-09", &ctx);
    assert_eq!(before.scheme, Scheme::Domestic);
    let on_the_day = book("FR,FR,FR", 499, "2026-10-10", &ctx);
    assert_eq!(on_the_day.scheme, Scheme::Oss);
}

#[test]
fn buyers_outside_the_eu_vat_area_pay_no_german_vat() {
    for (evidence, want) in [
        ("CH,CH,CH", "CH non_eu 0"),
        ("AX,AX,FI", "AX non_eu 0"),
        ("US,US,-", "US non_eu 0"),
    ] {
        let e = book(evidence, 4990, "2026-10-10", &oss());
        assert_eq!(what(&e), want);
        assert_eq!(amounts(&e), (4990, 4990, 0), "{evidence}");
    }
}

#[test]
fn a_business_with_an_eu_vat_id_is_booked_by_reverse_charge() {
    let mut s = sale("FR,FR,FR", 4990, "2026-10-10");
    s.business_vat_id = Some("FR12345678901".into());
    s.vat_id_confirmed = Some("WAPIAAAAZxyz0123".into());
    let fr = book_sale(&s, &oss());
    assert_eq!(what(&fr), "FR reverse_charge 0");
    assert_eq!(fr.vat, 0);
    assert_eq!(fr.vat_id.as_deref(), Some("FR12345678901"));
    // a German business pays German VAT
    s.business_vat_id = Some("DE123456789".into());
    let de = book_sale(&s, &oss());
    assert_eq!(what(&de), "DE domestic 190");
    assert_eq!(de.vat, 797);
    // no EU VAT ID: a consumer, by the evidence (Art. 18 (2) Implementing Regulation 282/2011)
    s.business_vat_id = Some("CHE123456789".into());
    let ch = book_sale(&s, &oss());
    assert_eq!(what(&ch), "FR oss 200");
    assert_eq!(ch.vat_id, None);
}

/// TESTREVIEW27 booking_tests.rs:128: any string with an EU prefix was booked by reverse charge
/// at 0 %, and nothing asked VIES. An ID VIES did not confirm is the consumer's sale its evidence
/// says, with its VAT and without the ID (no ZM line); a German one pays German VAT either way.
#[test]
fn a_vat_id_vies_did_not_confirm_is_booked_as_a_consumer() {
    let mut s = sale("FR,FR,FR", 4990, "2026-10-10");
    s.business_vat_id = Some("FR12345678901".into());
    s.vat_id_confirmed = None;
    let fr = book_sale(&s, &oss());
    assert_eq!(what(&fr), "FR oss 200", "the consumer its evidence says");
    assert!(fr.vat > 0, "{fr:?}");
    assert_eq!(fr.vat_id, None, "no reverse-charge ID on the books");
    let consumer = book_sale(&sale("FR,FR,FR", 4990, "2026-10-10"), &oss());
    assert_eq!(
        (fr.scheme, fr.country, fr.net, fr.vat),
        (
            consumer.scheme,
            consumer.country,
            consumer.net,
            consumer.vat
        ),
        "booked as the same sale without the ID"
    );
    // a German ID too: nothing but VIES makes a business (REVIEW28 T2-3: any text starting "de" was
    // booked as a German business at German VAT, whoever the buyer was)
    s.business_vat_id = Some("DE123456789".into());
    let de = book_sale(&s, &oss());
    assert_eq!(what(&de), "FR oss 200", "the consumer its evidence says");
    assert_eq!(de.vat_id, None);
}

/// REVIEW28 T2-3: free text in the business field is never a business. Any string starting with
/// "de" was a German business at 19 %, whatever the buyer's country, and the journal that holds it
/// cannot be corrected. Now a VAT ID has its shape (two letters, then 2 to 12 letters or digits,
/// spaces, dots and hyphens out) and counts only once VIES confirmed it.
#[test]
fn free_text_in_the_business_field_is_never_a_business() {
    let consumer = book_sale(&sale("FR,FR,FR", 4990, "2026-10-10"), &oss());
    assert_eq!(what(&consumer), "FR oss 200");
    let long = format!("de{}", "x".repeat(298));
    for text in [
        "demo",
        "de",
        " dE x",
        "Deutsche Bank, Hauptstr. 1",
        "DE",
        "DE1",
        long.as_str(),
    ] {
        let mut s = sale("FR,FR,FR", 4990, "2026-10-10");
        s.business_vat_id = Some(text.into());
        let e = book_sale(&s, &oss());
        assert_eq!(what(&e), "FR oss 200", "{text:?}");
        assert_eq!(e.vat_id, None, "{text:?}");
        assert_eq!(
            cross_border_net(&e),
            4158,
            "{text:?}: counts toward the threshold"
        );
        // and not with a confirmation either: there is no ID to confirm
        s.vat_id_confirmed = Some("WAPIAAAAZxyz0123".into());
        let e = book_sale(&s, &oss());
        assert_eq!(
            (what(&e), e.vat_id),
            ("FR oss 200".to_string(), None),
            "{text:?}"
        );
    }
}

/// The shape of a VAT ID as the books keep it.
#[test]
fn a_vat_id_is_normalized_to_its_shape_or_it_is_none() {
    for (raw, want) in [
        ("DE123456789", Some("DE123456789")),
        ("de 123.456-789", Some("DE123456789")),
        ("  fr12345678901 ", Some("FR12345678901")),
        ("IE9700053D", Some("IE9700053D")),
        ("RO12", Some("RO12")),
        ("DE12345678901234", None),
        ("DEMO", None),
        ("DE1X", None),
        ("FR1", None),
        ("1E123456789", None),
        ("DE12345678!", None),
        ("dé1234", None),
        ("", None),
    ] {
        assert_eq!(normalize_vat_id(raw).as_deref(), want, "{raw:?}");
    }
    assert_eq!(
        normalize_vat_id(&"DE1".repeat(30)),
        None,
        "longer than 64 bytes"
    );
}

#[test]
fn a_sale_without_evidence_is_booked_in_germany_for_review() {
    let e = book("-,-,-", 499, "2026-10-10", &oss());
    assert_eq!(what(&e), "DE domestic 190");
    assert_eq!(e.rule, Rule::NoEvidence);
}

#[test]
fn monaco_finland_and_the_one_item_rule_book_as_the_plan_says() {
    let mc = book("MC,MC,FR", 499, "2026-10-10", &oss());
    assert_eq!(what(&mc), "FR oss 200");
    let fi_before = book("FI,FI,FI", 499, "2024-08-31", &oss_since("2024-01-01"));
    assert_eq!(fi_before.rate_permille, 240);
    let fi_after = book("FI,FI,FI", 499, "2024-09-01", &oss_since("2024-01-01"));
    assert_eq!(fi_after.rate_permille, 255);
    let lt = book("-,-,LT", 499, "2026-10-10", &oss());
    assert_eq!((lt.country, lt.rule), (c("LT"), Rule::OneItem));
}

#[test]
fn a_full_reversal_in_a_later_quarter_corrects_the_sales_quarter() {
    let s = book("FR,FR,FR", 4990, "2026-09-20", &oss());
    let r = book_reversal(&s, d("2026-10-05"), 4990, Some(2), None);
    assert_eq!(r.kind, Kind::Reversal);
    assert_eq!(what(&r), "FR oss 200");
    assert_eq!(amounts(&r), (-4990, -4158, -832));
    assert_eq!(r.corrects_period, Some(Quarter::new(2026, 3)));
    assert_eq!(r.quarter, Quarter::new(2026, 4));
    assert_eq!(r.month.to_string(), "2026-10");
    assert_eq!(r.event_id, Some(2));
    assert_eq!(r.provider_ref.as_deref(), Some("PM1"), "the sale's");
    assert_eq!(r.checkout_id, s.checkout_id);
}

#[test]
fn a_reversal_in_its_sales_quarter_or_of_a_german_sale_corrects_no_earlier_quarter() {
    let s = book("FR,FR,FR", 4990, "2026-10-01", &oss());
    let same_quarter = book_reversal(&s, d("2026-10-20"), 4990, None, None);
    assert_eq!(same_quarter.corrects_period, None);
    let de = book("DE,DE,DE", 4990, "2026-09-20", &oss());
    let later = book_reversal(&de, d("2026-10-05"), 4990, None, None);
    assert_eq!(later.corrects_period, None, "§ 17 UStG");
}

#[test]
fn a_partial_reversal_splits_at_the_sales_rate_and_never_exceeds_it() {
    let s = book("FR,FR,FR", 4990, "2026-10-01", &oss());
    let part = book_reversal(&s, d("2026-10-08"), 2000, None, None);
    assert_eq!(amounts(&part), (-2000, -1667, -333));
    let too_much = book_reversal(&s, d("2026-10-08"), 9999, None, None);
    assert_eq!(too_much.gross, -4990);
}

#[test]
fn only_consumers_in_other_member_states_count_towards_the_thresholds() {
    let fr = book("FR,FR,FR", 4990, "2026-10-10", &oss());
    assert_eq!(cross_border_net(&fr), 4158);
    let fr_home = book("FR,FR,FR", 4990, "2026-10-10", &threshold(0, 0));
    assert_eq!(cross_border_net(&fr_home), 4193);
    let de = book("DE,DE,DE", 4990, "2026-10-10", &oss());
    assert_eq!(cross_border_net(&de), 0);
    let ch = book("CH,CH,CH", 4990, "2026-10-10", &oss());
    assert_eq!(cross_border_net(&ch), 0);
    let back = book_reversal(&fr, d("2026-10-11"), 4990, None, None);
    assert_eq!(cross_border_net(&back), -4158);
}

#[test]
fn the_receipt_line_names_the_tier_and_the_months() {
    assert_eq!(service_text("1TB", 1), "Azlin Storage 1TB, 1 month");
    assert_eq!(service_text("12TB", 24), "Azlin Storage 12TB, 24 months");
    assert_eq!(service_text("100GB", 0), "Azlin Storage 100GB");
    assert_eq!(vat_id_country("EL123456789"), Some(c("GR")));
    assert_eq!(vat_id_country("fr12345678901"), Some(c("FR")));
    assert_eq!(vat_id_country("CHE123"), None);
    assert_eq!(vat_id_country("X"), None);
}

#[test]
fn a_buyer_in_a_registered_jurisdiction_pays_its_vat_inside_the_price() {
    // registered in the UK (20 %): the uniform gross price holds the UK VAT
    let s = sale("GB,GB,GB", 1_200, "2026-10-05");
    let e = book_sale_with(&s, &oss(), &[(c("GB"), 200)]);
    assert_eq!(e.scheme, Scheme::Registered);
    assert_eq!((e.rate_permille, e.net, e.vat), (200, 1_000, 200));
    // not registered there: outside German VAT, nothing charged
    let plain = book_sale(&s, &oss());
    assert_eq!((plain.scheme, plain.vat), (Scheme::NonEu, 0));
}

#[test]
fn a_refund_then_a_chargeback_reverse_at_most_the_sale_in_total() {
    let s = book("FR,FR,FR", 4990, "2026-10-01", &oss());
    let refund = book_reversal(&s, d("2026-10-08"), 3000, Some(2), None);
    let before = Reversed {
        euros: -refund.gross,
        charged: 0,
    };
    let chargeback = book_reversal_after(&s, before, d("2026-10-20"), 4990, None, Some(3), None);
    assert_eq!(amounts(&chargeback), (-1990, -1658, -332));
    assert!(refund.gross + chargeback.gross >= -s.gross);
    let all = Reversed {
        euros: 4990,
        charged: 0,
    };
    let again = book_reversal_after(&s, all, d("2026-10-21"), 4990, None, Some(4), None);
    assert_eq!(
        amounts(&again),
        (0, 0, 0),
        "a sale all reversed takes back nothing more"
    );
    assert_eq!(again.event_id, Some(4), "but its event is booked");
}

#[test]
fn a_sale_in_another_currency_is_reversed_at_most_once_in_either_currency() {
    let mut input = sale("FR,FR,FR", 5994, "2026-10-01");
    input.charged = Some(Charged {
        currency: "CHF".into(),
        gross: 5590,
    });
    let s = book_sale(&input, &oss());
    let first = book_reversal_in(&s, d("2026-10-08"), 2000, None, Some(2), None);
    let before = Reversed {
        euros: -first.gross,
        charged: 2000,
    };
    // the provider says more euros came back than are left: what is left
    let rest = book_reversal_after(&s, before, d("2026-10-20"), 5590, Some(9999), Some(3), None);
    assert_eq!(rest.gross, -(5994 + first.gross));
    assert_eq!(rest.charged.map(|c| c.gross), Some(-3590));
}
