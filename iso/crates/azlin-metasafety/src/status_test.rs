use azlin_regbase::LogIndex;

use super::*;
use crate::crashloop::Stuck;
use crate::entry::EntryHash;
use crate::skip::{NotASkip, SkipError};

#[test]
fn the_status_line_and_the_page() {
    let secret = b"PRIVATE name of a customer";
    let entry = EntryHash::of(secret);
    let at = Stuck {
        index: LogIndex::new(50),
        entry,
    };
    let line = StuckLine(LeftAlone::Stops(at)).to_string();
    assert_eq!(
        line,
        format!(
            "entry 50 ({}) stopped this server 3 times and is not tried again; `azctl meta skip 50` looks whether it can be passed over",
            &entry.to_string()[..8]
        )
    );
    assert!(!line.contains("PRIVATE"));

    let why = SkipError::from(NotASkip);
    let line = StuckLine(LeftAlone::SkipDoesNotHold { at, why }).to_string();
    assert_eq!(
        line,
        format!(
            "entry 50 ({}) was to be passed over, and the word for it does not count any more: this is no skip of an entry; `azctl meta skip 50` signs it again",
            &entry.to_string()[..8]
        )
    );
    assert!(STUCK_REASON
        .bytes()
        .all(|b| b.is_ascii_lowercase() || b == b'-'));
}
