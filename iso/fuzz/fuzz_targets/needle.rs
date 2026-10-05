#![no_main]
//! The needle header: decoding arbitrary bytes never panics, and a decoded header re-encodes to the
//! same bytes.
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if let Some(h) = azlin_proto::needle::NeedleHeader::decode(data) {
        assert_eq!(&h.encode()[..], &data[..azlin_proto::needle::HEADER_LEN]);
        let _ = azlin_proto::needle::needle_size(h.len);
    }
    let _ = azlin_proto::needle::crc32c(data);
});
