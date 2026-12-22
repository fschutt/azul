#![no_main]
//! Token-master generations (RCONTROL17 RC21): any master list, anchor and generation rows parse
//! or fail without panicking, and trust over arbitrary rows (with remembered ones) is total.
use azlin_proto::master::{
    evaluate, evaluate_with, merge_remembered, GenerationRow, MasterKey, Pin,
};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if let Ok(s) = std::str::from_utf8(data) {
        if let Ok(keys) = MasterKey::parse_list(s) {
            assert!(!keys.is_empty());
            assert_eq!(
                MasterKey::parse_list(&MasterKey::list_string(&keys)).ok(),
                Some(keys)
            );
        }
        let _ = Pin::parse_anchor(s);
    }
    let Ok(rows) = serde_json::from_slice::<Vec<GenerationRow>>(data) else {
        return;
    };
    let m = MasterKey::new(0, [2; 32]);
    let anchor = Pin {
        gen: 0,
        pubkey: m.public_b64(),
        activated_at: 0,
    };
    let t = evaluate(&[anchor.clone()], &[], &rows);
    let kept = t.rows_to_remember(&rows);
    let again = evaluate(&[anchor], &[], &merge_remembered(&kept, &rows));
    assert_eq!(
        again.trusted, t.trusted,
        "remembering what was trusted changes nothing"
    );
    let _ = evaluate_with(&[], &[], &rows, false);
    for g in [0u32, 1, u32::MAX] {
        let _ = t.accepts(g, i64::MAX, i64::MAX);
        let _ = t.retires_at(g, i64::MIN);
    }
});
