#![no_main]
//! The claim seal and the drive pool's sealed slots (RCONTROL17 RC21): arbitrary text never opens
//! and never panics; what is sealed opens again.
use azlin_proto::claim;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Ok(s) = std::str::from_utf8(data) else {
        return;
    };
    let _ = claim::parse_key(s);
    let secret = [3u8; 32];
    let _ = claim::open(&secret, "ck_x", s);
    let key = [4u8; 32];
    let _ = claim::open_secret(&key, b"slot", s);
    let sealed = claim::seal_secret(&key, b"slot", data);
    assert_eq!(
        claim::open_secret(&key, b"slot", &sealed).ok().as_deref(),
        Some(data)
    );
    assert!(claim::open_secret(&key, b"other", &sealed).is_err());
});
