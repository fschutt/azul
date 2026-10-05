#![no_main]
//! The SigV4 helpers: URI encoding round-trips, canonical query strings and the signer never panic.
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Ok(s) = std::str::from_utf8(data) else { return };
    let enc = azlin_proto::sigv4::uri_encode(s, true);
    assert_eq!(azlin_proto::sigv4::uri_decode(&enc).as_deref(), Some(s));
    let _ = azlin_proto::sigv4::uri_decode(s);
    let params: Vec<(String, String)> = s
        .split('&')
        .map(|kv| {
            let (k, v) = kv.split_once('=').unwrap_or((kv, ""));
            (k.to_string(), v.to_string())
        })
        .collect();
    let _ = azlin_proto::sigv4::canonical_query(&params);
    let _ = azlin_proto::sigv4::signing_key(s, "20261005", "auto", "s3");
});
