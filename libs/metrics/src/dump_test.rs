use crate::{
    dump::{dump, ingest, page},
    model::{Key, Kind, Refusal, AHEAD_MAX},
    query::{run, Query, Range},
    Limits, Retention, Store,
};

const NOW: u64 = 1_800_000_000 - 1_800_000_000 % 86_400 + 86_400;

fn key(name: &str, labels: &[(&str, &str)]) -> Key {
    Key::new(name, labels, &Limits::default()).unwrap()
}

fn filled() -> Store {
    let mut store = Store::standard();
    let cpu = key("server.cpu.pct", &[]);
    let disk = key("server.disk.used.pct", &[("mount", "/")]);
    for m in 0..120u64 {
        store.push(&cpu, Kind::Gauge, NOW - (120 - m) * 60, (m % 50) as f64).unwrap();
        store.push(&disk, Kind::Gauge, NOW - (120 - m) * 60, 40.0 + (m / 10) as f64).unwrap();
    }
    // an older stretch that already lives in the middle tier
    for h in 0..96u64 {
        store.push(&cpu, Kind::Gauge, NOW - 3 * 86_400 - (96 - h) * 3600, 5.0).unwrap();
    }
    store.compact(NOW);
    store
}

fn all(store: &Store) -> Vec<(String, Vec<f64>)> {
    let q = Query { step: Some(900), ..Query::of("server.cpu.pct", Range::D7) };
    run(store, &q, NOW).lines.iter().map(|l| (l.key.text(), l.points.iter().map(|p| p.v).collect())).collect()
}

#[test]
fn a_dump_has_the_header_and_the_counts() {
    let store = filled();
    let d = dump(&store, 0, NOW);
    assert!(d.text.starts_with(&format!("AZ-MONITOR=1\nAZ-NOW={NOW}\n")));
    assert!(d.text.ends_with(&format!("AZ-COUNT={}\nAZ-TRUNCATED=0\n", d.lines)));
    assert!(d.lines > 240);
    assert!(!d.truncated);
}

#[test]
fn what_is_dumped_is_read_back_to_the_same_answer() {
    let store = filled();
    let d = dump(&store, 0, NOW);
    let mut copy = Store::standard();
    let got = ingest(&mut copy, &d.text, &[], NOW);
    assert_eq!(got.skipped, 0, "{:?}", got.notes);
    assert_eq!(got.points + got.buckets, d.lines);
    assert_eq!(all(&copy), all(&store));
}

#[test]
fn the_day_tier_is_dumped_too() {
    let mut store = Store::standard();
    let k = key("a", &[]);
    for day in 0..60u64 {
        store.push(&k, Kind::Gauge, NOW - (60 - day) * 86_400, day as f64).unwrap();
    }
    store.compact(NOW);
    assert!(!store.get(&k).unwrap().long.is_empty());
    let d = dump(&store, 0, NOW);
    assert!(d.text.contains("\"x\":2"));
    let mut copy = Store::standard();
    ingest(&mut copy, &d.text, &[], NOW);
    assert_eq!(copy.get(&k).unwrap().long.len(), store.get(&k).unwrap().long.len());
}

#[test]
fn reading_the_same_dump_twice_changes_nothing() {
    let store = filled();
    let d = dump(&store, 0, NOW);
    let mut copy = Store::standard();
    ingest(&mut copy, &d.text, &[], NOW);
    let once = all(&copy);
    ingest(&mut copy, &d.text, &[], NOW);
    assert_eq!(all(&copy), once);
}

#[test]
fn since_leaves_out_what_the_reader_has() {
    let store = filled();
    let first = dump(&store, 0, NOW);
    let mut copy = Store::standard();
    let got = ingest(&mut copy, &first.text, &[], NOW);
    let again = dump(&store, got.newest, NOW);
    assert_eq!(again.lines, 0, "nothing is newer than the newest line");
    let mut more = store.clone();
    more.push(&key("server.cpu.pct", &[]), Kind::Gauge, NOW + 60, 77.0).unwrap();
    let next = dump(&more, got.newest, NOW + 60);
    assert_eq!(next.lines, 1);
}

