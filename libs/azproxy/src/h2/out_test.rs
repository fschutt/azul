use super::*;

fn page(bytes: usize) -> Arc<[u8]> {
    (0..bytes).map(|at| u8::try_from(at % 251).unwrap_or(0)).collect()
}

/// Everything that waits, taken `step` bytes at a time.
fn drained(out: &mut Out, step: usize) -> Vec<u8> {
    let mut all = Vec::new();
    while !out.is_empty() {
        let mut parts = [IoSlice::new(&[]); MOST_PARTS];
        let count = out.parts(&mut parts);
        assert!(count > 0, "{} bytes wait and none is named", out.len());
        let now: Vec<u8> = parts[..count].iter().flat_map(|part| part.iter().copied()).take(step).collect();
        all.extend_from_slice(&now);
        out.sent(now.len());
    }
    all
}

#[test]
fn everything_goes_out_once_and_in_its_order_however_little_is_taken() {
    let (large, small) = (page(40_000), page(100));
    for step in [1, 9, 1_000, 16_384, usize::MAX] {
        let (mut out, mut wanted) = (Out::default(), Vec::new());
        for round in 0..5u8 {
            out.own.extend_from_slice(&[round; 9]);
            wanted.extend_from_slice(&[round; 9]);
            out.share(&large, 5_000 * usize::from(round), 5_000 * usize::from(round) + 16_000);
            wanted.extend_from_slice(&large[5_000 * usize::from(round)..][..16_000]);
            out.share(&small, 0, 100);
            wanted.extend_from_slice(&small);
        }
        // Two pieces with nothing between them.
        out.share(&large, 0, 2_000);
        wanted.extend_from_slice(&large[..2_000]);
        assert_eq!(out.len(), wanted.len());
        assert!(drained(&mut out, step) == wanted, "taken {step} at a time");
    }
}

#[test]
fn a_page_is_named_and_not_copied() {
    let page = page(12_000);
    let mut out = Out::default();
    out.own.extend_from_slice(b"head");
    out.share(&page, 0, 12_000);
    let mut parts = [IoSlice::new(&[]); MOST_PARTS];
    assert_eq!(out.parts(&mut parts), 2);
    assert_eq!(parts[1].as_ptr(), page.as_ptr(), "the bytes of the page itself");
    assert_eq!(out.own.len(), 4);
}

#[test]
fn what_is_out_does_not_pile_up_behind_an_answer_without_an_end() {
    let page = page(16_384);
    let (mut out, mut wanted, mut got) = (Out::default(), 0usize, 0usize);
    for _ in 0..2_000 {
        // As a connection does it: never empty, topped up before each record.
        out.own.extend_from_slice(&[7; 300]);
        out.share(&page, 0, 16_384);
        wanted += 300 + 16_384;
        let take = (out.len() - 200).min(16_600);
        out.sent(take);
        got += take;
        assert_eq!(out.len(), wanted - got);
    }
    assert!(out.own.len() < 3 * MOST_BEHIND, "{} bytes are held", out.own.len());
    assert!(out.shared.len() < 200, "{} pieces are held", out.shared.len());
}

#[test]
fn more_pieces_than_can_be_named_go_out_in_turns() {
    let page = page(LEAST_SHARED);
    let (mut out, mut wanted) = (Out::default(), Vec::new());
    for round in 0..100u8 {
        out.own.push(round);
        wanted.push(round);
        out.share(&page, 0, LEAST_SHARED);
        wanted.extend_from_slice(&page);
    }
    assert!(drained(&mut out, usize::MAX) == wanted);
}

#[test]
fn a_page_is_let_go_as_soon_as_its_bytes_are_out() {
    let page = page(5_000);
    let mut out = Out::default();
    out.share(&page, 0, 5_000);
    out.own.extend_from_slice(b"rest");
    assert_eq!(Arc::strong_count(&page), 2);
    out.sent(5_000);
    assert_eq!((Arc::strong_count(&page), out.len()), (1, 4));
}
