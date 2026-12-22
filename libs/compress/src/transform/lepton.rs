//! Lepton (lepton_jpeg 0.5.9): one JPEG image to its Lepton data and back, with the image's
//! own size as Lepton's hard limits, no global thread pool, and a panic inside Lepton turned
//! into an error.

use std::{
    io::Cursor,
    panic::{catch_unwind, AssertUnwindSafe},
};

use lepton_jpeg::{EnabledFeatures, LeptonThreadPool};
use zeroize::Zeroizing;

use super::{
    allowance::{lepton_steps, Allowance},
    lepton_header,
    scan::JpegSpan,
    wall::hold,
};
use crate::error::{damaged, Error};

/// A thread pool that starts one short-lived thread per task: no global state, nothing left
/// running once the image is done.
struct SpawnPool {
    threads: usize,
}

impl LeptonThreadPool for SpawnPool {
    fn max_parallelism(&self) -> usize {
        self.threads.max(1)
    }

    fn run(&self, f: Box<dyn FnOnce() + Send + 'static>) {
        // A thread behind the same wall as the one that asks for it (`super::wall`): Lepton
        // decodes on these, and an image that makes one panic must not end the program.
        azlin_contain::spawn(f);
    }
}

/// The memory Lepton holds for a picture: three channels of two bytes, once in parts and once put
/// together (measured: 306 MB for 26 million pixels), and the JPEG.
fn working_set(pixels: u64, jpeg_len: usize) -> u64 {
    pixels * 12 + jpeg_len as u64
}

fn file_size(len: usize) -> Result<u32, Error> {
    u32::try_from(len).map_err(|_| Error::Limit(String::from("a JPEG over 4 GiB")))
}

/// The Lepton data of `jpeg` (the bytes of `span`).
pub(crate) fn encode(jpeg: &[u8], span: &JpegSpan, threads: usize) -> Result<Vec<u8>, Error> {
    let mut features = EnabledFeatures::compat_lepton_vector_write();
    features.max_jpeg_width = u32::from(span.width);
    features.max_jpeg_height = u32::from(span.height);
    features.max_jpeg_file_size = file_size(jpeg.len())?;
    features.max_processor_threads = u32::try_from(threads.max(1)).unwrap_or(1);
    hold(working_set(span.pixels(), jpeg.len()))?;
    let pool = SpawnPool { threads };
    let mut out = Vec::with_capacity(jpeg.len());
    // Lepton returns errors for bad input; a panic would be its bug, and still only means
    // that this image stays as it is.
    let result = catch_unwind(AssertUnwindSafe(|| {
        lepton_jpeg::encode_lepton(
            &mut Cursor::new(jpeg),
            &mut Cursor::new(&mut out),
            &features,
            &pool,
        )
    }));
    match result {
        Ok(Ok(_)) => Ok(out),
        Ok(Err(e)) => Err(Error::Codec(format!("lepton encode: {e}"))),
        Err(_) => Err(Error::Codec(String::from("lepton encode panicked"))),
    }
}

/// The JPEG of `lepton`, which must be exactly `jpeg_len` bytes of a `width` x `height` image.
pub(crate) fn decode(
    lepton: &[u8],
    jpeg_len: usize,
    width: u16,
    height: u16,
    threads: usize,
    allowance: &mut Allowance,
) -> Result<Zeroizing<Vec<u8>>, Error> {
    let header = lepton_header::check(lepton, jpeg_len)?;
    let pixels = u64::from(width) * u64::from(height);
    let steps = lepton_steps(pixels, header.scans, header.segments, header.len);
    allowance.lepton(jpeg_len as u64, steps)?;
    hold(working_set(pixels, jpeg_len))?;
    let mut features = EnabledFeatures::compat_lepton_vector_read();
    features.max_jpeg_width = u32::from(width);
    features.max_jpeg_height = u32::from(height);
    features.max_jpeg_file_size = file_size(jpeg_len)?;
    features.max_processor_threads = u32::try_from(threads.max(1)).unwrap_or(1);
    let pool = SpawnPool { threads };
    let mut out = Zeroizing::new(Vec::with_capacity(jpeg_len));
    // With unwinding a panic of Lepton on a malformed record means "this record does not
    // decode"; the shipped profile is `panic = "abort"`, and there the wall around the whole
    // decode holds it (`super::wall`).
    let result = catch_unwind(AssertUnwindSafe(|| {
        lepton_jpeg::decode_lepton(&mut Cursor::new(lepton), &mut *out, &features, &pool)
    }));
    match result {
        Ok(Ok(_)) => {}
        Ok(Err(e)) => return Err(damaged(format!("a Lepton record does not decode: {e}"))),
        Err(_) => return Err(damaged("a Lepton record does not decode (Lepton panicked)")),
    }
    if out.len() != jpeg_len {
        return Err(damaged(
            "a Lepton record decodes to another length than it says",
        ));
    }
    Ok(out)
}
