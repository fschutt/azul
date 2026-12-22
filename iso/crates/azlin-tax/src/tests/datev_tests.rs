use super::*;
use crate::booking::{book_reversal, book_sale, Context, SaleInput};
use crate::evidence::Evidence;
use crate::journal::seal;
use crate::money::Cents;
use crate::threshold::YearTotals;

fn d(s: &str) -> Day {
    Day::parse(s).expect("a day")
}

fn sale(evidence: &str, gross: Cents, day: &str, vat_id: Option<&str>) -> Entry {
    let s = SaleInput {
        day: d(day),
        kind: Kind::Sale,
        checkout_id: "ck_ABC_def".into(),
        event_id: None,
        provider: Some("stripe".into()),
        method: Some("card".into()),
        provider_ref: None,
        gross,
        tier: "1TB".into(),
        months: if gross >= 4990 { 12 } else { 1 },
        evidence: Evidence::decode(evidence).expect("evidence"),
        business_vat_id: vat_id.map(String::from),
        vat_id_confirmed: vat_id.map(|_| "VIES-TEST".to_string()),
        charged: None,
    };
    let ctx = Context {
        oss_since: Some(d("2026-01-01")),
        totals: YearTotals::default(),
    };
    book_sale(&s, &ctx)
}

/// Six entries, sealed: an OSS sale, a German sale and its reversal, a Swiss sale, a French
/// business, and a September sale outside the batch.
fn journal() -> Vec<Entry> {
    let de = sale("DE,DE,DE", 499, "2026-10-11", None);
    let unsealed = vec![
        sale("FR,FR,FR", 4990, "2026-10-10", None),
        de.clone(),
        book_reversal(&de, d("2026-10-12"), 499, None, None),
        sale("CH,CH,CH", 4990, "2026-10-13", None),
        sale("FR,FR,FR", 4990, "2026-10-14", Some("FR12345678901")),
        sale("DE,DE,DE", 499, "2026-09-30", None),
    ];
    let mut out: Vec<Entry> = Vec::new();
    for (i, e) in unsealed.into_iter().enumerate() {
        let prev = out.last().map(|p| p.hash.clone()).unwrap_or_default();
        out.push(seal(e, i as i64 + 1, &prev));
    }
    out
}

fn settings() -> DatevSettings {
    DatevSettings {
        berater: "29098".into(),
        mandant: "55003".into(),
        label: "Azlin 2026-10".into(),
        ..DatevSettings::skr03()
    }
}

/// 2026-10-10 12:34:56 UTC.
const CREATED: i64 = 1_791_590_400 + 12 * 3600 + 34 * 60 + 56;

fn october() -> Vec<String> {
    let (from, to) = (d("2026-10-01"), d("2026-10-31"));
    let text = batch(&journal(), &settings(), from, to, CREATED).expect("a batch");
    assert!(text.ends_with("\r\n"));
    text.split("\r\n")
        .filter(|l| !l.is_empty())
        .map(String::from)
        .collect()
}

fn fields(line: &str) -> Vec<&str> {
    line.split(';').collect()
}

#[test]
fn the_header_is_datevs_buchungsstapel_line_of_format_version_13() {
    let lines = october();
    let want = "\"EXTF\";700;21;\"Buchungsstapel\";13;20261010123456000;;\"RE\";\"\";\"\";\
                29098;55003;20260101;4;20261001;20261031;\"Azlin 2026-10\";\"\";1;0;0;\"EUR\";;\
                \"\";;;\"03\";;;\"\";\"\"";
    assert_eq!(lines[0], want);
    assert_eq!(fields(&lines[0]).len(), 31);
}

#[test]
fn line_two_holds_the_125_headings() {
    let lines = october();
    let headings = fields(&lines[1]);
    assert_eq!(headings.len(), 125);
    assert_eq!(headings[0], "Umsatz (ohne Soll/Haben-Kz)");
    assert_eq!(headings[39], "EU-Land u. UStID (Bestimmung)");
    assert_eq!(headings[40], "EU-Steuersatz (Bestimmung)");
    assert_eq!(headings[114], "Leistungsdatum");
}

