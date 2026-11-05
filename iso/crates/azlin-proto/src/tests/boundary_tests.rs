//! The gates of the node's boundary code (ARCH28 RF27, RF30 4d / AR3-7), which read the source as
//! `pins::gate` reads it: comments and test items blanked by the lexer, each rule a needle with its
//! own planted and clean case, today's violations allowances with a count that only goes down.
//!
//! - AR3-7 `ar3_7_no_warn_once_flag`: the heartbeat's secondary statements are a table with a
//!   per-spell count (`SignalHealth`), not seven loop-local flags that say a failure once per
//!   process lifetime.

use crate::pins::gate::{self, Needle, Root};

/// The node's crate: the code the boundary lives in.
const AZINIT: [Root; 1] = [Root {
    dir: "iso/crates/azinit/src",
    min_files: 100,
}];

/// The heartbeat and the admin port.
const STATUS: &str = "iso/crates/azinit/src/s3d/status.rs";

/// AR3-7: `x_warned = true` in status.rs is a failure told once per process and then forgotten (the
/// watcher saw no condition and nobody a cause). A failing signal is counted per spell and told at
/// its third beat in a row (`SignalHealth` in status.rs): no flag of that shape comes back.
#[test]
fn ar3_7_no_warn_once_flag() {
    let needles = vec![Needle::text(
        "_warned = true",
        &[
            "token_column_warned = true;",
            "    pg_column_warned = true; // once",
        ],
        &[
            "let told = true;",
            "spell.told = true;",
            "warned_count = 3;",
            "let unwarned = false;",
        ],
    )];
    gate::self_test(&needles);
    let files = gate::files(&AZINIT);
    let Some(status) = files.iter().find(|f| f.rel == STATUS) else {
        panic!("{STATUS} is compiled, so the gate reads it");
    };
    let found = gate::hits(std::slice::from_ref(status), &needles);
    assert!(
        found.is_empty(),
        "a once-per-process flag in the heartbeat (a failing signal is a spell of SignalHealth): {found:#?}"
    );
}
