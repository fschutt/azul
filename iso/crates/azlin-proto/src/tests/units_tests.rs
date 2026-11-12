//! ARCH27 RF8 (class K8): the unit types name their unit, never wrap, and convert only through
//! named functions.

use super::*;

/// K8 PATTERN (TB vs TiB): a size says which thousand it counts in; 5 GiB and 5 GB are two
/// sizes, and each prints in its own unit.
#[test]
fn k8_a_size_names_whether_it_counts_in_1000_or_1024() {
    assert_eq!(ByteSize::gib(5).get(), 5 * 1024 * 1024 * 1024);
    assert_eq!(ByteSize::gb(5).get(), 5_000_000_000);
    assert_ne!(ByteSize::gib(5), ByteSize::gb(5));
    assert_eq!(ByteSize::tib(5).get(), crate::raft::MAX_OBJECT_SIZE.get());
    assert_eq!(ByteSize::gib(5).get(), crate::raft::MAX_PUT_SIZE.get());
    assert_eq!(ByteSize::gib(5).iec(), "5.0 GiB");
    assert_eq!(ByteSize::gib(5).si(), "5.3 GB");
    assert_eq!(ByteSize::gb(5).si(), "5.0 GB");
    assert_eq!(ByteSize::new(512).iec(), "512 B");
    assert_eq!(
        ByteSize::mib(3).saturating_add(ByteSize::kib(512)).iec(),
        "3.5 MiB"
    );
    assert_eq!(ByteSize::MAX.iec(), "15.9 EiB");
}

/// No silent wrap: a constructor or a sum past `u64` stays at its top, a checked one says none.
#[test]
fn k8_size_arithmetic_saturates_or_is_checked() {
    assert_eq!(ByteSize::tib(u64::MAX), ByteSize::MAX);
    assert_eq!(
        ByteSize::MAX.saturating_add(ByteSize::new(1)),
        ByteSize::MAX
    );
    assert_eq!(ByteSize::MAX.checked_add(ByteSize::new(1)), None);
    assert_eq!(
        ByteSize::new(1).saturating_sub(ByteSize::new(2)),
        ByteSize::ZERO
    );
    assert_eq!(ByteSize::new(1).checked_sub(ByteSize::new(2)), None);
    let total: ByteSize = [ByteSize::MAX, ByteSize::new(7)].into_iter().sum();
    assert_eq!(total, ByteSize::MAX);
    assert_eq!(ByteSize::from_i64(-1), None);
    assert_eq!(ByteSize::MAX.to_i64(), i64::MAX);
    assert_eq!(ByteSize::new(10).pieces(ByteSize::new(4)), 3);
    assert_eq!(
        ByteSize::new(10).pieces(ByteSize::ZERO),
        10,
        "a 0-byte piece counts as 1"
    );
    assert_eq!(
        ByteSize::new(10).round_up_to(ByteSize::new(4)),
        ByteSize::new(12)
    );
    assert_eq!(ByteSize::MAX.round_up_to(ByteSize::mib(1)), ByteSize::MAX);
}

/// K8 PATTERN (`parse_size` through f64, `C/ctl/control.rs`): a size is read exactly, and
/// what is not a size is refused instead of becoming one (`NaN` was 0, `inf` was i64::MAX).
#[test]
fn k8_a_written_size_is_read_exactly_and_nonsense_is_refused() {
    let ok = |t: &str| ByteSize::parse(t).unwrap_or_else(|e| panic!("{t}: {e}"));
    assert_eq!(ok("1.5 GiB"), ByteSize::new(1_610_612_736));
    assert_eq!(ok("5 GB"), ByteSize::gb(5));
    assert_eq!(ok("5gb"), ByteSize::gb(5));
    assert_eq!(ok("5 TiB"), ByteSize::tib(5));
    assert_eq!(ok("512"), ByteSize::new(512));
    assert_eq!(ok("0.5 KiB"), ByteSize::new(512));
    assert_eq!(ok(".5 kb"), ByteSize::new(500));
    assert_eq!(
        ok("0.1 B"),
        ByteSize::ZERO,
        "a fraction of a byte is dropped"
    );
    // 9007199254740993 is not a float: f64 read it as ...992
    assert_eq!(ok("9007199254740993"), ByteSize::new(9_007_199_254_740_993));
    assert_eq!(ok("18446744073709551615 B"), ByteSize::MAX);
    for bad in [
        "",
        "GB",
        ".",
        "inf",
        "NaN",
        "1e3",
        "-5 GB",
        "+5",
        "5 G",
        "5 EiB",
        "1.2.3 MB",
        "18446744073709551616",
        "16384 PiB",
        "5 GB extra",
    ] {
        assert!(ByteSize::parse(bad).is_err(), "{bad:?} was read as a size");
    }
}

