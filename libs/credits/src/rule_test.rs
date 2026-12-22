use super::*;

#[test]
fn the_days_are_the_ones_of_an_unpaid_drive() {
    assert_eq!((STORAGE_RULE.days.grace, STORAGE_RULE.days.read_only), (14, 90));
    assert_eq!(STORAGE_RULE.archive_after(), 104);
    assert_eq!(i64::from(STORAGE_RULE.archive_after()) * 86_400, azlin_contract::LOCK_AFTER_SECS);
}

#[test]
fn the_days_left_end_at_zero() {
    assert_eq!(STORAGE_RULE.days_left(0), 104);
    assert_eq!(STORAGE_RULE.days_left(100), 4);
    assert_eq!(STORAGE_RULE.days_left(500), 0);
}
