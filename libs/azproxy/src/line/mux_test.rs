use super::*;

/// A frame of the page, written on its own.
fn page(kind: u8, id: u32, body: &[u8]) -> Vec<u8> {
    [&[kind][..], &id.to_be_bytes(), body].concat()
}

/// Everything that can go out now: (kind, stream, body). Reads the WebSocket head itself.
fn drain(mux: &mut Mux) -> Vec<(u8, u32, Vec<u8>)> {
    let mut frames = Vec::new();
    loop {
        let mut out = Vec::new();
        if mux.next(&mut out).is_none() {
            assert!(out.is_empty());
            return frames;
        }
        assert_eq!(out[0], 0x82);
        let at = match out[1] {
            127 => 10,
            126 => 4,
            _ => 2,
        };
        frames.push((out[at], u32::from_be_bytes(out[at + 1..at + 5].try_into().unwrap()), out[at + 5..].to_vec()));
    }
}

fn open(mux: &mut Mux, id: u32) {
    assert_eq!(mux.take(page(1, id, b"{}")).unwrap(), Asked::Open { id, text: b"{}".to_vec() });
}

#[test]
fn a_large_answer_does_not_stop_a_small_one() {
    let mut mux = Mux::default();
    open(&mut mux, 1);
    open(&mut mux, 2);
    mux.send(1, vec![1; 60_000]);
    let mut out = Vec::new();
    assert_eq!(mux.next(&mut out), Some((1, false)));
    // The small answer is ready while the large one is on its way: it is the next frame.
    mux.send(2, b"small".to_vec());
    mux.close(2, None);
    let frames = drain(&mut mux);
    assert_eq!((frames[0].0, frames[0].1, frames[0].2.as_slice()), (3, 2, &b"small"[..]));
    let large: usize = frames.iter().filter(|frame| frame.1 == 1).map(|frame| frame.2.len()).sum();
    assert_eq!((large, mux.len()), (60_000 - TURN, 1));
    assert!(frames.contains(&(6, 2, Vec::new())));
    assert!(frames.iter().all(|frame| frame.2.len() <= TURN));
}

#[test]
fn a_stream_stops_at_its_credit_and_goes_on_with_more() {
    let mut mux = Mux::default();
    open(&mut mux, 7);
    let bytes: Vec<u8> = (0..200_000u32).map(|at| at as u8).collect();
    mux.send(7, bytes[..150_000].to_vec());
    mux.send(7, bytes[150_000..].to_vec());
    mux.end(7);
    let mut got: Vec<u8> = drain(&mut mux).into_iter().flat_map(|frame| frame.2).collect();
    assert_eq!((got.len(), mux.waiting(7), mux.is_ready()), (CREDIT as usize, 200_000 - CREDIT as usize, false));
    assert_eq!(mux.stuck().collect::<Vec<_>>(), [7]);
    while got.len() < bytes.len() {
        assert_eq!(mux.take(page(4, 7, &10_001u32.to_be_bytes())).unwrap(), Asked::Room { id: 7 });
        let more = drain(&mut mux);
        assert!(!more.is_empty());
        got.extend(more.iter().filter(|frame| frame.0 == 3).flat_map(|frame| frame.2.clone()));
        if got.len() == bytes.len() {
            assert_eq!(more.last().unwrap(), &(5, 7, Vec::new()));
        }
    }
    assert!(got == bytes);
    assert_eq!(drain(&mut mux), []);
}

#[test]
fn what_the_page_sends_is_bounded_by_what_was_used_up() {
    let mut mux = Mux::default();
    open(&mut mux, 1);
    assert_eq!(mux.take(page(3, 1, &[0; 65_536])).unwrap(), Asked::Data { id: 1, bytes: vec![0; 65_536] });
    let mut spent = Mux::default();
    open(&mut spent, 1);
    spent.take(page(3, 1, &[0; 65_536])).unwrap();
    assert_eq!(spent.take(page(3, 1, b"x")).unwrap_err().code, 1002);
    // Half of it was used: the page may send that much, and no more.
    mux.used(1, 40_000);
    assert_eq!(drain(&mut mux), [(4, 1, 40_000u32.to_be_bytes().to_vec())]);
    assert!(mux.take(page(3, 1, &[0; 40_000])).is_ok());
    assert_eq!(mux.take(page(3, 1, b"x")).unwrap_err().code, 1002);
}