/// K8-4: a part plan keeps to S3's 10,000 parts by picking a larger part for a larger object,
/// its parts cover the object exactly, and a part never passes 5 GiB.
#[test]
fn k8_4_a_part_plan_never_passes_max_parts() {
    let preferred = ByteSize::mib(64);
    // 64 MiB parts end at 625 GiB: the old loop needed 10,001 parts for one byte more
    for size in [
        ByteSize::ZERO,
        ByteSize::new(1),
        ByteSize::mib(64),
        ByteSize::gib(625),
        ByteSize::gib(625).saturating_add(ByteSize::new(1)),
        ByteSize::tib(1),
        ByteSize::tib(5),
    ] {
        let plan = PartPlan::s3(size, preferred).unwrap_or_else(|| panic!("{size:?}"));
        assert!(
            plan.parts >= 1 && plan.parts <= crate::raft::MAX_PARTS,
            "{plan:?}"
        );
        assert!(
            plan.part.get() <= crate::raft::MAX_PUT_SIZE.get(),
            "{plan:?}"
        );
        assert!(plan.part >= preferred, "{plan:?}");
        let mut next = ByteSize::ZERO;
        for i in 0..plan.parts {
            let (start, len) = plan.range(i).unwrap_or_else(|| panic!("part {i}"));
            assert_eq!(start, next, "{plan:?} part {i}");
            assert!(len <= plan.part);
            if i + 1 < plan.parts {
                assert_eq!(len, plan.part, "only the last part is short");
            }
            next = start.saturating_add(len);
        }
        assert_eq!(next, size, "{plan:?}");
        assert_eq!(plan.range(plan.parts), None);
    }
    assert_eq!(
        PartPlan::s3(ByteSize::gib(625), preferred).map(|p| p.part),
        Some(preferred),
        "an object that fits keeps the preferred part size"
    );
    assert!(
        PartPlan::s3(ByteSize::gib(626), preferred).is_some_and(|p| p.part > preferred),
        "a larger one gets larger parts"
    );
    assert_eq!(
        PartPlan::s3(ByteSize::tib(5).saturating_add(ByteSize::new(1)), preferred),
        None
    );
    assert_eq!(
        PartPlan::for_size(
            ByteSize::gb(100),
            ByteSize::gb(1),
            ByteSize::new(1),
            ByteSize::gb(1),
            10
        ),
        None,
        "past max_parts x max_part there is no plan"
    );
}

/// K8-3, K8-15: a transfer's time limit grows with its size at the slowest rate allowed; one
/// fixed number of seconds (or the rate of one fast link) is not a limit for every size.
#[test]
fn k8_3_a_deadline_is_counted_from_the_size_and_the_slowest_rate() {
    // 100 Mbit/s shared by 8 restores at once: 1.56 MB/s each
    let link = Throughput::mbit_per_sec(100).shared_by(8);
    assert_eq!(link.get(), 1_562_500);
    let size = ByteSize::mb(200);
    let takes = link.time_for(size);
    assert_eq!(takes, Secs::new(128));
    // the old download limit: size / 5 MB/s + 60 s = 100 s, under what the link takes
    let old = deadline_for(size, Throughput::mb_per_sec(5), Secs::new(60));
    assert!(old < takes, "{old:?} {takes:?}: the K8-3 cut-off");
    let new = deadline_for(size, Throughput::kib_per_sec(64), Secs::new(60));
    assert!(new > takes, "{new:?}");
    assert_eq!(
        deadline_for(
            ByteSize::MAX,
            Throughput::bytes_per_sec(0),
            Secs::new(u64::MAX)
        ),
        Secs::new(u64::MAX),
        "saturates, never wraps or divides by zero"
    );
}

