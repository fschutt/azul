use super::*;

#[test]
fn a_fixed_clock_is_fixed_and_the_local_one_agrees_with_itself() {
    assert_eq!(Clock::Fixed(3_600).offset(5), 3_600);
    let many = Clock::Local.offsets();
    // a summer and a winter day, asked in any order
    for ts in [1_784_000_000_000, 1_800_009_600_000, 1_800_009_600_001, 1_784_000_000_000] {
        assert_eq!(many(ts), Clock::Local.offset(ts));
    }
    assert_eq!(Clock::Local.offset(u64::MAX), 0, "a time that is none has no offset");
}
