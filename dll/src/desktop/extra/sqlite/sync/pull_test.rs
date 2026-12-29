//! What a server answers to a pull is somebody else's text.

use super::*;

fn change(value: &str) -> Json {
    Json::parse(&format!(
        r#"{{"store":"notes","key":{{"t":"int","v":1}},"value":{value},"modified":5}}"#
    ))
    .expect("the answer is JSON")
}

/// Four bytes that are three letters: the second pair of digits would begin inside the `é`, and
/// cutting there ended the program.
#[test]
fn a_blob_with_a_letter_of_two_bytes_is_a_change_that_cannot_be_read() {
    assert!(op_from_json(&change(r#"{"t":"blob","v":"aé1"}"#)).is_none());
    assert!(op_from_json(&change(r#"{"t":"blob","v":"0g"}"#)).is_none());

    let read = op_from_json(&change(r#"{"t":"blob","v":"00ff"}"#)).expect("a change");
    assert_eq!(
        read.value,
        Some(DbValue::Blob(U8Vec::from_vec(vec![0x00, 0xff])))
    );
}
