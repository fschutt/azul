//! The sizes the client and the service agree on, and what a room's view may change.

use super::*;
use serde_json::json;

#[test]
fn the_defaults_are_the_numbers_of_the_services_settings() {
    assert_eq!(SEALED_CHARS, 4096);
    assert_eq!(MEMBERS, 100);
    assert_eq!(BODY_BYTES, 32 * 1024);
    assert_eq!(KEY_BODY_BYTES, 1024 * 1024);
    assert_eq!(MESSAGE_BODY_BYTES, 32 * 1024);
    assert_eq!(MESSAGE_CHARS, 8192);
    let defaults = ServiceLimits::default();
    assert_eq!(
        (defaults.members, defaults.key_body_bytes, defaults.body_bytes, defaults.message_body_bytes),
        (100, 1_048_576, 32_768, 32_768)
    );
}

#[test]
fn a_key_for_a_full_room_fits_with_room_to_spare() {
    // A sealed copy is about 1,800 bytes: 2,400 characters.
    let for_100 = key_body_bytes(100, 2400);
    assert!((250_000..300_000).contains(&for_100), "{for_100}");
    assert!(for_100 < KEY_BODY_BYTES / 3);
    assert!(members_in(KEY_BODY_BYTES, 2400) > 350, "{}", members_in(KEY_BODY_BYTES, 2400));
    assert!(members_in(KEY_BODY_BYTES, 2400) < 450);
    assert_eq!(members_in(100, 2400), 0, "a body that is smaller than its fixed part holds none");
    assert_eq!(key_body_bytes(usize::MAX, 2400), usize::MAX, "no overflow");
}

#[test]
fn a_view_changes_a_number_it_lists_and_leaves_the_rest() {
    let defaults = ServiceLimits::default();
    assert_eq!(defaults.with_view(&json!({})), defaults);
    let raised = defaults.with_view(&json!({"members": 250, "key_body_bytes": 2_000_000}));
    assert_eq!((raised.members, raised.key_body_bytes), (250, 2_000_000));
    assert_eq!((raised.body_bytes, raised.message_body_bytes), (BODY_BYTES, MESSAGE_BODY_BYTES));
    let lowered = defaults.with_view(&json!({"members": 20}));
    assert_eq!(lowered.members, 20);
}

#[test]
fn a_view_with_no_limit_or_nonsense_is_not_taken() {
    let defaults = ServiceLimits::default();
    for view in [
        json!({"members": 0}),
        json!({"members": -3}),
        json!({"members": "many"}),
        json!({"members": 1.5}),
        json!({"members": u64::MAX}),
        json!({"key_body_bytes": null}),
        json!([1, 2, 3]),
        json!("text"),
    ] {
        assert_eq!(defaults.with_view(&view), defaults, "{view}");
    }
}
