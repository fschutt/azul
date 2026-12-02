//! The arguments of the ops: plain JSON text, no window.

use super::*;

#[test]
fn the_place_in_the_list_is_read_from_the_arguments() {
    assert_eq!(index_of("{\"index\": 4}"), 4);
    assert_eq!(index_of("{\"index\":0}"), 0);
    assert_eq!(index_of("{}"), 0, "none: the first");
    assert_eq!(index_of(""), 0);
    assert_eq!(index_of("not json"), 0);
    assert_eq!(index_of("{\"index\": -3}"), 0, "no place before the first");
    assert_eq!(index_of("{\"index\": \"two\"}"), 0);
}

#[test]
fn the_ops_are_named_with_the_apps_prefix() {
    assert!(LOAD_SAMPLE.starts_with("azcontacts_"));
    assert!(OPEN_SHEET.starts_with("azcontacts_"));
    assert_ne!(LOAD_SAMPLE, OPEN_SHEET);
}
