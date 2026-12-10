use super::*;

#[test]
fn vault_times() {
    assert_eq!(seconds_of("1970-01-01T00:00:00Z"), Some(0));
    assert_eq!(seconds_of("2018-03-22T02:24:06.945319214Z"), Some(1_521_685_446));
    assert_eq!(seconds_of("2024-02-29T23:59:59Z"), Some(1_709_251_199));
    assert_eq!(seconds_of("soon"), None);
}
