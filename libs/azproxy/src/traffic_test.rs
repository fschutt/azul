use azul_storage::testing::TempDir;

use super::*;

const NOON: u64 = 1_800_000_000 - 1_800_000_000 % STEP_SECONDS;

fn ms(time: u64) -> Duration {
    Duration::from_millis(time)
}

/// Counts an answer of version `version` for a visitor of its own.
fn seen(traffic: &SiteTraffic, version: u64, status: u16, took: Duration, way: Way) {
    traffic.count(version, status, took, way, if status >= 500 { Fault::Version } else { Fault::None }, None);
}

fn from(number: u32) -> Option<IpAddr> {
    Some(IpAddr::from(number.to_be_bytes()))
}

#[test]
fn the_bands_grow() {
    assert!(BANDS.windows(2).all(|pair| pair[0] < pair[1]));
}

#[test]
fn an_answer_is_counted_where_it_came_from() {
    let traffic = SiteTraffic::default();
    seen(&traffic, 7, 200, ms(1), Way::File);
    seen(&traffic, 7, 200, ms(1), Way::Cache);
    seen(&traffic, 7, 502, ms(30), Way::App { asked: true });
    seen(&traffic, 8, 404, ms(10), Way::App { asked: false });
    traffic.database(ms(4));
    traffic.database(ms(2));
    traffic.sample(NOON, 900);
    let book = held(&traffic.book);
    let step = book.steps.back().unwrap();
    let s = &step.sums;
    assert_eq!((s.requests, s.errors, s.cache_hits, s.cache_asks, s.app_count, s.app_us, s.database_us), (4, 1, 1, 2, 2, 40_000, 6_000));
    assert_eq!((s.app_mean_us(), s.database_mean_us()), (20_000, 3_000));
    assert_eq!((step.start, step.memory_bytes, step.peak), (NOON, 900, 4));
}

#[test]
fn the_speed_is_read_from_the_bands() {
    let traffic = SiteTraffic::default();
    for at in 1..=100u64 {
        seen(&traffic, 1, 200, ms(at), Way::File);
    }
    let sums = Sums::of(&traffic.counters);
    let (half, most) = (sums.speed_us(50), sums.speed_us(95));
    assert!((45_000..=55_000).contains(&half), "{half}");
    assert!((85_000..=120_000).contains(&most), "{most}");
    assert_eq!(Sums::default().speed_us(50), 0);
}

#[test]
fn a_day_has_288_steps_and_the_old_ones_go() {
    let traffic = SiteTraffic::default();
    for step in 0..400u64 {
        seen(&traffic, 1, 200, ms(1), Way::File);
        traffic.sample(NOON + step * STEP_SECONDS, 0);
    }
    let book = held(&traffic.book);
    assert_eq!(book.steps.len(), MOST_STEPS);
    assert_eq!(book.steps.back().unwrap().start, NOON + 399 * STEP_SECONDS);
    drop(book);
    // After a day with the proxy off nothing old is shown.
    traffic.sample(NOON + 4_000 * STEP_SECONDS, 0);
    assert_eq!(held(&traffic.book).steps.len(), 1);
}

#[test]
fn a_clock_that_goes_back_a_little_keeps_the_steps_in_order() {
    let traffic = SiteTraffic::default();
    traffic.sample(NOON, 0);
    seen(&traffic, 1, 200, ms(1), Way::File);
    traffic.sample(NOON - 100, 0);
    let book = held(&traffic.book);
    assert_eq!((book.steps.len(), book.steps[0].sums.requests), (1, 1));
}

#[test]
fn the_window_of_a_version_is_ten_minutes_and_starts_with_the_share() {
    let traffic = SiteTraffic::default();
    let hits = |count: u64, status| (0..count).for_each(|_| seen(&traffic, 9, status, ms(1), Way::File));
    hits(100, 200);
    traffic.sample(NOON, 0);
    hits(10, 500);
    traffic.sample(NOON + 5, 0);
    assert_eq!(traffic.window(9, NOON, NOON + 5), Tally { requests: 10, errors: 10 });
    assert_eq!(traffic.window(9, 0, NOON + 5), Tally { requests: 10, errors: 10 }, "what was before the first look is not known");
    for tick in 2..200u64 {
        traffic.sample(NOON + tick * 5, 0);
    }
    assert_eq!(traffic.window(9, 0, NOON + 995), Tally::default(), "it is over ten minutes ago");
    assert_eq!(traffic.window(10, 0, NOON + 995), Tally::default());
}

