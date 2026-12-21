//! Tests of the report's own rules. The comparison of a whole repository is in
//! [`crate::migrate_run`]'s tests.

use super::*;

#[test]
fn a_copy_may_hold_more_than_the_source_and_never_less() {
    let tally = |source, copy, equal| Tally { source, copy, equal };
    assert!(tally(3, 4, 3).complete());
    assert!(!tally(3, 3, 2).complete());
    let mut report = Report {
        format: REPORT_FORMAT,
        source: String::from("x"),
        depth: Depth::Full,
        made_at_ms: 1,
        copied_at_ms: None,
        issues: tally(3, 4, 3),
        changes: Tally::default(),
        texts: Tally::default(),
        releases: Tally::default(),
        files: tally(2, 1, 1),
        file_bytes: 0,
        links: Vec::new(),
        findings: Vec::new(),
        more_findings: 0,
        source_digest: String::new(),
        copy_digest: String::new(),
    };
    assert!(report.proves_the_copy());
    let back: Report = serde_json::from_slice(&report.to_json().expect("json")).expect("read back");
    assert_eq!(back, report);
    report.files.equal = 0;
    assert!(!report.proves_the_copy(), "a file that does not read back");
    report.files.equal = 1;
    report.texts = tally(2, 2, 1);
    assert!(!report.proves_the_copy(), "a comment that differs");
}
