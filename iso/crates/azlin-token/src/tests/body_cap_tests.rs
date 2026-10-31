//! ARCH27 K8-16: the token Worker's body cap held only for a body that declared a parseable
//! `content-length`; a chunked body, or one whose length did not parse, was read whole first.

use super::*;

/// A declared length over the cap, or one that is not a number, is refused before a byte is read;
/// none declared goes on to the capped read.
#[test]
fn k8_16_a_declared_length_is_checked_and_a_bad_one_is_refused() {
    assert_eq!(declared_body(None), Ok(()));
    assert_eq!(declared_body(Some("10240")), Ok(()));
    assert_eq!(declared_body(Some(&MAX_BODY_BYTES.to_string())), Ok(()));
    assert_eq!(
        declared_body(Some(&(MAX_BODY_BYTES + 1).to_string())),
        Err(BodyRefusal::TooLarge)
    );
    assert_eq!(
        declared_body(Some("18446744073709551616")),
        Err(BodyRefusal::BadLength),
        "past u64: not a length"
    );
    for bad in ["12abc", "-1", "", "1e9"] {
        assert_eq!(
            declared_body(Some(bad)),
            Err(BodyRefusal::BadLength),
            "{bad:?}"
        );
    }
    assert_eq!(BodyRefusal::TooLarge.response().status, 413);
    assert_eq!(BodyRefusal::BadLength.response().status, 400);
}

/// A body without a length (chunked) is taken piece by piece and refused at the first piece past
/// the cap: it never holds more than the cap, while one within it comes through whole.
#[test]
fn k8_16_a_chunked_body_is_refused_once_it_passes_the_cap_never_read_whole() {
    let piece = vec![7u8; 64 * 1024];
    let mut body = CappedBody::default();
    let mut taken = 0usize;
    let refused = (0..1000).find_map(|_| match body.push(&piece) {
        Ok(()) => {
            taken += piece.len();
            None
        }
        Err(e) => Some(e),
    });
    assert_eq!(refused, Some(BodyRefusal::TooLarge));
    assert_eq!(
        taken, MAX_BODY_BYTES,
        "four pieces of 64 KiB, the fifth refused"
    );
    assert!(body.into_bytes().len() <= MAX_BODY_BYTES);
    let mut small = CappedBody::default();
    small.push(b"{\"a\":").unwrap();
    small.push(b"1}").unwrap();
    assert_eq!(small.into_bytes(), b"{\"a\":1}".to_vec());
}
