#![no_main]
//! AzDrive's compression: the record stream of a transform (literal, Lepton, deflate and PNG IDAT
//! records, nested) decodes to an error or to bytes, never a panic, a hang or more than the cap.
//! Reaches the records directly, without the container's framing around them.
use azlin_compress::{transform, Limits, TransformId};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Some((&which, records)) = data.split_first() else {
        return;
    };
    let id = if which & 1 == 0 { TransformId::Jpeg } else { TransformId::Containers };
    let limits = Limits {
        max_decoded_len: 16 << 20,
        max_jpeg_pixels: 4_000_000,
        ..Limits::default()
    };
    let mut out = Vec::new();
    if let Ok(written) = transform::inverse(id, &mut &records[..], &mut out, &limits, 1) {
        assert_eq!(written, out.len() as u64);
        assert!(written <= limits.max_decoded_len);
    }
});