#[test]
fn a_frame_that_no_page_sends_ends_the_socket() {
    let cases: [(&str, Vec<u8>); 15] = [
        ("no head", vec![3, 0, 0, 0]),
        ("stream 0", page(1, 0, b"{}")),
        ("a number that is too high", page(1, 0x8000_0000, b"{}")),
        ("a kind of the server", page(2, 1, b"{}")),
        ("a kind nobody knows", page(77, 1, b"")),
        ("open twice", page(1, 1, b"{}")),
        ("a long text", page(1, 9, &[b' '; MOST_OPEN + 1])),
        ("bytes for a stream that never was", page(3, 2, b"x")),
        ("no bytes", page(3, 1, b"")),
        ("credit of 0", page(4, 1, &[0; 4])),
        ("credit of three bytes", page(4, 1, &[1; 3])),
        ("credit without end", page(4, 1, &u32::MAX.to_be_bytes())),
        ("a token on a stream", page(7, 1, b"x")),
        ("no token", page(7, 0, b"")),
        ("a hello of the page", page(8, 0, b"{}")),
    ];
    for (what, bytes) in cases {
        let mut mux = Mux::default();
        open(&mut mux, 1);
        assert_eq!(mux.take(bytes).map_err(|fault| fault.code), Err(1002), "{what}");
    }
    let mut mux = Mux::default();
    open(&mut mux, 1);
    assert_eq!(mux.take(page(5, 1, b"")).unwrap(), Asked::End { id: 1 });
    assert!(mux.take(page(3, 1, b"x")).is_err());
    let mut mux = Mux::default();
    open(&mut mux, 5);
    assert!(mux.take(page(1, 4, b"{}")).is_err(), "a lower number");
}

#[test]
fn frames_that_crossed_with_the_end_are_dropped_and_only_so_many() {
    let mut mux = Mux::default();
    open(&mut mux, 1);
    mux.take(page(3, 1, &[0; 1_000])).unwrap();
    mux.cut(1, &Refusal::after("AZ_LIMIT", "too much", 0));
    let frames = drain(&mut mux);
    assert_eq!((frames.len(), frames[0].0, frames[0].1), (1, 6, 1));
    let said: Value = serde_json::from_slice(&frames[0].2).unwrap();
    assert_eq!(said, json!({ "error": "AZ_LIMIT", "message": "too much", "retry_after": 1 }));
    assert_eq!(mux.take(page(3, 1, &[0; 64_536])).unwrap(), Asked::Nothing);
    assert_eq!(mux.take(page(4, 1, &5u32.to_be_bytes())).unwrap(), Asked::Nothing);
    assert_eq!(mux.take(page(5, 1, b"")).unwrap(), Asked::Nothing);
    assert_eq!(mux.take(page(6, 1, b"")).unwrap(), Asked::Nothing);
    // The credit it had is spent: it goes on sending to nobody.
    assert!(mux.take(page(3, 1, b"x")).is_err());
}

#[test]
fn a_datagram_is_never_cut_and_waits_for_credit_of_its_size() {
    let mut mux = Mux::default();
    open(&mut mux, 1);
    mux.opened(1, true, &json!({}));
    for size in [1_400usize, 60_000, 5_000] {
        mux.send(1, vec![9; size]);
    }
    assert_eq!(drain(&mut mux).iter().map(|frame| (frame.0, frame.2.len())).collect::<Vec<_>>(), [(2, 2), (3, 1_400), (3, 60_000)]);
    mux.take(page(4, 1, &5_000u32.to_be_bytes())).unwrap();
    assert_eq!(drain(&mut mux), [(3, 1, vec![9; 5_000])]);
}

#[test]
fn a_page_that_never_reads_is_noticed_by_the_short_frames_too() {
    let mut mux = Mux::default();
    for id in 1..=(MOST_NOTES as u32 + 1) {
        assert!(!mux.is_stuffed());
        open(&mut mux, id);
        mux.cut(id, &Refusal::new("AZ_DENIED", "no"));
    }
    assert!(mux.is_stuffed());
}

#[test]
fn nothing_goes_out_after_the_end_of_a_stream() {
    let mut mux = Mux::default();
    open(&mut mux, 1);
    mux.send(1, b"a".to_vec());
    mux.end(1);
    mux.send(1, b"b".to_vec());
    mux.close(1, None);
    mux.close(1, Some(&Refusal::new("AZ_AWAY", "late")));
    assert_eq!(drain(&mut mux), [(3, 1, b"a".to_vec()), (6, 1, Vec::new())]);
    assert!(mux.is_empty());
}