/// K8-6 / K8 PATTERN (`days * 86_400` on operator input): a day count is checked once, and its
/// seconds cannot wrap.
#[test]
fn k8_days_from_operator_input_are_checked_and_never_wrap() {
    assert_eq!(
        Days::from_i64(14).map(Days::secs),
        Some(Secs::new(14 * 86_400))
    );
    assert_eq!(Days::from_i64(-1), None);
    assert_eq!(Days::from_i64(i64::MAX), None);
    assert_eq!(Days::from_i64(i64::from(u32::MAX)), None, "over 100 years");
    assert_eq!(Days::MAX.secs().get(), 36_525 * 86_400);
    assert_eq!(
        Days::new(u32::MAX).secs().get(),
        u64::from(u32::MAX) * 86_400
    );
    assert_eq!(Secs::mins(u64::MAX), Secs::new(u64::MAX));
    assert_eq!(Secs::new(u64::MAX).to_i64(), i64::MAX);
    assert_eq!(Secs::from_i64(-5), None);
    assert_eq!(Millis::new(1_999).whole_secs(), Secs::new(1));
    assert_eq!(Secs::new(2).to_millis(), Millis::new(2_000));
    assert_eq!(
        Millis::from_duration(std::time::Duration::from_secs(u64::MAX)),
        Millis::new(u64::MAX)
    );
}

/// K8-5, K8-9: a time knows its clock; a span between two times of one clock is none when the
/// "earlier" one is later, never a negative number read as fresh.
#[test]
fn k8_5_a_span_between_two_times_is_none_when_the_earlier_one_is_later() {
    let a = UnixSecs::<DbClock>::new(1_000);
    let b = a.plus(Secs::new(600));
    assert_eq!(b.since(a), Some(Secs::new(600)));
    assert_eq!(a.since(b), None, "a stamp from the future is not 0 s old");
    assert_eq!(a.distance(b), Secs::new(600));
    assert_eq!(b.distance(a), Secs::new(600));
    assert_eq!(
        UnixSecs::<DbClock>::new(i64::MAX).plus(Secs::new(1)).get(),
        i64::MAX
    );
    assert_eq!(
        UnixSecs::<DbClock>::new(i64::MIN).minus(Secs::new(1)).get(),
        i64::MIN
    );
    assert_eq!(
        UnixSecs::<DbClock>::new(i64::MAX).since(UnixSecs::new(i64::MIN)),
        None,
        "overflow is none"
    );
    #[expect(
        clippy::disallowed_methods,
        reason = "X-ARCH30-1: the test of the conversion itself"
    )]
    let n: UnixSecs<NodeClock> = UnixSecs::<AnyClock>::new(5).on();
    assert_eq!(n.get(), 5);
}

/// The types are their numbers on every wire: JSON, TOML and the Raft log's postcard bytes stay
/// as they were when a `u64`/`i64` field becomes one of them.
#[test]
fn k8_the_unit_types_encode_as_their_numbers() {
    assert_eq!(
        serde_json::to_string(&ByteSize::gib(1)).ok().as_deref(),
        Some("1073741824")
    );
    assert_eq!(
        serde_json::to_string(&Secs::new(30)).ok().as_deref(),
        Some("30")
    );
    assert_eq!(
        serde_json::to_string(&UnixSecs::<NodeClock>::new(-7))
            .ok()
            .as_deref(),
        Some("-7")
    );
    assert_eq!(serde_json::from_str::<Days>("14").ok(), Some(Days::new(14)));
    assert_eq!(
        serde_json::from_str::<UnixSecs<DbClock>>("1700000000").ok(),
        Some(UnixSecs::new(1_700_000_000))
    );
    let raw = postcard::to_allocvec(&5_000_000_000u64).unwrap_or_default();
    let typed = postcard::to_allocvec(&ByteSize::gb(5)).unwrap_or_default();
    assert!(!raw.is_empty());
    assert_eq!(raw, typed);
    assert_eq!(
        postcard::from_bytes::<ByteSize>(&raw).ok(),
        Some(ByteSize::gb(5))
    );
}

/// ChunkCount: an object's chunks at 4 MiB, at least one, and the most a multipart object of
/// 5 TiB can have (its parts each end in a short chunk).
#[test]
fn k8_2_the_most_chunks_of_an_object_count_its_parts_tails() {
    let chunk = ByteSize::new(crate::raft::CHUNK_SIZE.to_usize() as u64);
    assert_eq!(ChunkCount::of(ByteSize::ZERO, chunk).get(), 1);
    assert_eq!(ChunkCount::of(ByteSize::mib(4), chunk).get(), 1);
    assert_eq!(
        ChunkCount::of(ByteSize::mib(4).saturating_add(ByteSize::new(1)), chunk).get(),
        2
    );
    let most = ChunkCount::most_in(ByteSize::tib(5), chunk, crate::raft::MAX_PARTS);
    assert_eq!(most.get(), 5 * 1024 * 1024 / 4 + 10_000);
}
