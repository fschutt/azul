#![no_main]
//! Signed rows (RCONTROL17 RC21): a node judges any snapshot (a control cache or a poll, as JSON)
//! without panicking; no made-up MAC or signature verifies.
use azlin_proto::control::ControlSnapshot;
use azlin_proto::master::{evaluate, GenerationRow, MasterKey, Pin};
use azlin_proto::rowsig::{self, Policy, Sticky};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let m = MasterKey::new(0, [1; 32]);
    if let Ok(s) = std::str::from_utf8(data) {
        let _ = rowsig::mac_ok(&[m.clone()], b"a row", Some(s));
        assert!(!rowsig::signed_by_any(&[m.clone()], data, Some(s)));
    }
    let Ok(snap) = serde_json::from_slice::<ControlSnapshot>(data) else {
        return;
    };
    let anchor = Pin {
        gen: 0,
        pubkey: m.public_b64(),
        activated_at: 0,
    };
    let trust = evaluate(&[anchor], &[], &[GenerationRow::root(&m, 0)]);
    let any = |_: &str| false;
    let policy = Policy {
        now: 1_791_590_400,
        overlap: 47_000,
        unsigned_bucket: &any,
    };
    let _ = rowsig::verify_snapshot(snap.clone(), &trust, &Sticky::default(), &policy);
    let legacy = evaluate(&[], &[], &[]);
    let _ = rowsig::verify_snapshot(snap, &legacy, &Sticky::default(), &policy);
});
