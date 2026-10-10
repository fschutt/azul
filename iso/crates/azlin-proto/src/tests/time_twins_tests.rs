//! The time helpers that were written twice (REVIEW-AZCTL-2026-10 D3, D4): azlin-proto's answer
//! what the copies answered.

use crate::time;

#[test]
fn the_start_of_a_day_is_what_compaction_computed() {
    // azinit/src/s3d/compaction.rs: t - t.rem_euclid(DAY), DAY = 86 400
    for t in [
        0i64,
        1,
        86_399,
        86_400,
        1_791_255_600,
        -1,
        -86_400,
        -86_401,
        i64::MAX - 7,
        i64::MIN + 86_400,
    ] {
        assert_eq!(time::day_start(t), t - t.rem_euclid(86_400), "{t}");
    }
}

#[cfg(not(target_family = "wasm"))]
#[test]
fn unix_now_is_the_clock_the_copies_read() {
    // azinit/src/util/mod.rs (without the dev offset), azinit/src/init/sys.rs, azlin-client
    let by_hand = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let now = time::unix_now();
    assert!((now - by_hand).abs() <= 1, "{now} vs {by_hand}");
    assert!(now > 1_759_000_000, "a clock after the code was written");
}
