//! What a `geo:` link names, and that a link pasted into a field is a place.

use super::*;

fn place(text: &str) -> Option<(f64, f64)> {
    parse_geo_place(text).map(|(at, _)| at)
}

#[test]
fn a_geo_link_with_a_latitude_and_a_longitude_is_a_place() {
    assert_eq!(place("geo:48.7784,9.18"), Some((48.7784, 9.18)));
    assert_eq!(place("  geo:-33.8688,151.2093  "), Some((-33.8688, 151.2093)));
    assert_eq!(place("GEO:48.7784,9.18"), Some((48.7784, 9.18)), "the scheme has no case");
}

#[test]
fn an_altitude_and_the_parameters_after_the_place_are_not_part_of_it() {
    assert_eq!(place("geo:48.7784,9.18,350"), Some((48.7784, 9.18)));
    assert_eq!(place("geo:48.7784,9.18;u=35"), Some((48.7784, 9.18)));
    assert_eq!(place("geo:48.7784,9.18;crs=wgs84;u=10"), Some((48.7784, 9.18)));
    assert_eq!(place("geo:48.7784,9.18?z=15"), Some((48.7784, 9.18)));
}

#[test]
fn androids_form_puts_the_place_and_its_label_in_the_query() {
    assert_eq!(
        parse_geo_place("geo:0,0?q=48.7784,9.18(Stuttgart)"),
        Some(((48.7784, 9.18), Some("Stuttgart".to_string())))
    );
    assert_eq!(parse_geo_place("geo:0,0?q=48.7784,9.18"), Some(((48.7784, 9.18), None)));
    // escapes and the plus sign are read: 'Café Müller'
    assert_eq!(
        parse_geo_place("geo:0,0?q=48.7784,9.18(Caf%C3%A9+M%C3%BCller)"),
        Some(((48.7784, 9.18), Some("Café Müller".to_string())))
    );
    // another parameter before q
    assert_eq!(place("geo:0,0?z=12&q=48.7784,9.18(Stuttgart)"), Some((48.7784, 9.18)));
}

#[test]
fn a_link_that_asks_for_a_search_a_place_off_the_map_or_another_scheme_is_no_place() {
    assert_eq!(parse_geo_place("geo:0,0?q=Marktplatz+T%C3%BCbingen"), None, "a name is searched, not read");
    assert_eq!(parse_geo_place("geo:0,0"), None, "no position and nothing asked");
    assert_eq!(parse_geo_place("geo:91,0"), None, "past the pole");
    assert_eq!(parse_geo_place("geo:0,181"), None, "past the date line");
    assert_eq!(parse_geo_place("geo:nan,inf"), None);
    assert_eq!(parse_geo_place("geo:48.7784"), None, "one number");
    assert_eq!(parse_geo_place("geo:"), None);
    assert_eq!(parse_geo_place("https://example.org/48.7784,9.18"), None);
    assert_eq!(parse_geo_place("mailto:a@b.c"), None);
    assert_eq!(parse_geo_place(""), None);
}

#[test]
fn a_text_too_long_to_be_a_link_is_no_link_and_nothing_is_read_past_the_limit() {
    let long = format!("geo:48.7784,9.18?q={}", "x".repeat(MAX_GEO_LINK_CHARS));
    assert_eq!(parse_geo_place(&long), None);
    assert_eq!(parse_geo_place(&format!("geo:48.7784,9.18;{}", "u".repeat(5_000_000))), None);
    // a bad escape stays as written and does not stop the reading
    assert_eq!(parse_geo_place("geo:0,0?q=48.7784,9.18(100%+sure%2)").map(|(at, _)| at), Some((48.7784, 9.18)));
}

#[test]
fn a_geo_link_pasted_into_a_field_is_a_place_like_typed_coordinates() {
    assert_eq!(parse_place("geo:48.7784,9.18"), Some((48.7784, 9.18)));
    assert_eq!(parse_place("48.7784, 9.18"), Some((48.7784, 9.18)), "typed coordinates are as before");
    assert_eq!(parse_place("48.7784 N 9.18 E"), Some((48.7784, 9.18)));
    assert_eq!(parse_place("Stuttgart"), None);
    assert_eq!(parse_place("geo:0,0?q=Stuttgart"), None);
}
