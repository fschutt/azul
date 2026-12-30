//! The rules of this crate read no clock, no file, no network and no random source, and do not depend on the order of a hash table.

use azlin_proto::pins::gate::kit::{Debt, Gate};
use azlin_proto::pins::gate::{Needle, Root};

const ROOT: Root = Root {
    dir: "iso/crates/azlin-metasafety/src",
    min_files: 10,
};

#[test]
fn no_clock_no_io() {
    let word = |needle: &'static str, bad: &'static [&'static str]| {
        Needle::text(needle, bad, &["let quiet = 1;"])
    };
    Gate {
        name: "azlin-metasafety: no clock, no file, no network, no random source, no hash order",
        roots: &[ROOT],
        needles: vec![
            word("std::time", &["use std::time::Instant;"]),
            word("std::fs", &["use std::fs;"]),
            word("std::net", &["use std::net::IpAddr;"]),
            word("std::env", &["let v = std::env::var(\"X\");"]),
            word("HashMap", &["let m = HashMap::new();"]),
            word("HashSet", &["let s = HashSet::new();"]),
            word("getrandom", &["getrandom::fill(&mut b);"]),
            word("tokio", &["use tokio::fs;"]),
        ],
        allows: &[],
        debt: Debt::None,
    }
    .run();
}
