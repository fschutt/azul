#![no_main]
//! The S3 XML readers (ListObjectsV2, error bodies, the tag helpers) on arbitrary text.
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Ok(s) = std::str::from_utf8(data) else { return };
    let _ = azlin_proto::s3req::parse_list_v2(s);
    let _ = azlin_proto::s3req::parse_error(s);
    let _ = azlin_proto::s3req::xml_text(s, "Key");
    let _ = azlin_proto::s3req::xml_all(s, "Contents");
    let un = azlin_proto::s3req::xml_unescape(s);
    let esc = azlin_proto::s3req::xml_escape(&un);
    assert_eq!(azlin_proto::s3req::xml_unescape(&esc), un);
});
