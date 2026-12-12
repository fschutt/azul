use super::*;

#[test]
fn the_numbers_of_the_design_are_the_numbers_of_the_code() {
    assert_eq!(MAX_ROWS, 100_000);
    assert_eq!(MAX_TEXT_BYTES, 64 * 1024);
    assert_eq!(MAX_PARAMS, 64);
    assert_eq!(MAX_SCENE_BYTES, 16 * 1024 * 1024);
    assert_eq!(MAX_CSV_BYTES, 64 * 1024 * 1024);
    assert_eq!((MAX_EMAIL_CHARS, MAX_NAME_CHARS), (254, 200));
    assert_eq!((MIN_PASSWORD_CHARS, MAX_PASSWORD_CHARS), (12, 1_024));
}

#[test]
fn the_password_range_is_not_empty() {
    assert!(MIN_PASSWORD_CHARS < MAX_PASSWORD_CHARS);
}

#[test]
fn a_limit_inside_the_range_is_kept_as_it_is() {
    let asked = Limits { max_rows: 250_000, max_text_bytes: 1 << 20, max_params: 100 };
    let (limits, notes) = clamp_limits(asked);
    assert_eq!(limits, asked);
    assert!(notes.is_empty());
}

#[test]
fn a_limit_outside_the_range_is_capped_and_a_sentence_says_so() {
    let (limits, notes) = clamp_limits(Limits { max_rows: 1, max_text_bytes: usize::MAX, max_params: 0 });
    assert_eq!((limits.max_rows, limits.max_text_bytes, limits.max_params), (ROWS_RANGE.0, TEXT_RANGE.1, PARAMS_RANGE.0));
    assert_eq!(notes.len(), 3);
    assert!(notes[0].contains("rows per query") && notes[0].contains("raised"), "{}", notes[0]);
    assert!(notes[1].contains("lowered"), "{}", notes[1]);
}

#[test]
fn the_default_limits_are_inside_their_ranges() {
    let (limits, notes) = clamp_limits(Limits::default());
    assert_eq!(limits, Limits::default());
    assert!(notes.is_empty());
}

#[test]
fn the_sentences_name_the_size_and_the_cap() {
    assert!(text_too_long(70_000, 65_536).contains("70000") && text_too_long(70_000, 65_536).contains("65536"));
    assert!(array_too_long(5_000_000, 4_194_304).contains("in parts"));
    assert!(too_many_params(70, 64).contains("70") && too_many_params(70, 64).contains("64"));
    assert!(page_too_large(200, 100).contains("smaller page"));
}

#[test]
fn every_cap_is_listed_once_with_the_value_of_its_constant() {
    let mut names = std::collections::BTreeSet::new();
    for cap in CAPS.iter() {
        assert!(names.insert(cap.name), "{} is listed twice", cap.name);
        assert!(cap.value > 0);
    }
    assert_eq!(CAPS.iter().find(|c| c.name == "rows per query").map(|c| c.value), Some(MAX_ROWS));
    assert!(CAPS.iter().filter(|c| c.settable).count() == 3);
}

#[test]
fn the_ranges_hold_the_defaults() {
    assert!((ROWS_RANGE.0..=ROWS_RANGE.1).contains(&MAX_ROWS));
    assert!((TEXT_RANGE.0..=TEXT_RANGE.1).contains(&MAX_TEXT_BYTES));
    assert!((PARAMS_RANGE.0..=PARAMS_RANGE.1).contains(&MAX_PARAMS));
}
