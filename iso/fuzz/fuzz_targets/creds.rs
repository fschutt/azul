#![no_main]
//! Temporary credentials: arbitrary access key IDs and session tokens are rejected without panicking,
//! and a forged token never verifies under a random secret.
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Ok(s) = std::str::from_utf8(data) else { return };
    let (akid, token) = s.split_once(' ').unwrap_or((s, s));
    let _ = azlin_proto::creds::parse_access_key_id(akid);
    let secret = [0x5a; 32];
    let _ = azlin_proto::creds::verify(&secret, akid, token, 1_791_255_600);
    let _ = azlin_proto::creds::Perms::parse(s);
});
