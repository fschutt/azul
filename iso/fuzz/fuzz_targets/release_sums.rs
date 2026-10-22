#![no_main]
//! `SHA256SUMS`, image manifests and their signatures: parsing is total and formatting round-trips;
//! garbage never verifies.
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Ok(s) = std::str::from_utf8(data) else { return };
    let entries = azlin_proto::release::parse_sums(s);
    let text = azlin_proto::release::format_sums(&entries);
    assert_eq!(azlin_proto::release::parse_sums(&text), entries);
    assert!(azlin_proto::image::verify_image(&[], data, s).is_err());
    if let Ok(m) = azlin_proto::image::ImageManifest::parse(data) {
        // a manifest that reads writes back to bytes that read the same
        assert_eq!(azlin_proto::image::ImageManifest::parse(&m.to_bytes()).ok(), Some(m));
    }
    let _ = azlin_proto::release::key_id(s);
});
