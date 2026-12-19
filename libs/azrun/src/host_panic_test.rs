use super::*;

const TAG: &str = "0123456789abcdef0123456789abcdef";

/// The line the engine prints, as libs/azci/src/host_panic.rs makes it.
fn tagged(tag: &str, message: &str) -> String {
    format!("wasmer host panic [{tag}]: panicked at lib/wasix/src/a.rs:1:2: {message}")
}

#[test]
fn a_tag_is_32_hex_digits_and_new_each_time() {
    let (one, two) = (new_tag().unwrap(), new_tag().unwrap());
    assert!(is_tag(&one) && is_tag(&two), "{one} {two}");
    assert_ne!(one, two);
}

#[test]
fn only_a_line_that_starts_with_the_tag_of_the_run_is_a_host_panic() {
    assert_eq!(reason_in(&tagged(TAG, "boom"), TAG).as_deref(), Some("the engine panicked (host): panicked at lib/wasix/src/a.rs:1:2: boom"));
    assert_eq!(reason_in(&format!("{}\r\n", tagged(TAG, "boom")), TAG).as_deref(), Some("the engine panicked (host): panicked at lib/wasix/src/a.rs:1:2: boom"));
    assert_eq!(reason_in(&tagged("fedcba9876543210fedcba9876543210", "boom"), TAG), None);
    assert_eq!(reason_in("thread 'main' panicked at src/lib.rs:3:5:", TAG), None);
    assert_eq!(reason_in(&format!("guest says: {}", tagged(TAG, "boom")), TAG), None);
    assert_eq!(reason_in("wasmer host panic []: panicked at x:1:1: y", ""), None);
}

#[test]
fn a_reason_keeps_at_most_300_characters() {
    let reason = reason_in(&tagged(TAG, &"x".repeat(5000)), TAG).unwrap();
    assert_eq!(reason.chars().count(), "the engine panicked (host): ".len() + REASON_CHARS);
}

#[test]
fn a_watch_keeps_the_first_reason() {
    let watch = Watch::new(TAG.to_string());
    watch.look("thread 'main' panicked at src/lib.rs:3:5:");
    assert_eq!(watch.found(), None);
    watch.clone().look(&tagged(TAG, "first"));
    watch.look(&tagged(TAG, "second"));
    assert_eq!(watch.found().as_deref(), Some("the engine panicked (host): panicked at lib/wasix/src/a.rs:1:2: first"));
}
