use crate::tools_harness::World;

/// `pg_dump shop | azdrive put - NAME` of a pg_dump that failed at once stored nothing over the good
/// dump of the day, and said it went well.
#[test]
fn an_empty_standard_input_takes_no_objects_place() {
    let mut w = World::new("put-empty");
    w.keygen("backups");
    let name = "backups/shop/2026-12-09.dump";
    assert_eq!(w.run(&["put", "-", name], b"a whole dump").code, 0);
    let empty = w.run(&["put", "-", name], b"");
    assert_eq!(empty.code, 10, "{}", empty.stderr);
    assert!(empty.stderr.contains("standard input is empty"), "{}", empty.stderr);
    assert_eq!(w.run(&["get", name, "-"], b"").stdout, b"a whole dump");
}
