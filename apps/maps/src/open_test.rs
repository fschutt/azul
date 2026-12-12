//! What AzMaps does with what the system asks it to open: a place file, a `geo:` link, a text.

use super::*;

fn place(at: (f64, f64), label: Option<&str>) -> Opened {
    Opened::Place { at, label: label.map(str::to_string) }
}

#[test]
fn a_geo_link_with_a_position_is_a_place_and_its_label_names_it() {
    assert_eq!(opened_as(OpenKind::Url, "geo:48.7784,9.18", None), place((48.7784, 9.18), None));
    assert_eq!(opened_as(OpenKind::Url, "geo:48.7784,9.18?z=15", None), place((48.7784, 9.18), None));
    assert_eq!(
        opened_as(OpenKind::Url, "geo:0,0?q=48.7784,9.18(Stuttgart%20Hbf)", None),
        place((48.7784, 9.18), Some("Stuttgart Hbf")),
        "Android's own form: the position is in q, the label in brackets"
    );
}

#[test]
fn a_geo_link_that_asks_for_a_name_is_a_search() {
    assert_eq!(opened_as(OpenKind::Url, "geo:0,0?q=Stuttgart", None), Opened::Search("Stuttgart".to_string()));
    assert_eq!(
        opened_as(OpenKind::Url, "geo:0,0?q=Caf%C3%A9+am+Markt(Home)", None),
        Opened::Search("Caf\u{e9} am Markt".to_string()),
        "escapes and plus signs are read, the label in brackets is not part of the name"
    );
    assert_eq!(geo_search("geo:48.7784,9.18"), None, "a link with a position names a place, it is not searched");
    assert_eq!(geo_search("geo:0,0?q=48.7784,9.18"), None, "coordinates in q are a place, not a name");
    assert_eq!(geo_search("https://example.org/?q=x"), None, "another scheme");
}

#[test]
fn a_link_that_is_no_place_and_asks_for_nothing_is_refused_with_its_reason() {
    for link in ["geo:", "geo:abc", "geo:95,10", "geo:0,0", "https://example.org/", "mailto:a@b.c", ""] {
        assert_eq!(opened_as(OpenKind::Url, link, None), Opened::Refused(OpenRefusal::NotAPlace), "{link:?}");
    }
}

#[test]
fn a_text_with_coordinates_is_a_place_and_any_other_text_is_searched() {
    assert_eq!(opened_as(OpenKind::Text, "48.7784, 9.18", None), place((48.7784, 9.18), None));
    assert_eq!(opened_as(OpenKind::Text, "  Stuttgart Hauptbahnhof \n", None), Opened::Search("Stuttgart Hauptbahnhof".to_string()));
    assert_eq!(opened_as(OpenKind::Text, "   ", None), Opened::Refused(OpenRefusal::Empty));
}

#[test]
fn a_search_name_longer_than_the_search_takes_is_refused_not_cut() {
    let long = "x".repeat(300);
    assert_eq!(opened_as(OpenKind::Text, &long, None), Opened::Refused(OpenRefusal::TooLong));
    assert_eq!(opened_as(OpenKind::Url, &format!("geo:0,0?q={long}"), None), Opened::Refused(OpenRefusal::TooLong));
    let fits = "x".repeat(256);
    assert_eq!(opened_as(OpenKind::Text, &fits, None), Opened::Search(fits));
}

#[test]
fn a_file_is_imported_from_its_working_copy_and_one_without_a_copy_is_refused() {
    assert_eq!(
        opened_as(OpenKind::File, "", Some("/data/imports/track (2).gpx")),
        Opened::File("/data/imports/track (2).gpx".to_string())
    );
    assert_eq!(opened_as(OpenKind::File, "", None), Opened::Refused(OpenRefusal::NoCopy));
    assert_eq!(opened_as(OpenKind::File, "", Some("  ")), Opened::Refused(OpenRefusal::NoCopy));
}

#[test]
fn every_refusal_has_words_in_both_languages() {
    for refusal in [OpenRefusal::NoCopy, OpenRefusal::NotAPlace, OpenRefusal::Empty, OpenRefusal::TooLong] {
        let key = refusal.key();
        assert!(crate::l10n::EN.contains(&format!("{key} =")), "{key} is missing in en.ftl");
        assert!(crate::l10n::DE.contains(&format!("{key} =")), "{key} is missing in de.ftl");
    }
}
