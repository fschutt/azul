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