#[test]
fn an_oss_sale_books_its_gross_with_the_key_the_country_and_the_rate() {
    let lines = october();
    assert_eq!(lines.len(), 2 + 5, "the September sale is not in the batch");
    let f = fields(&lines[2]);
    assert_eq!(f.len(), 125);
    assert_eq!(&f[0..3], ["49,90", "\"S\"", "\"EUR\""]);
    assert_eq!(f[6..11].join(";"), "1360;8331;\"280\";1010;\"ckABCdef\"");
    assert_eq!(f[13], "\"Azlin Storage 1TB, 12 months FR J1\"");
    assert_eq!(&f[39..41], ["\"FR\"", "20,00"]);
    assert!(f[41..].iter().all(|x| x.is_empty()));
}

#[test]
fn german_sales_their_reversals_non_eu_and_business_sales_book_to_their_accounts() {
    let lines = october();
    let de = fields(&lines[3]);
    assert_eq!(&de[0..2], ["4,99", "\"S\""]);
    assert_eq!(&de[6..10], ["1360", "8400", "\"\"", "1110"]);
    assert_eq!(de[39], "");
    let back = fields(&lines[4]);
    assert_eq!(&back[0..2], ["4,99", "\"H\""]);
    assert_eq!(&back[6..8], ["1360", "8400"]);
    assert_eq!(back[13], "\"Storno Azlin Storage 1TB, 1 month DE J3\"");
    let ch = fields(&lines[5]);
    assert_eq!(&ch[6..9], ["1360", "8338", "\"\""]);
    let biz = fields(&lines[6]);
    assert_eq!(&biz[6..9], ["1360", "8336", "\"\""]);
    assert_eq!(&biz[39..41], ["\"FR12345678901\"", ""]);
}

#[test]
fn a_batch_never_spans_two_fiscal_years_or_runs_backwards() {
    let s = settings();
    let across = batch(&journal(), &s, d("2026-12-01"), d("2027-01-31"), CREATED);
    assert!(across.is_err());
    let backwards = batch(&journal(), &s, d("2026-10-31"), d("2026-10-01"), CREATED);
    assert!(backwards.is_err());
}

#[test]
fn skr04_and_per_provider_clearing_accounts_are_settings() {
    let mut s = DatevSettings {
        berater: "1".into(),
        mandant: "2".into(),
        ..DatevSettings::skr04()
    };
    s.clearing_by_provider = vec![("stripe".into(), "1461".into())];
    let text = batch(&journal(), &s, d("2026-10-01"), d("2026-10-31"), CREATED).expect("a batch");
    let first = text.split("\r\n").nth(2).expect("a booking");
    assert_eq!(&fields(first)[6..8], ["1461", "4331"]);
    assert!(text.lines().next().is_some_and(|h| h.contains(";\"04\";")));
}

#[test]
fn text_goes_out_in_windows_1252() {
    let want = [0x80, b' ', 0xC4, b' ', 0xDF, b' ', b'?'];
    assert_eq!(cp1252("€ Ä ß ✓"), want);
    assert_eq!(cp1252("ABC"), b"ABC");
    assert_eq!(beleg1("ck_ABC_def"), "ckABCdef");
    assert_eq!(beleg1("a;b\"c/d"), "abc/d");
    assert_eq!(beleg1(&"x".repeat(40)).len(), 36);
}

fn booking(debit: &str, credit: &str, amount: Cents, tax: Tax) -> Booking {
    Booking {
        day: d("2026-10-01"),
        doc: "WS-2026/1001".into(),
        text: "Rack Rental B.V. rent October".into(),
        debit: debit.into(),
        credit: credit.into(),
        amount,
        tax,
        source: "invoice:7".into(),
    }
}

