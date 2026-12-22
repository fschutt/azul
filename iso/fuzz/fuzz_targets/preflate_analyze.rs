#![no_main]
//! azlin-preflate's analysis of untrusted deflate data (a user's PDF, ZIP, PNG or gzip file holds
//! whatever its maker wrote): an error or a plain text with corrections that rebuild exactly the
//! bytes it consumed, never a panic.
use azlin_preflate::{preflate_whole_deflate_stream, recreate_whole_deflate_stream, PreflateConfig};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let config = PreflateConfig {
        plain_text_limit: 16 << 20,
        ..PreflateConfig::default()
    };
    if let Ok((chunk, plain)) = preflate_whole_deflate_stream(data, &config) {
        assert!(chunk.compressed_size <= data.len());
        let rebuilt = recreate_whole_deflate_stream(plain.text(), &chunk.corrections, chunk.compressed_size)
            .expect("what the analysis accepted rebuilds");
        assert_eq!(rebuilt, data[..chunk.compressed_size]);
    }
});
