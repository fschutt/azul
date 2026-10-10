//! The S3 front's rules that need no node: the s3s configuration, the access helpers, the handlers'
//! pure parts. The front as a whole (s3s + the configuration) is in `front_tests.rs`.

use super::*;

#[test]
fn a_browser_form_upload_is_a_write_and_the_front_takes_none() {
    // s3s runs PostObject through put_object: it must count as a write wherever writes are refused
    assert!(auth::is_write("PostObject"));
    let c = s3_config();
    assert!(
        !c.allow_post_signature,
        "presigned POST is not in §6: a signed form is refused before access"
    );
    // an anonymous form is parsed before the access check: its fields and file stay tiny
    assert_eq!(
        c.post_object_max_file_size, 0,
        "an anonymous form's file is never buffered"
    );
    assert!(
        c.form_max_fields_size <= 64 * 1024,
        "{}",
        c.form_max_fields_size
    );
    assert!(
        c.form_max_field_size <= 8 * 1024,
        "{}",
        c.form_max_field_size
    );
    assert!(c.form_max_parts <= 16, "{}", c.form_max_parts);
}

#[test]
fn a_prefix_scoped_credential_names_no_key_and_lists_nothing_outside_its_prefix() {
    let p = Some("photos/");
    assert!(auth::key_in_scope(p, "photos/a.jpg"));
    assert!(!auth::key_in_scope(p, "docs/a.pdf"));
    assert!(
        !auth::key_in_scope(p, "photos"),
        "the prefix without its slash is outside"
    );
    assert!(auth::key_in_scope(None, "anything"));
    assert!(auth::prefix_in_scope(p, "photos/"));
    assert!(auth::prefix_in_scope(p, "photos/2024/"));
    assert!(!auth::prefix_in_scope(p, ""), "the whole bucket");
    assert!(
        !auth::prefix_in_scope(p, "pho"),
        "a shorter prefix lists the neighbours' names"
    );
    assert!(!auth::prefix_in_scope(p, "docs/"));
    assert!(auth::prefix_in_scope(None, ""));
}

#[test]
fn an_upload_id_names_one_key_and_another_key_finds_no_such_upload() {
    assert!(auth::upload_for_key("photos/a.mov", "photos/a.mov"));
    assert!(!auth::upload_for_key("docs/b.mov", "photos/a.mov"));
}
