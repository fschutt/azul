use super::*;
use crate::day::{Month, Quarter};
use crate::returns::ZmLine;

fn d(s: &str) -> Day {
    Day::parse(s).expect("a day")
}

fn company() -> Company {
    Company {
        name: "Azlin UG (haftungsbeschränkt) & Co".into(),
        street: "Musterweg 1".into(),
        zip: "80331".into(),
        city: "München".into(),
        tax_number: "9198012345678".into(),
        vat_id: "DE123456789".into(),
        phone: String::new(),
        email: String::new(),
        register_court: "Amtsgericht München".into(),
        register_number: "HRB 123456".into(),
    }
}

fn october() -> Ustva {
    Ustva {
        period: Period::Month(Month::new(2026, 10)),
        kz81_euros: 100,
        kz81_tax_cents: 1_900,
        other_rates: Vec::new(),
        kz45_euros: 42,
        kz21_euros: 0,
        kz46_euros: 514,
        kz47_cents: 9_766,
        kz84_euros: 0,
        kz85_cents: 0,
        kz89_euros: 0,
        kz89_tax_cents: 0,
        kz61_cents: 0,
        kz66_cents: 771,
        kz67_cents: 9_766,
        kz39_cents: 0,
        kz83_cents: 1_129,
        booked_vat_cents: 1_900,
        entries: 3,
    }
}

#[test]
fn the_period_codes_are_the_month_or_41_to_44_for_a_quarter() {
    assert_eq!(
        zeitraum(Period::Month(Month::new(2026, 3))),
        Some("03".to_string())
    );
    assert_eq!(
        zeitraum(Period::Quarter(Quarter::new(2026, 4))),
        Some("44".to_string())
    );
    assert_eq!(zeitraum(Period::Year(2026)), None);
}

#[test]
fn the_ustva_xml_holds_the_kennzahlen_in_ascending_order_bases_in_euros_and_taxes_in_cents() {
    let xml = ustva_xml(&october(), &company(), "74931", d("2026-11-09"), false).expect("xml");
    assert!(xml.starts_with("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n"));
    assert!(xml.contains(
        "<Anmeldungssteuern xmlns=\"http://finkonsens.de/elster/elsteranmeldung/ustva/v2026\" \
         version=\"2026\">"
    ));
    assert!(xml.contains("<Erstellungsdatum>20261109</Erstellungsdatum>"));
    assert!(xml.contains("<Name>Azlin UG (haftungsbeschränkt) &amp; Co</Name>"));
    let want = "<Umsatzsteuervoranmeldung><Jahr>2026</Jahr><Zeitraum>10</Zeitraum>\
                <Steuernummer>9198012345678</Steuernummer><Kz09>74931</Kz09><Kz45>42</Kz45>\
                <Kz46>514</Kz46><Kz47>97.66</Kz47><Kz66>7.71</Kz66><Kz67>97.66</Kz67>\
                <Kz81>100</Kz81><Kz83>11.29</Kz83></Umsatzsteuervoranmeldung>";
    assert!(xml.contains(want), "{xml}");
}

#[test]
fn a_nil_return_still_carries_kz_83_and_a_correction_says_so_in_kz_10() {
    let nil = Ustva {
        kz81_euros: 0,
        kz81_tax_cents: 0,
        kz45_euros: 0,
        kz46_euros: 0,
        kz47_cents: 0,
        kz66_cents: 0,
        kz67_cents: 0,
        kz83_cents: 0,
        ..october()
    };
    let xml = ustva_xml(&nil, &company(), "74931", d("2026-11-09"), true).expect("xml");
    assert!(
        xml.contains("<Kz09>74931</Kz09><Kz10>1</Kz10><Kz83>0.00</Kz83>"),
        "{xml}"
    );
}

#[test]
fn a_tax_number_that_is_not_elsters_13_digits_is_refused() {
    let mut c = company();
    c.tax_number = "143/123/45678".into();
    assert!(ustva_xml(&october(), &c, "74931", d("2026-11-09"), false).is_err());
    assert!(valid_tax_number("9198012345678"));
    assert!(!valid_tax_number("91980123456"));
}

#[test]
fn the_reduced_rate_goes_to_kz_86_and_an_unknown_rate_is_refused() {
    let mut u = october();
    u.other_rates = vec![(70, 10_000, 700)];
    let xml = ustva_xml(&u, &company(), "74931", d("2026-11-09"), false).expect("xml");
    assert!(
        !xml.contains("<Kz85>") && xml.contains("<Kz86>100</Kz86>"),
        "{xml}"
    );
    u.other_rates = vec![(160, 10_000, 1_600)];
    assert!(ustva_xml(&u, &company(), "74931", d("2026-11-09"), false).is_err());
}

