use super::*;

#[test]
fn a_statement_ends_or_adds_to_what_was_written_before() {
    for text in ["COMMIT", "commit work", "START TRANSACTION READ ONLY", "/* a */ begin;", "ANALYZE TABLE t", "OPTIMIZE TABLE t", "CHECK TABLE t", "SET autocommit = 1"] {
        assert_eq!(before(text), Before::Ends, "{text}");
    }
    for text in ["UPDATE t SET a = 1", "ANALYZE DELETE FROM t", "BEGIN NOT ATOMIC UPDATE t SET a = 1; END", "DROP TABLE t", ""] {
        assert_eq!(before(text), Before::Grows, "{text}");
    }
    for text in ["SELECT a FROM t FOR UPDATE", "ROLLBACK", "SET NAMES utf8mb4"] {
        assert_eq!(before(text), Before::Stays, "{text}");
    }
    assert_eq!((end_of(Duration::from_secs(1)), end_of(Duration::from_secs(60))), ("COMMIT", ""));
}
