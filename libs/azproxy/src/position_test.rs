use super::{Position, LABEL_MAX};

fn place(text: &str) -> Position {
    Position::parse(text, None).unwrap()
}

#[test]
fn a_place_is_two_numbers_of_degrees_kept_as_millionths() {
    let found = Position::parse("37.77,-122.42", Some("San Francisco")).unwrap();
    assert_eq!((found.lat, found.lon), (37_770_000, -122_420_000));
    assert_eq!(found.label.as_deref(), Some("San Francisco"));
    assert_eq!(found.coordinates(), "37.77,-122.42");
    assert_eq!(found.words(), "San Francisco (37.77,-122.42)");
    assert_eq!(place("0,0").coordinates(), "0,0");
    assert_eq!(place(" +48.856614 , 2.352222 ").coordinates(), "48.856614,2.352222");
    assert_eq!(place("-0.5,10").coordinates(), "-0.5,10");
    assert_eq!(place("48.1,11.5").words(), "48.1,11.5");
}

#[test]
fn the_edges_of_the_ranges_are_places_and_one_step_past_them_is_refused_with_the_range_named() {
    for edge in ["90,180", "-90,-180", "90,-180", "-90,180", "90.0,180.000000"] {
        place(edge);
    }
    for (text, named) in [("90.000001,0", "-90 to 90"), ("-91,0", "-90 to 90"), ("0,180.000001", "-180 to 180"), ("0,-181", "-180 to 180"), ("0,360", "-180 to 180")] {
        let failure = Position::parse(text, None).unwrap_err();
        assert_eq!(failure.exit, 64, "{text}");
        assert!(failure.message.contains(named), "{text}: {}", failure.message);
    }
}

#[test]
fn a_text_that_is_not_two_decimal_numbers_is_refused_and_says_what_a_place_looks_like() {
    for text in ["", "37.77", "37.77;-122.42", "37.77,-122.42,5", "abc,1", "1,abc", "NaN,0", "1e2,0", "0x10,0", "--1,0", "1.,2", ".5,2", "-,2", "1 2,3", "1234,0", "37.7700001,0"] {
        let failure = Position::parse(text, None).unwrap_err();
        assert_eq!(failure.exit, 64, "{text:?}");
        assert!(failure.message.contains("LAT,LON") || failure.message.contains("decimal degrees"), "{text:?}: {}", failure.message);
    }
    let finer = Position::parse("1.1234567,0", None).unwrap_err();
    assert!(finer.message.contains("more than 6 digits"), "{}", finer.message);
}

#[test]
fn a_label_is_one_line_of_at_most_sixty_four_characters() {
    assert_eq!(Position::checked_label("  Frankfurt am Main ").unwrap(), "Frankfurt am Main");
    assert_eq!(Position::checked_label(&"x".repeat(LABEL_MAX)).unwrap().len(), LABEL_MAX);
    for text in ["", "   ", "two\nlines", "tab\there", &"x".repeat(LABEL_MAX + 1)] {
        assert_eq!(Position::checked_label(text).unwrap_err().exit, 64, "{text:?}");
    }
    assert!(Position::parse("1,2", Some("")).is_err());
    let long = Position::checked_label(&"ä".repeat(LABEL_MAX + 1)).unwrap_err();
    assert!(long.message.contains("64"), "{}", long.message);
    assert!(Position::checked_label(&"ä".repeat(LABEL_MAX)).is_ok(), "the limit counts characters, not bytes");
}

#[test]
fn the_distance_is_the_great_circle_in_whole_kilometres() {
    let san_francisco = place("37.7749,-122.4194");
    let new_york = place("40.7128,-74.0060");
    let london = place("51.5074,-0.1278");
    let paris = place("48.8566,2.3522");
    let km = san_francisco.distance_km(&new_york);
    assert!((4125..=4135).contains(&km), "{km}");
    let km = london.distance_km(&paris);
    assert!((340..=348).contains(&km), "{km}");
    assert_eq!(london.distance_km(&paris), paris.distance_km(&london));
    assert_eq!(london.distance_km(&london), 0);
    // Across the date line and over a pole the short way is taken.
    let line = place("0,179.5").distance_km(&place("0,-179.5"));
    assert!((108..=114).contains(&line), "{line}");
    let pole = place("90,0").distance_km(&place("90,100"));
    assert_eq!(pole, 0);
    let half = place("0,0").distance_km(&place("0,180"));
    assert!((20000..=20030).contains(&half), "{half}");
}

#[test]
fn the_file_of_a_place_is_read_back_and_a_damaged_one_is_refused() {
    let found = Position::parse("-33.8688,151.2093", Some("Sydney")).unwrap();
    assert_eq!(found.to_text(), "azproxy-place 1\nlocation -33.8688,151.2093\nlabel Sydney\n");
    assert_eq!(Position::from_text(&found.to_text()).unwrap(), found);
    let bare = place("1.5,2.5");
    assert_eq!(bare.to_text(), "azproxy-place 1\nlocation 1.5,2.5\n");
    assert_eq!(Position::from_text(&bare.to_text()).unwrap(), bare);
    for text in ["", "azproxy-place 2\nlocation 1,2\n", "azproxy-place 1\n", "azproxy-place 1\nlabel x\nlocation 1,2\n", "azproxy-place 1\nlocation 91,2\n", "azproxy-place 1\nlocation 1,2\nlabel A\nextra 1\n"] {
        assert_eq!(Position::from_text(text).unwrap_err().exit, 78, "{text:?}");
    }
}
