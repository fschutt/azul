use super::*;

#[test]
fn a_call_and_its_raw_body_arrive_as_they_were_sent() {
    let (input, identity, headers) = (json!({ "cart_id": 7 }), json!({ "sub": "u7" }), json!({ "stripe-signature": "t=1" }));
    let raw = [0u8, 255, 10, 13];
    let call = Call { site: "shop.test", version: 3, name: "pay.hook", input: &input, identity: &identity, hook: Some((&headers, &raw)), until: Instant::now() + Duration::from_secs(5) };
    let asked = Asked::read(&write_call(&call)).unwrap();
    assert_eq!((asked.site.as_str(), asked.version, asked.name.as_str(), &asked.input, &asked.identity), ("shop.test", 3, "pay.hook", &input, &identity));
    let got = asked.call();
    assert_eq!(got.hook, Some((&headers, &raw[..])));
    let left = got.until.saturating_duration_since(Instant::now());
    assert!(left > Duration::from_secs(4) && left <= Duration::from_secs(5), "{left:?}");
}

#[test]
fn every_result_comes_back() {
    let done = Done { answer: json!({ "a": 1.5 }), body: vec![0, 1], cold: true, waited_ms: 3, ran_ms: 4 };
    let failures = [Failure::Gone, Failure::Busy { retry_after_s: 7 }, Failure::Timeout, Failure::Memory, Failure::TooLarge, Failure::No("no".to_string()), Failure::Secret, Failure::Failed("why".to_string())];
    for result in std::iter::once(Ok(done)).chain(failures.into_iter().map(Err)) {
        assert_eq!(read_result(&write_result(&result)).unwrap(), result);
    }
}

#[test]
fn what_is_no_call_is_refused_with_a_sentence() {
    for bytes in [&b""[..], b"\0\0\0", b"\0\0\0\x09{}", b"\0\0\0\x02{}", b"\0\0\0\x03abc", b"\xff\xff\xff\xff{}"] {
        assert!(Asked::read(bytes).is_err(), "{bytes:?}");
    }
}