#[test]
fn the_file_reads_back_and_a_restart_goes_on() {
    let dir = TempDir::new("azproxy-traffic");
    let store = Store::new(dir.path()).ensure_site("a.test").unwrap();
    let traffic = SiteTraffic::default();
    for at in 0..30u64 {
        seen(&traffic, 3, if at % 10 == 0 { 500 } else { 200 }, ms(at * at), Way::App { asked: at % 2 == 0 });
        traffic.sample(NOON + at * 100, 5);
    }
    traffic.save(&store, NOON + 3_000).unwrap();
    let report = Report::load(&store).unwrap();
    assert_eq!(Report::parse(&report.to_text()).unwrap(), report);
    assert_eq!((report.total().requests, report.total().errors), (30, 3));
    let again = SiteTraffic::default();
    again.restore(&store);
    seen(&again, 3, 200, ms(1), Way::File);
    again.sample(NOON + 3_005, 5);
    again.save(&store, NOON + 3_005).unwrap();
    assert_eq!(Report::load(&store).unwrap().total().requests, 31);
    for wrong in ["", "azproxy-traffic 2\nchecked x\n", "azproxy-traffic 2\nchecked 1\nstep 1 2 3\n", "azproxy-traffic 2\nchecked 1\nstep 5 0 0 0 0 0 0 0 0 0 0 0 0 99:1\n"] {
        assert!(Report::parse(wrong).is_err(), "{wrong:?}");
    }
}

#[test]
fn what_a_limit_refused_is_named_for_the_last_hour() {
    let dir = TempDir::new("azproxy-traffic-limited");
    let store = Store::new(dir.path()).ensure_site("a.test").unwrap();
    let traffic = SiteTraffic::default();
    for (at, refused) in [(0, 5), (3_000, 3), (6_000, 2)] {
        (0..refused).for_each(|_| traffic.limited());
        seen(&traffic, 1, 429, ms(1), Way::File);
        traffic.sample(NOON + at, 5);
    }
    traffic.save(&store, NOON + 6_000).unwrap();
    let report = Report::load(&store).unwrap();
    assert_eq!((report.total().limited, report.limited_in_an_hour(NOON + 6_000)), (10, 5), "the first five were refused 100 minutes ago");
    assert_eq!(report.limited_in_an_hour(NOON + 20_000), 0);
    assert_eq!(report.to_json(false)["limited_in_an_hour"].as_u64(), Some(5));
}

#[test]
fn a_spell_with_many_visitors_is_named_once() {
    let mut report = Report::default();
    for at in 0..40u64 {
        report.steps.push(Step { start: NOON + at * STEP_SECONDS, peak: if (20..24).contains(&at) { 700 } else { 50 }, ..Step::default() });
    }
    assert_eq!(report.surges(), vec![(NOON + 20 * STEP_SECONDS, NOON + 24 * STEP_SECONDS)]);
    report.steps.iter_mut().for_each(|step| step.peak /= 20);
    assert!(report.surges().is_empty(), "35 a minute is no surge");
}

#[test]
fn a_full_day_of_a_busy_site_is_read_back() {
    let dir = TempDir::new("azproxy-traffic-full");
    let store = Store::new(dir.path()).ensure_site("a.test").unwrap();
    let traffic = SiteTraffic::default();
    {
        let mut book = held(&traffic.book);
        for at in 0..MOST_STEPS as u64 {
            let big = u64::from(u32::MAX) * 1_000 + at;
            let sums = Sums { requests: big, errors: big, cache_hits: big, cache_asks: big, app_us: big, app_count: big, database_us: big, database_count: big, limited: big, bands: [big; 32] };
            book.steps.push_back(Step { start: NOON + at * STEP_SECONDS, sums, memory_bytes: big, peak: big, peak_at: NOON });
        }
    }
    traffic.save(&store, NOON + 288 * STEP_SECONDS).unwrap();
    let size = std::fs::metadata(store.traffic_file()).unwrap().len();
    assert!(size > 64 * 1024 && size < MAX_FILE_BYTES, "{size}");
    assert_eq!(Report::load(&store).unwrap().steps.len(), MOST_STEPS);
}

