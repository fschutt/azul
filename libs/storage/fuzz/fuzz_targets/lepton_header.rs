//! Lepton's decoder below its packed header. The header of a Lepton stream (the JPEG's own header, how the image is cut for
//! the threads, restart markers, what follows the image) is zlib data: a byte changed in it never reaches the parser. Here it
//! is unpacked in the input and packed again, so every field of it can be anything a member of a drive cares to write.
//!
//! Lepton decodes on threads that can outlive its answer, and one that panics then would be put down to the
//! next input. So this runs behind the wall of azlin-contain, which waits for all of them, and ends itself
//! when the wall had something to hold. (The wall holds it in a real program; a find here is still worth
//! refusing in `lepton_header.rs`, because every panic it holds costs memory.)
//!
//! Input: width u16, height u16, length of the unpacked header u32, that header, the fixed header (28 bytes), the rest.
#![no_main]

use std::io::Write;

use azlin_compress::{transform, Limits, TransformId};
use azlin_contain::{Fault, Parts};
use libfuzzer_sys::fuzz_target;

fn stream(data: &[u8]) -> Option<Vec<u8>> {
    let (size, rest) = data.split_first_chunk::<4>()?;
    let (len, rest) = rest.split_first_chunk::<4>()?;
    let (header, rest) = rest.split_at_checked(u32::from_le_bytes(*len) as usize)?;
    let (fixed, rest) = rest.split_first_chunk::<28>()?;
    let mut packed = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
    packed.write_all(header).ok()?;
    let packed = packed.finish().ok()?;
    let mut lepton = fixed[..24].to_vec();
    lepton.extend_from_slice(&u32::try_from(packed.len()).ok()?.to_le_bytes());
    lepton.extend_from_slice(&packed);
    lepton.extend_from_slice(rest);
    // One Lepton record and the end: tag, length of the JPEG (the fixed header names it), size, length, data.
    let mut out = vec![0x01];
    out.extend_from_slice(&fixed[20..24]);
    out.extend_from_slice(size);
    out.extend_from_slice(&u32::try_from(lepton.len()).ok()?.to_le_bytes());
    out.extend_from_slice(&lepton);
    out.push(0xFF);
    Some(out)
}

fuzz_target!(|data: &[u8]| {
    let Some(stream) = stream(data) else {
        return;
    };
    let limits = Limits {
        max_decoded_len: 1 << 22,
        max_jpeg_pixels: 4_000_000,
        ..Limits::default()
    };
    let decoded = azlin_contain::run(
        move |_: &Parts<()>| {
            let mut out = Vec::new();
            transform::inverse(TransformId::Jpeg, &mut &stream[..], &mut out, &limits, 2).is_ok()
        },
        |()| true,
    );
    if let Err(Fault::Panicked(place)) = decoded {
        eprintln!("Lepton panicked at {place}");
        std::process::abort();
    }
});