#[test]
fn a_reverse_charged_rent_on_the_automatic_account_takes_no_key() {
    let s = DatevSettings::skr04();
    let row = booking_row(
        &booking(
            "5923",
            "1800",
            51_400,
            Tax::ReverseCharge { foreign: false },
        ),
        &s,
    );
    let f = fields(&row);
    assert_eq!(f.len(), 125);
    assert_eq!(&f[0..3], ["514,00", "\"S\"", "\"EUR\""]);
    assert_eq!(f[6..11].join(";"), "5923;1800;\"\";0110;\"WS-2026/1001\"");
    assert_eq!(f[13], "\"Rack Rental B.V. rent October\"");
}

#[test]
fn bookings_on_ordinary_accounts_carry_datevs_tax_keys() {
    let s = DatevSettings::skr04();
    let key = |debit: &str, credit: &str, tax: Tax| {
        let row = booking_row(&booking(debit, credit, 1_190, tax), &s);
        fields(&row)[8].to_string()
    };
    // a domain with German VAT: 9 (19 % input VAT)
    let input = Tax::InputVat {
        rate_permille: 190,
        vat: 190,
    };
    assert_eq!(key("6810", "1800", input.clone()), "\"9\"");
    // the same on the automatic purchased-services account: none
    assert_eq!(key("5906", "1800", input), "\"\"");
    // a licence from an EU business on an ordinary account: 94 (§ 13b)
    assert_eq!(
        key("6837", "1800", Tax::ReverseCharge { foreign: false }),
        "\"94\""
    );
    // disks from an EU shop onto the asset account: 19 (intra-EU acquisition)
    assert_eq!(key("0690", "1800", Tax::EuAcquisition), "\"19\"");
    // the sale of a used server on the automatic revenue account: none
    let out = Tax::OutputVat {
        rate_permille: 190,
        vat: 190,
    };
    assert_eq!(key("1800", "6885", out), "\"\"");
    assert_eq!(key("6220", "0690", Tax::None), "\"\"");
}

#[test]
fn a_negative_booking_goes_out_on_the_credit_side() {
    let s = DatevSettings::skr04();
    let row = booking_row(
        &booking(
            "5923",
            "1800",
            -51_400,
            Tax::ReverseCharge { foreign: false },
        ),
        &s,
    );
    assert_eq!(&fields(&row)[0..2], ["514,00", "\"H\""]);
}

#[test]
fn the_whole_books_go_out_in_one_batch_of_their_fiscal_year() {
    let s = DatevSettings::skr04();
    let all = vec![
        booking(
            "5923",
            "1800",
            51_400,
            Tax::ReverseCharge { foreign: false },
        ),
        booking("6220", "0690", 120_000, Tax::None),
    ];
    let text =
        bookings_batch(&all, &s, d("2026-01-01"), d("2026-12-31"), CREATED).expect("a batch");
    assert_eq!(text.split("\r\n").filter(|l| !l.is_empty()).count(), 2 + 2);
    assert!(bookings_batch(&all, &s, d("2026-12-01"), d("2027-01-31"), CREATED).is_err());
}

#[test]
fn a_sale_with_foreign_vat_goes_out_as_its_net_and_its_vat() {
    let s = DatevSettings::skr04();
    let b = Booking {
        day: d("2026-10-05"),
        doc: "ckGB".into(),
        text: "Azlin Storage 1TB GB".into(),
        debit: "1460".into(),
        credit: "4338".into(),
        amount: 1_200,
        tax: Tax::Foreign {
            country: crate::country::Country::parse("GB").expect("GB"),
            rate_permille: 200,
            vat: 200,
        },
        source: "sale:9".into(),
    };
    let text =
        bookings_batch(&[b], &s, d("2026-01-01"), d("2026-12-31"), CREATED).expect("a batch");
    let rows: Vec<&str> = text
        .split("\r\n")
        .filter(|l| !l.is_empty())
        .skip(2)
        .collect();
    assert_eq!(rows.len(), 2);
    assert_eq!(
        &fields(rows[0])[0..8],
        ["10,00", "\"S\"", "\"EUR\"", "", "", "", "1460", "4338"]
    );
    assert_eq!(
        &fields(rows[1])[0..8],
        ["2,00", "\"S\"", "\"EUR\"", "", "", "", "1460", "3500"]
    );
}
