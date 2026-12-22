use super::*;

fn c(s: &str) -> Country {
    Country::parse(s).unwrap_or_else(|| panic!("{s} is a country code"))
}

#[test]
fn country_codes_parse_in_any_case_and_print_in_upper_case() {
    assert_eq!(c("de").as_str(), "DE");
    assert_eq!(c(" fr ").to_string(), "FR");
    assert_eq!(c("EL"), c("GR"), "the EU's code for Greece");
    assert_eq!(c("uk"), c("GB"));
    assert_eq!(Country::DE, c("DE"));
    for bad in ["", "D", "DEU", "1A", "D-", "ÄÖ"] {
        assert_eq!(Country::parse(bad), None, "{bad:?}");
    }
    let json = serde_json::to_string(&c("at")).expect("json");
    assert_eq!(json, "\"AT\"");
}

#[test]
fn the_27_member_states_are_the_eu_vat_area_and_monaco_counts_as_france() {
    let mut seen = std::collections::BTreeSet::new();
    for code in EU {
        assert!(seen.insert(code), "{code} twice");
        assert_eq!(vat_area(c(code)), VatArea::Eu(c(code)), "{code}");
        assert!(is_member_state(c(code)), "{code}");
    }
    assert_eq!(seen.len(), 27);
    assert_eq!(
        vat_area(c("MC")),
        VatArea::Eu(c("FR")),
        "Art. 7 VAT Directive"
    );
    assert!(!is_member_state(c("MC")));
}

#[test]
fn third_countries_and_the_territories_with_codes_of_their_own_are_outside() {
    for code in ["CH", "NO", "GB", "US", "LI", "IS", "SM", "AD"] {
        assert_eq!(vat_area(c(code)), VatArea::Outside, "{code}");
    }
    for code in OUTSIDE_TERRITORIES {
        assert_eq!(vat_area(c(code)), VatArea::Outside, "{code}");
    }
}

#[test]
fn the_oss_writes_greece_as_el() {
    assert_eq!(oss_code(c("GR")), "EL");
    assert_eq!(oss_code(c("FR")), "FR");
}
