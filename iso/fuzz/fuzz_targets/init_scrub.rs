#![no_main]
//! The log scrubber every line of a node passes before it is stored or shipped: no input panics,
//! and no IPv4 address outside the special ranges survives it. `scrub.rs` is std only and
//! included as it is.
use libfuzzer_sys::fuzz_target;

#[path = "../../crates/azlin-proto/src/scrub.rs"]
#[allow(dead_code)]
mod scrub;

fuzz_target!(|data: &[u8]| {
    let Ok(s) = std::str::from_utf8(data) else {
        return;
    };
    let tag = |b: &[u8]| format!("{:06x}", b.len());
    let _ = scrub::scrub(s, &|_| false, &tag);
    let _ = scrub::scrub(s, &|_| true, &tag);
    // a public address planted between spaces never survives
    let planted = format!("{s} 84.23.4.5 {s}");
    let out = scrub::scrub(&planted, &|_| false, &tag);
    assert!(!out.contains(" 84.23.4.5 "), "{out:?}");
});
