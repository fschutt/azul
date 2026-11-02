//! ARCH27 K8-16: the token Worker's body cap held only for a body that declared a parseable
//! `content-length`; a chunked body, or one whose length did not parse, was read whole first.

use super::*;

/// A declared length over the cap, or one that is not a number, is refused before a byte is read;
/// none declared goes on to the capped read.
#[test]
fn k8_16_a_declared_length_is_checked_and_a_bad_one_is_refused() {
    assert_eq!(declared_body(None), Ok(()));
    assert_eq!(declared_body(Some("10240")), Ok(()));
    assert_eq!(
        declared_body(Some(&MAX_BODY_BYTES.to_usize().to_string())),
        Ok(())
    );
    assert_eq!(
        declared_body(Some(&(MAX_BODY_BYTES.to_usize() + 1).to_string())),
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
        taken,
        MAX_BODY_BYTES.to_usize(),
        "four pieces of 64 KiB, the fifth refused"
    );
    assert!(body.into_bytes().len() <= MAX_BODY_BYTES.to_usize());
    let mut small = CappedBody::default();
    small.push(b"{\"a\":").unwrap();
    small.push(b"1}").unwrap();
    assert_eq!(small.into_bytes(), b"{\"a\":1}".to_vec());
}

/// A body that hands out `pieces` of `len` bytes, counting how many were pulled; `broken`: the
/// piece at that index fails.
struct Pieces {
    len: usize,
    pieces: usize,
    pulled: usize,
    broken: Option<usize>,
}

impl BodyPieces for Pieces {
    type Error = &'static str;
    async fn next_piece(&mut self) -> Option<Result<Vec<u8>, &'static str>> {
        if self.pulled == self.pieces {
            return None;
        }
        self.pulled += 1;
        if self.broken == Some(self.pulled - 1) {
            return Some(Err("reset"));
        }
        Some(Ok(vec![7u8; self.len]))
    }
}

/// TESTREVIEW27 (report 6, on 2ed81c0a): the tests above ran `CappedBody` alone, and the Worker's
/// `read_body` was built by no test, so a Worker back on `req.bytes()` stayed green. The Worker
/// reads through [`read_capped`] now: a 1 MiB chunked body is refused at its fifth 64 KiB piece,
/// and the pieces after it are never pulled; one within the cap comes through whole, and a body
/// that breaks off is an error of its own, not a refusal.
#[test]
fn k8_16_read_capped_stops_pulling_at_the_fifth_64_kib_piece_of_a_1_mib_body() {
    let mut big = Pieces {
        len: 64 * 1024,
        pieces: 16,
        pulled: 0,
        broken: None,
    };
    let got = super::tests::ready(read_capped(&mut big));
    assert_eq!(got, Err(CappedRead::Refused(BodyRefusal::TooLarge)));
    assert_eq!(
        big.pulled, 5,
        "four pieces fill the cap, the fifth passes it"
    );
    let mut small = Pieces {
        len: 1000,
        pieces: 3,
        pulled: 0,
        broken: None,
    };
    assert_eq!(
        super::tests::ready(read_capped(&mut small)),
        Ok(vec![7u8; 3000])
    );
    let mut broken = Pieces {
        len: 10,
        pieces: 3,
        pulled: 0,
        broken: Some(1),
    };
    assert_eq!(
        super::tests::ready(read_capped(&mut broken)),
        Err(CappedRead::Broken("reset"))
    );
}
