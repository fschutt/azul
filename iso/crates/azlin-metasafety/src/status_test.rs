use azlin_regbase::LogIndex;

use super::*;
use crate::entry::EntryHash;

#[test]
fn the_status_line_and_the_page() {
    let secret = b"PRIVATE name of a customer";
    let entry = EntryHash::of(secret);
    let line = StuckLine(Stuck {
        index: LogIndex::new(50),
        entry,
    })
    .to_string();
    assert_eq!(
        line,
        format!(
            "entry 50 ({}) stopped this server 3 times and is not tried again; `azctl meta skip 50` looks whether it can be passed over",
            &entry.to_string()[..8]
        )
    );
    assert!(!line.contains("PRIVATE"));
    assert!(STUCK_REASON
        .bytes()
        .all(|b| b.is_ascii_lowercase() || b == b'-'));
}