#[test]
fn an_app_that_starts_is_no_failure_of_its_version() {
    let traffic = SiteTraffic::default();
    let refused = |at: u32| traffic.count(2, 503, ms(1), Way::App { asked: false }, Fault::Runner, from(at));
    traffic.judge([2, 1], 100, None);
    (0..40).for_each(refused);
    // Files and redirects come from the proxy and say nothing about the app.
    (0..40).for_each(|at| traffic.count(2, 200, ms(1), Way::File, Fault::None, from(at)));
    (0..40).for_each(refused);
    assert_eq!(traffic.crowds(2, 1).0, Crowd { visitors: 40, failed: 0 });
    traffic.count(2, 200, ms(1), Way::App { asked: false }, Fault::None, from(1));
    // It was up: from now on the runner that finds no app does count.
    (0..40).for_each(refused);
    assert_eq!(traffic.crowds(2, 1).0, Crowd { visitors: 40, failed: 40 });
    // The next share starts the app again, and nobody of the last one counts.
    traffic.judge([2, 1], 200, None);
    (0..40).for_each(refused);
    assert_eq!(traffic.crowds(2, 1).0, Crowd::default());
    // It answers, and starts anew: its refusals say nothing again, until it is there.
    traffic.count(2, 200, ms(1), Way::App { asked: false }, Fault::None, from(1));
    traffic.starts(2);
    (0..40).for_each(refused);
    assert_eq!(traffic.crowds(2, 1).0, Crowd { visitors: 1, failed: 0 });
    traffic.count(2, 200, ms(1), Way::App { asked: false }, Fault::None, from(1));
    (0..40).for_each(refused);
    assert_eq!(traffic.crowds(2, 1).0, Crowd { visitors: 40, failed: 40 });
    // An app that does not start in its time is a failure.
    traffic.judge([3, 1], 300, None);
    held(&traffic.version(3).judged).as_mut().unwrap().until = Instant::now();
    traffic.count(3, 503, ms(1), Way::App { asked: false }, Fault::Runner, from(1));
    assert_eq!(traffic.crowds(3, 1).0, Crowd { visitors: 1, failed: 1 });
}

#[test]
fn a_visitor_counts_once_however_many_requests() {
    let traffic = SiteTraffic::default();
    traffic.judge([2, 1], 100, None);
    for _ in 0..500 {
        traffic.count(2, 500, ms(1), Way::File, Fault::Version, from(7));
        // Two addresses of one IPv6 customer are one visitor.
        traffic.count(2, 500, ms(1), Way::File, Fault::Version, Some("2001:db8:1::1".parse().unwrap()));
        traffic.count(2, 500, ms(1), Way::File, Fault::Version, Some("2001:db8:1:ffff::2".parse().unwrap()));
        // A request that the visitor broke off, and one with no address.
        traffic.count(2, 503, ms(1), Way::App { asked: false }, Fault::None, from(8));
        traffic.count(2, 500, ms(1), Way::File, Fault::Version, None);
    }
    traffic.count(2, 200, ms(1), Way::File, Fault::None, from(9));
    assert_eq!(traffic.crowds(2, 1).0, Crowd { visitors: 3, failed: 2 });
    assert_eq!(visitor_of("::ffff:192.0.2.1".parse().unwrap()), "192.0.2.1".parse::<IpAddr>().unwrap());
    traffic.judge_nobody();
    traffic.count(2, 500, ms(1), Way::File, Fault::Version, from(7));
    assert_eq!(traffic.crowds(2, 1).0, Crowd::default());
}

#[test]
fn an_address_on_both_versions_is_no_visitor() {
    let traffic = SiteTraffic::default();
    traffic.judge([2, 1], 100, None);
    let good = |version: u64, at: u32| traffic.count(version, 200, ms(1), Way::File, Fault::None, from(at));
    // A cache in front with many visitors behind each of its addresses: they are on both versions, and some see a failure.
    for at in 0..50 {
        good(1, at);
        good(2, at);
        traffic.count(2, 500, ms(1), Way::File, Fault::Version, from(at));
    }
    good(1, 100);
    good(2, 200);
    assert_eq!(traffic.crowds(2, 1), (Crowd { visitors: 1, failed: 0 }, Crowd { visitors: 1, failed: 0 }));
}

#[test]
fn the_list_of_the_visitors_has_a_cap() {
    let traffic = SiteTraffic::default();
    traffic.judge([2, 1], 100, None);
    for at in 0..MOST_VISITORS as u32 + 100 {
        traffic.count(2, 500, ms(1), Way::File, Fault::Version, from(at));
    }
    assert_eq!(traffic.crowds(2, 1).0, Crowd { visitors: MOST_VISITORS as u64, failed: MOST_VISITORS as u64 });
}

#[test]
fn one_look_with_a_wrong_clock_does_not_stop_the_day() {
    let traffic = SiteTraffic::default();
    traffic.sample(NOON + 40 * 86_400, 0);
    seen(&traffic, 1, 200, ms(1), Way::File);
    traffic.sample(NOON, 0);
    let book = held(&traffic.book);
    assert_eq!((book.steps.len(), book.steps[0].start, book.steps[0].sums.requests), (1, NOON, 1));
}

#[test]
fn a_file_that_cannot_be_written_is_told_until_it_can() {
    let dir = TempDir::new("azproxy-traffic-disk");
    let store = Store::new(dir.path()).ensure_site("a.test").unwrap();
    let traffic = SiteTraffic::default();
    std::fs::create_dir_all(store.traffic_file()).unwrap();
    assert!(traffic.save(&store, NOON).is_err());
    assert!(traffic.save(&store, NOON + 5).is_err(), "not tried again, and not called fine either");
    std::fs::remove_dir(store.traffic_file()).unwrap();
    traffic.save(&store, NOON + 30).unwrap();
}
