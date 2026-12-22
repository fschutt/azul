use super::*;

#[test]
fn a_number_is_kept_in_one_way() {
    for typed in ["DE123456789", " de 123 456 789 ", "DE-123.456.789", "de123456789"] {
        assert_eq!(VatId::parse(typed).unwrap().as_str(), "DE123456789", "{typed:?}");
    }
    let greek = VatId::parse("GR123456789").unwrap();
    assert_eq!((greek.as_str(), greek.country()), ("EL123456789", "GR"));
    assert_eq!(VatId::parse("XI123456789").unwrap().country(), "GB");
}

#[test]
fn every_country_has_its_form() {
    for good in [
        "ATU12345678", "BE0123456789", "BE1123456789", "BG123456789", "CY12345678X", "CZ1234567890",
        "DK12345678", "EE123456789", "ESX1234567X", "ESB12345678", "FI12345678", "FRXX123456789",
        "FR12123456789", "HR12345678901", "HU12345678", "IE1234567X", "IE1234567XA", "IE1X23456X",
        "IT12345678901", "LT123456789012", "LU12345678", "LV12345678901", "MT12345678",
        "NL123456789B12", "PL1234567890", "PT123456789", "RO12", "RO1234567890", "SE123456789012",
        "SI12345678", "SK1234567890",
    ] {
        assert_eq!(VatId::parse(good).map(|id| id.as_str().to_string()), Ok(good.to_string()));
    }
    assert_eq!(FORMS.len(), 28, "27 member states and Northern Ireland");
}

#[test]
fn what_is_no_vat_number_of_the_eu_is_refused() {
    let long = format!("DE123456789{}", " ".repeat(60));
    for bad in [
        "", " ", "D", "DE", "123456789", "DE12345678", "DE1234567890", "DE12345678A", "AT12345678",
        "BE2123456789", "GB123456789", "CHE123456789", "US123456789", "demo", "ÄE123456789",
        "DE١٢٣٤٥٦٧٨٩", "RO1", long.as_str(),
    ] {
        assert_eq!(VatId::parse(bad), Err(NotAVatId), "{bad:?}");
    }
}

#[test]
fn an_order_asks_for_it_in_the_countries_that_have_one() {
    for yes in ["DE", "GR", "GB", "RO"] {
        assert!(VatId::exists_in(yes), "{yes}");
    }
    for no in ["US", "CH", "", "de"] {
        assert!(!VatId::exists_in(no), "{no}");
    }
}

#[test]
fn a_log_shows_the_country_and_not_the_number() {
    assert_eq!(format!("{:?}", VatId::parse("DE123456789").unwrap()), "VatId(DE..)");
}
