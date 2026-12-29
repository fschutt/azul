use super::*;

/// Waits as a visitor does who sends `bytes` every `pause`, until `total` came or his time is over. Returns whether all of it came, and the time.
fn sent(read_seconds: u64, bytes: usize, pause: Duration, total: usize) -> (bool, Duration) {
    let (mut pace, mut here, mut took) = (Pace::new(Duration::from_secs(read_seconds)), 0, Duration::ZERO);
    while here < total {
        if pace.left() < pause {
            return (false, took + pace.left());
        }
        pace.came(pause, bytes);
        here += bytes;
        took += pause;
    }
    (true, took)
}

#[test]
fn a_large_body_at_the_slowest_pace_comes_to_its_end_and_a_trickle_does_not() {
    let second = Duration::from_secs(1);
    // 1 GiB at 8 KiB a second: a day and a half.
    let (whole, took) = sent(10, 8 * 1024, second, 1 << 30);
    assert!(whole && took > Duration::from_secs(130_000), "{took:?}");
    // The same pace in lumps, as a poor network delivers it.
    assert!(sent(10, 72 * 1024, second * 9, 64 << 20).0);
    // A byte every nine seconds, which went on for ever before.
    let (whole, took) = sent(10, 1, second * 9, 1 << 20);
    assert!(!whole && took <= second * 11, "{took:?}");
    // A little too slow: never longer than the time of the bytes that came and `read-seconds`.
    let (whole, took) = sent(10, 7 * 1024, second, 1 << 30);
    assert!(!whole && took < second * 81, "{took:?}");
    // What came fast buys no trickle.
    let mut pace = Pace::new(Duration::from_secs(10));
    pace.came(Duration::ZERO, 100 << 20);
    assert_eq!(pace.left(), second * 10);
}

#[test]
fn a_body_takes_a_place_of_its_address_until_it_is_whole() {
    let counts = Arc::new(AddressCounts::default());
    let limits = Limits { bodies_per_address: 1, ..Limits::default() };
    let here: Option<IpAddr> = Some("203.0.113.7".parse().unwrap());
    let begin = |head: &str, came: usize, ip: Option<IpAddr>| Coming::begin(&counts, head.as_bytes(), came, ip, &limits);
    let open = "POST / HTTP/1.1\r\nHost: a\r\nContent-Length: 5";
    let first = begin(open, 0, here).unwrap();
    assert_eq!(begin(open, 4, here).unwrap_err(), TooMany::OfThisAddress);
    assert_eq!(begin("POST / HTTP/1.1\r\ntransfer-encoding: chunked", 0, here).unwrap_err(), TooMany::OfThisAddress);
    // Without a body, with one that is here already, and from somewhere else.
    let others = [begin("GET / HTTP/1.1\r\nHost: a", 0, here), begin(open, 5, here), begin("POST / HTTP/1.1\r\nContent-Length: 0", 0, here), begin(open, 0, Some("203.0.113.8".parse().unwrap()))];
    assert!(others.iter().all(Result::is_ok));
    drop(first);
    assert!(begin(open, 0, here).is_ok());
    // Read to its end, it gives its place back, although the app still works on the request.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let mut far = std::net::TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let mut wire = Wire::Plain(listener.accept().unwrap().0);
    let mut coming = begin(open, 1, here).unwrap();
    std::io::Write::write_all(&mut far, b"1234").unwrap();
    let (mut buf, mut read) = ([0u8; 3], 0);
    while read < 4 {
        assert_eq!(counts.held(here.unwrap()), 1);
        read += coming.read(&mut wire, &mut buf).unwrap();
    }
    assert_eq!(counts.held(here.unwrap()), 0);
}
