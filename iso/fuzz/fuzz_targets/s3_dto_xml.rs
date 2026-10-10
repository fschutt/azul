#![no_main]
//! The XML request bodies the S3 front parses (s3s's deserializers for DeleteObjects' `Delete` and
//! CompleteMultipartUpload's list) never panic, and the handlers' batch rules hold for whatever they
//! yield.
use libfuzzer_sys::fuzz_target;
use s3s::xml::{Deserialize, Deserializer};

fuzz_target!(|data: &[u8]| {
    let mut d = Deserializer::new(data);
    if let Ok(delete) = s3s::dto::Delete::deserialize(&mut d) {
        let n = delete.objects.len();
        assert_eq!(azinit::s3d::s3::delete_batch_ok(n), n <= 1000);
    }
    let mut d = Deserializer::new(data);
    if let Ok(done) = s3s::dto::CompletedMultipartUpload::deserialize(&mut d) {
        let n = done.parts.map(|p| p.len()).unwrap_or(0);
        assert_eq!(azinit::s3d::s3::complete_list_ok(n), n > 0 && n <= 10_000);
    }
});