#[test]
fn the_envelope_addresses_the_tax_office_of_the_tax_number_and_marks_a_test() {
    let inner = ustva_xml(&october(), &company(), "74931", d("2026-11-09"), false).expect("xml");
    let env = envelope(&inner, DataKind::Ustva, &company(), "74931", "0.1.0", true).expect("env");
    assert!(env.contains("<Verfahren>ElsterAnmeldung</Verfahren>"));
    assert!(env.contains("<DatenArt>UStVA</DatenArt>"));
    assert!(env.contains("<Testmerker>700000004</Testmerker>"));
    assert!(env.contains("<Empfaenger id=\"F\">9198</Empfaenger>"));
    assert!(env.contains("<HerstellerID>74931</HerstellerID>"));
    // the payload without its own XML declaration
    assert_eq!(env.matches("<?xml").count(), 1);
    let real = envelope(&inner, DataKind::Ustva, &company(), "74931", "0.1.0", false).expect("env");
    assert!(!real.contains("Testmerker"));
    let bilanz = envelope(
        "<x/>",
        DataKind::Bilanz,
        &company(),
        "74931",
        "0.1.0",
        false,
    )
    .expect("env");
    assert!(bilanz.contains("<Verfahren>ElsterBilanz</Verfahren><DatenArt>Bilanz</DatenArt>"));
}

#[test]
fn the_zm_csv_is_elsters_version_3_with_whole_euros() {
    let lines = vec![
        ZmLine {
            vat_id: "IE9700053D".into(),
            net_cents: 1_234_567,
            entries: 4,
        },
        ZmLine {
            vat_id: "FR12345678901".into(),
            net_cents: -10_050,
            entries: 1,
        },
    ];
    let csv = zm_csv(&lines).expect("csv");
    assert_eq!(
        csv,
        "#v3.0\n#ve3.2.1\nUmsatzsteuer-Identifikationsnummer (USt-IdNr.),Summe (Euro),Art der \
         Leistung\nIE9700053D,12345,S\nFR12345678901,-100,S\n"
    );
    let bad = vec![ZmLine {
        vat_id: "ie 97".into(),
        net_cents: 100,
        entries: 1,
    }];
    assert!(zm_csv(&bad).is_err());
}

#[test]
fn the_dry_run_checks_flag_a_jump_an_undeducted_reverse_charge_and_a_period_not_over() {
    let today = d("2026-11-09");
    let c = company();
    assert!(ustva_checks(&october(), None, false, today, &c)
        .iter()
        .all(|x| x.level != Level::Error));
    // 25 times last month's payment
    let mut now = october();
    now.kz83_cents = 50_000;
    let mut last = october();
    last.kz83_cents = 2_000;
    let jump = ustva_checks(&now, Some(&last), false, today, &c);
    assert!(jump
        .iter()
        .any(|x| x.level == Level::Warn && x.text.contains("last period")));
    // the reverse charge owed but not deducted
    let mut half = october();
    half.kz67_cents = 0;
    let rc = ustva_checks(&half, None, false, today, &c);
    assert!(rc
        .iter()
        .any(|x| x.level == Level::Warn && x.text.contains("Kz 67")));
    // October is not over on 20 October
    let early = ustva_checks(&october(), None, false, d("2026-10-20"), &c);
    assert!(early.iter().any(|x| x.level == Level::Error));
    // filed already: only a correction may go out
    let again = ustva_checks(&october(), None, true, today, &c);
    assert!(again
        .iter()
        .any(|x| x.level == Level::Error && x.text.contains("correct")));
}

#[test]
fn xml_text_is_escaped() {
    assert_eq!(escape("a<b>&\"c'"), "a&lt;b&gt;&amp;&quot;c&apos;");
}

#[test]
fn mein_elsters_upload_takes_the_xml_in_iso_8859_15() {
    let xml = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<Name>Grüße € Š ✓</Name>\n";
    let bytes = upload_bytes(xml);
    let head = b"<?xml version=\"1.0\" encoding=\"ISO-8859-15\"?>\n<Name>Gr";
    assert!(bytes.starts_with(head), "{bytes:?}");
    let name: Vec<u8> = bytes[head.len() - 2..].iter().copied().take(11).collect();
    // u-umlaut, sharp s, the euro sign and S-caron at their Latin-9 places; the check mark is '?'
    assert_eq!(name, b"Gr\xfc\xdfe \xa4 \xa6 ?".to_vec());
}
