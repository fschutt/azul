#![no_main]
//! `SHA256SUMS` and signatures: parsing is total and formatting round-trips; garbage never verifies.
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Ok(s) = std::str::from_utf8(data) else { return };
    let entries = azlin_proto::release::parse_sums(s);
    let text = azlin_proto::release::format_sums(&entries);
    assert_eq!(azlin_proto::release::parse_sums(&text), entries);
    let _ = azlin_proto::release::diff_sums(&entries, &entries);
    assert!(azlin_proto::release::verify_sums(&[], data, s).is_err());
    let _ = azlin_proto::release::key_id(s);
});
