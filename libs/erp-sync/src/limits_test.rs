use super::*;

#[test]
fn the_numbers_of_the_design_are_the_numbers_of_the_code() {
    assert_eq!(MAX_CHANGE_FILE_BYTES, 1024 * 1024);
    assert_eq!(MAX_CHANGE_FILES, 100_000);
    assert_eq!(MAX_DEVICE_ID_BYTES, 64);
}
