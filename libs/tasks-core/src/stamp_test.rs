use super::*;

const A: DeviceTag = DeviceTag(1);
const B: DeviceTag = DeviceTag(2);

#[test]
fn whoever_has_seen_a_change_comes_after_it_whatever_his_clock_says() {
    let (mut fast, mut slow) = (Clock::new(A), Clock::new(B));
    let seen = fast.tick(9_000);
    slow.saw(seen);
    let next = slow.tick(10);
    assert!(next > seen, "{next} after {seen}");
    assert!(slow.tick(10) > next);
    assert_eq!(slow.tick(20_000), Stamp { ms: 20_000, count: 0, device: B });
}

#[test]
fn the_counter_goes_over_into_the_next_millisecond() {
    let mut clock = Clock::new(A);
    let full = Stamp { ms: 5, count: u32::MAX, device: B };
    clock.saw(full);
    assert_eq!(clock.tick(0), Stamp { ms: 6, count: 0, device: A });
}

#[test]
fn a_stamp_is_a_short_text() {
    let stamp = Stamp { ms: 1_766_534_400_123, count: 2, device: A };
    assert_eq!(String::from(stamp), "1766534400123.2.0000000000000001");
    assert_eq!(Stamp::try_from(String::from(stamp)), Ok(stamp));
    let late = format!("{}.0.0000000000000001", MAX_MS + 1);
    for bad in ["", "1.2", "1.2.3", "1.2.0000000000000001.4", "-1.2.0000000000000001", late.as_str()] {
        assert_eq!(Stamp::try_from(bad.to_owned()), Err(BadId), "{bad}");
    }
}