#[test]
fn the_reader_adds_its_own_label() {
    let store = filled();
    let d = dump(&store, 0, NOW);
    let mut copy = Store::standard();
    ingest(&mut copy, &d.text, &[("server", "srv-1")], NOW);
    let q = Query::of("server.disk.used.pct", Range::H6);
    let answer = run(&copy, &q, NOW);
    assert_eq!(answer.lines.len(), 1);
    assert_eq!(answer.lines[0].key.label("server"), Some("srv-1"));
    assert_eq!(answer.lines[0].key.label("mount"), Some("/"));
    // a label of the same name in the dump is replaced, not doubled
    let text = "{\"r\":\"p\",\"t\":1799999940,\"n\":\"a\",\"l\":{\"server\":\"x\"},\"k\":\"g\",\"v\":1.0}\n";
    let mut other = Store::standard();
    ingest(&mut other, text, &[("server", "srv-2")], NOW);
    let key = other.iter().next().unwrap().0.clone();
    assert_eq!(key.label("server"), Some("srv-2"));
    assert_eq!(key.labels.len(), 1);
}

#[test]
fn the_dump_is_capped_and_says_so() {
    let limits = Limits { dump_lines: 50, ..Limits::default() };
    let mut store = Store::new(limits, Retention::default());
    let k = key("a", &[]);
    for m in 0..200u64 {
        store.push(&k, Kind::Gauge, NOW - (200 - m) * 60, m as f64).unwrap();
    }
    let d = dump(&store, 0, NOW);
    assert_eq!(d.lines, 50);
    assert!(d.truncated);
    assert!(d.text.ends_with("AZ-COUNT=50\nAZ-TRUNCATED=1\n"));
    // the oldest come first, so the reader asks again from the newest it got
    let mut copy = Store::standard();
    let got = ingest(&mut copy, &d.text, &[], NOW);
    assert!(got.truncated);
    let next = dump(&store, got.newest, NOW);
    assert_eq!(next.lines, 50);
}

/// Every minute has the numbers of twenty disks. A page that ended within a minute would lose the rest of them: the next one starts after it.
#[test]
fn the_pages_together_hold_every_line_of_the_dump() {
    let mut store = Store::new(Limits { dump_lines: 47, ..Limits::default() }, Retention::default());
    for minute in 0..30u64 {
        for disk in 0..20u64 {
            let mount = format!("/m{disk}");
            store.push(&key("server.disk.used.pct", &[("mount", &mount)]), Kind::Gauge, NOW - (30 - minute) * 60, disk as f64).unwrap();
        }
    }
    let mut whole = store.clone();
    whole.limits = Limits::default();
    let whole = dump(&whole, 0, NOW).text;
    // the cap of the lines, the cap of the bytes, and one that is smaller than a single minute
    for bytes in [usize::MAX, 3_000, 10] {
        let mut copy = Store::standard();
        let (mut since, mut pages, mut lines) = (0, 0, 0);
        loop {
            let part = page(&store, since, NOW, bytes);
            let got = ingest(&mut copy, &part.text, &[], NOW);
            assert_eq!(got.skipped, 0);
            pages += 1;
            lines += part.lines;
            assert_eq!(part.lines % 20, 0, "a page ends between two minutes");
            if !got.truncated {
                break;
            }
            assert!(got.newest > since, "each page comes further");
            since = got.newest;
        }
        assert_eq!(lines, 600, "{bytes}");
        assert!(pages >= 15, "{pages}");
        assert_eq!(dump(&copy, 0, NOW).text, whole);
    }
}

#[test]
fn a_page_is_not_longer_than_its_cap() {
    let store = filled();
    let part = page(&store, 0, NOW, 2_000);
    assert!(part.truncated && part.lines > 0);
    let lines: usize = part.text.lines().filter(|line| line.starts_with('{')).map(|line| line.len() + 1).sum();
    assert!(lines <= 2_000, "{lines}");
}

