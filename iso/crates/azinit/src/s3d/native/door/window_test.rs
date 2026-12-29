use azlin_proto::units::Throughput;

use super::*;

fn budget() -> Arc<Budget> {
    Budget::new(Window {
        small: ByteSize::kib(64),
        large_from: ByteSize::mib(2),
        large_to: ByteSize::mib(64),
        speed: Throughput::mbit_per_sec(2500),
        all: ByteSize::mib(100),
    })
}

/// The window is what fits on the way at full speed, within its two ends.
#[test]
fn a_long_way_gets_a_large_window() {
    let taken = |millis| {
        budget()
            .take(Duration::from_millis(millis))
            .get()
            .div_ceil(1 << 20)
    };
    assert_eq!([0, 5, 30, 1000].map(taken), [2, 2, 9, 64]);
}

/// However many clients ask for a large window, the node gives no more than it has put aside, and it has
/// all of it back afterwards.
#[test]
fn all_large_windows_together_have_an_end() {
    let budget = budget();
    let far = Duration::from_secs(1);
    let gets: Vec<ByteSize> = (0..4).map(|_| budget.take(far)).collect();
    let mib = |n| ByteSize::mib(n);
    assert_eq!(gets, [mib(64), mib(36), mib(0), mib(0)]);
    assert_eq!(budget.free(), ByteSize::ZERO);
    gets.into_iter().for_each(|one| budget.give(one));
    assert_eq!(budget.free(), mib(100));
}