#[test]
fn lines_that_do_not_read_are_skipped_and_counted() {
    let text = "AZ-MONITOR=1\n\
        {\"r\":\"p\",\"t\":1799999940,\"n\":\"a\",\"l\":{},\"k\":\"g\",\"v\":1.0}\n\
        {\"r\":\"p\",\"t\":\n\
        {\"r\":\"p\",\"t\":1799999940,\"n\":\"bad name!\",\"l\":{},\"k\":\"g\",\"v\":1.0}\n\
        {\"r\":\"p\",\"t\":1799999940,\"n\":\"b\",\"l\":{},\"k\":\"z\",\"v\":1.0}\n\
        {\"r\":\"x\",\"t\":1}\n\
        {\"r\":\"p\",\"t\":1799999940,\"n\":\"c\",\"l\":{},\"k\":\"g\",\"v\":2.0}\n\
        AZ-COUNT=6\nAZ-TRUNCATED=0\n";
    let mut store = Store::standard();
    let got = ingest(&mut store, text, &[], NOW);
    assert_eq!(got.points, 2);
    assert_eq!(got.skipped, 4, "{:?}", got.notes);
    assert_eq!(store.len(), 2);
    assert!(got.notes.contains(&Refusal::NameInvalid));
}

#[test]
fn a_line_longer_than_the_cap_is_skipped() {
    let limits = Limits { dump_line_bytes: 40, ..Limits::default() };
    let mut store = Store::new(limits, Retention::default());
    let text = "{\"r\":\"p\",\"t\":1799999940,\"n\":\"a\",\"l\":{},\"k\":\"g\",\"v\":1.0}\n";
    let got = ingest(&mut store, text, &[], NOW);
    assert_eq!((got.points, got.skipped), (0, 1));
}

#[test]
fn a_value_that_is_not_a_number_never_gets_in() {
    let text = "{\"r\":\"p\",\"t\":1799999940,\"n\":\"a\",\"l\":{},\"k\":\"g\",\"v\":null}\n\
                {\"r\":\"m\",\"x\":1,\"t\":1799990400,\"n\":\"a\",\"l\":{},\"k\":\"g\",\"mean\":1e999,\"min\":0,\"max\":1,\"last\":1,\"lt\":1799991299,\"c\":3}\n";
    let mut store = Store::standard();
    let got = ingest(&mut store, text, &[], NOW);
    assert_eq!(got.points + got.buckets, 0);
    assert_eq!(got.skipped, 2);
}

/// The clock of a server is wrong, or the server says a wrong time on purpose.
#[test]
fn a_line_of_the_year_2100_is_left_out_and_changes_nothing() {
    let text = "{\"r\":\"p\",\"t\":4102444800,\"n\":\"server.cpu.pct\",\"l\":{},\"k\":\"g\",\"v\":1}\n\
        {\"r\":\"m\",\"x\":1,\"t\":4102444800,\"n\":\"server.cpu.pct\",\"l\":{},\"k\":\"g\",\"mean\":1,\"min\":0,\"max\":1,\"last\":1,\"lt\":1799991299,\"c\":3}\n\
        {\"r\":\"m\",\"x\":2,\"t\":1799971200,\"n\":\"server.cpu.pct\",\"l\":{},\"k\":\"g\",\"mean\":1,\"min\":0,\"max\":1,\"last\":1,\"lt\":18446744073709551615,\"c\":3}\n";
    let mut store = filled();
    let before = all(&store);
    let got = ingest(&mut store, text, &[("server", "web-1")], NOW);
    assert_eq!((got.points, got.buckets, got.skipped, got.ahead, got.newest), (0, 0, 3, 3, 0));
    assert_eq!(got.notes, vec![Refusal::InFuture]);
    assert_eq!((all(&store), store.newest(NOW)), (before, NOW - 60));
}

#[test]
fn a_clock_that_is_a_little_ahead_is_no_wrong_clock() {
    let line = |t: u64| format!("{{\"r\":\"p\",\"t\":{t},\"n\":\"a\",\"l\":{{}},\"k\":\"g\",\"v\":1}}\n");
    let mut store = Store::standard();
    let got = ingest(&mut store, &(line(NOW + AHEAD_MAX) + &line(NOW + AHEAD_MAX + 1)), &[], NOW);
    assert_eq!((got.points, got.ahead, got.newest), (1, 1, NOW + AHEAD_MAX));
}
