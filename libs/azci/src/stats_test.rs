use std::{process::Command, thread};

use azlin_metrics::tally::jobs::Jobs;

use super::*;
use crate::{
    job_run::{CacheNote, Place, StepReport, StepState},
    scratch::Scratch,
};

const SUBJECT: &str = "acme/shop ci.yml build";

fn folder(name: &str) -> Scratch {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-{name}-{}", std::process::id()));
    fs::create_dir_all(&folder).unwrap();
    Scratch::new(folder)
}

fn step(state: StepState) -> StepReport {
    StepReport { number: 1, label: "build".to_string(), state, ms: 5, reason: String::new(), guess: false, tail: Vec::new(), lane: String::new(), let_pass: false, void: false }
}

fn ended(run_ms: u64) -> Ended {
    Ended { end: End::Passed, run_ms, wait_ms: None, cpu_ms: None, peak_bytes: None, cache_hits: 0, cache_asks: 0 }
}

fn all(dir: &Path) -> Jobs {
    let now = hour_of(now_s());
    Jobs::of(&read(dir, 0).unwrap(), &jobs::Which::default(), 2, now)
}

#[test]
fn jobs_that_end_at_the_same_time_are_all_counted() {
    let scratch = folder("stats-many");
    let dir = scratch.join("stats");
    let day = day_of(hour_of(now_s()));
    thread::scope(|scope| {
        for worker in 0..6u64 {
            let dir = &dir;
            scope.spawn(move || {
                // A job gives up after two seconds without a turn, which a busy disk can take from it: ask again, so that what is left to
                // see is whether one that had its turn is lost.
                let counted = |change: &dyn Fn(&mut azlin_metrics::tally::Cell)| {
                    let had_a_turn = (0..30).any(|_| match add(dir, day, SUBJECT, change) {
                        Ok(()) => true,
                        Err(why) => {
                            assert!(why.contains("another program is busy there"), "{why}");
                            false
                        }
                    });
                    assert!(had_a_turn, "no turn in a minute");
                };
                for _ in 0..5 {
                    counted(&jobs::begin);
                    counted(&|cell| jobs::end(cell, &ended(1_000 + worker)));
                }
            });
        }
    });
    let found = all(&dir);
    assert_eq!((found.jobs.len(), found.all.runs, found.all.passed, found.all.unfinished()), (1, 30, 30, 0));
    assert_eq!(found.all.run_ms, 5 * (6_000 + 15));
    assert_eq!(found.machines.len(), 1, "one machine, whoever counted first");
    assert_eq!(machine(&dir).unwrap(), machine(&dir).unwrap());
}

#[test]
fn a_run_that_was_stopped_is_seen_as_one_that_never_ended() {
    let scratch = folder("stats-stopped");
    let dir = scratch.join("stats");
    let mut counting = Counting { dir: dir.clone(), day: day_of(hour_of(now_s())), subject: SUBJECT.to_string(), began: Instant::now(), wait_ms: Some(40), usage: (Some(700), Some(9 << 20)), is_over: false };
    counting.add(&jobs::begin);
    assert_eq!((all(&dir).all.runs, all(&dir).all.unfinished()), (1, 1));
    let cache = |what: &str| CacheNote { key: "k".to_string(), what: what.to_string() };
    let caches = ["hit: 12 bytes restored", "restored from the key k-1: 5 bytes", "miss", "miss: --no-cache", "saved 7 bytes", "an entry with this key is kept already"].map(cache).to_vec();
    let report = Report { job: "build".to_string(), asked: false, place: Place::Guest, steps: vec![step(StepState::Passed)], blockers: Vec::new(), needs: Vec::new(), unresolved: Vec::new(), wall_ms: 5, caches, outputs: serde_json::Value::Null, summary: String::new() };
    counting.end(&report);
    let sum = all(&dir).all;
    assert_eq!((sum.passed, sum.unfinished(), sum.cpu_ms, sum.peak_bytes, sum.cache_hits, sum.cache_asks), (1, 0, Some(700), Some(9 << 20), 2, 4));
    assert!(sum.wait_ms.is_some());
    let failed = Report { steps: vec![step(StepState::Failed)], ..report };
    counting.end(&failed);
    assert_eq!((all(&dir).all.passed, all(&dir).all.failed), (1, 1));
}

#[test]
fn a_repository_is_named_without_what_an_address_may_hide() {
    for (address, want) in [
        ("https://github.com/acme/shop.git", Some("acme/shop")),
        ("https://felix:ghp_secret@github.com/acme/shop", Some("acme/shop")),
        ("git@github.com:acme/shop.git", Some("acme/shop")),
        ("ssh://git@forge.example:2222/group/sub/shop.git/", Some("sub/shop")),
        ("https://host.example/acme/shop.git?private_token=ghp_secret", Some("acme/shop")),
        ("/home/felix/shop", Some("shop")),
        ("file:///home/felix/shop", Some("shop")),
        ("box:/home/felix/shop.git", Some("shop")),
        ("ssh://box/home/felix/shop", Some("shop")),
        ("C:\\Users\\felix\\shop", Some("shop")),
        ("felix:ghp_secret@host/shop", Some("shop")),
        ("https://github.com/", None),
        ("", None),
    ] {
        assert_eq!(name_in(address).as_deref(), want, "{address}");
    }
    let scratch = folder("stats-name");
    assert_eq!(repository_of(&|_| Some("acme/other".to_string()), &scratch), "acme/other");
    let plain = scratch.join("plain");
    fs::create_dir_all(&plain).unwrap();
    // The checkout of azul around the scratch folder has an address of its own, or none on a build machine.
    assert!(!repository_of(&|_| None, &plain).contains(['@', ':']));
    assert_eq!(repository_of(&|name| (name == crate::ci_box::SENDER).then(|| "laptop".to_string()), &plain), "-", "the files of another machine");
}

#[test]
fn a_job_waits_since_its_run_began_or_the_last_job_it_needs_ended() {
    let scratch = folder("stats-ready");
    let run = scratch.join("run");
    fs::create_dir_all(&run).unwrap();
    let began = ready_text(&run, &[]);
    thread::sleep(Duration::from_millis(30));
    let needed = run.join("build.json");
    fs::write(&needed, "{}").unwrap();
    // An hour from now, so that it is told from the time the run began.
    let ended = std::time::SystemTime::now() + Duration::from_secs(3_600);
    fs::File::options().write(true).open(&needed).unwrap().set_modified(ended).unwrap();
    let after: u64 = ready_text(&run, &[needed, run.join("not-there.json")]).parse().unwrap();
    assert!((now_ms() + 3_600_000).abs_diff(after) < 60_000);
    // Not every disk says when a folder was made.
    if let Ok(began) = began.parse::<u64>() {
        assert!(began <= after, "{began} {after}");
    }
}

#[test]
fn a_file_that_is_damaged_costs_its_day_and_no_job() {
    let scratch = folder("stats-damaged");
    let dir = scratch.join("stats");
    let day = day_of(hour_of(now_s()));
    add(&dir, day, SUBJECT, &jobs::begin).unwrap();
    let file = fs::read_dir(&dir).unwrap().filter_map(Result::ok).map(|entry| entry.path()).find(|path| path.extension().is_some_and(|end| end == "azn")).unwrap();
    fs::write(&file, b"nothing").unwrap();
    add(&dir, day, SUBJECT, &jobs::begin).unwrap();
    assert_eq!(all(&dir).all.runs, 1);
    fs::write(dir.join(MACHINE_FILE), "something else").unwrap();
    assert!(add(&dir, day, SUBJECT, &jobs::begin).unwrap_err().contains("machine.txt"), "no second machine is made up over it");
}

/// Every file below a folder with its bytes.
fn files(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let entries: Vec<PathBuf> = fs::read_dir(dir).unwrap().filter_map(Result::ok).map(|entry| entry.path()).collect();
    entries.into_iter().flat_map(|path| if path.is_dir() { files(&path) } else { vec![(path.clone(), fs::read(&path).unwrap())] }).collect()
}

/// A checkout in the folder of a person, with a key in the address it came from.
#[test]
fn a_run_is_in_the_sums_and_nothing_of_who_or_what_ran_it() {
    let scratch = folder("stats-private");
    let root = scratch.join("home/felix/shop");
    fs::create_dir_all(&root).unwrap();
    for line in [&["init", "-q"][..], &["remote", "add", "origin", "https://felix:ghp_secret@host.example/acme/shop?token=ghp_secret"]] {
        assert!(Command::new("git").arg("-C").arg(&root).args(line).status().unwrap().success());
    }
    let store = Store::open_at(scratch.join("store")).unwrap();
    let get = |_: &str| None;
    assert_eq!(repository_of(&get, &root), "acme/shop");
    let mut counting = begin(&store, &root, "/home/felix/shop/.github/workflows/ci.yml", "build");
    counting.ended(&ended(5));
    drop(counting);
    let sum = all(&folder_of(&store)).all;
    assert_eq!((sum.runs, sum.passed, sum.failed), (1, 1, 0));
    let written = files(&folder_of(&store));
    assert_eq!(written.len(), 4, "the day, the id of the folder, the machine and the lock");
    for (path, bytes) in &written {
        for secret in ["felix", "ghp_secret", "host.example", "/home"] {
            assert!(!bytes.windows(secret.len()).any(|part| part == secret.as_bytes()), "{} has {secret}", path.display());
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(path).unwrap().permissions().mode() & 0o077, 0, "{}", path.display());
        }
    }
}

fn folder_of(store: &Store) -> PathBuf {
    super::folder(store)
}

#[test]
fn a_job_that_stops_before_its_report_failed() {
    let scratch = folder("stats-dropped");
    let store = Store::open_at(scratch.join("store")).unwrap();
    drop(begin(&store, &scratch, "ci.yml", "build"));
    let sum = all(&folder_of(&store)).all;
    assert_eq!((sum.runs, sum.failed, sum.unfinished()), (1, 1, 0));
}

/// The members of the new network never saw what the old one counted.
#[test]
fn a_machine_that_changes_its_network_leaves_the_sums_of_the_old_one_behind() {
    let scratch = folder("stats-network");
    let dir = scratch.join("stats");
    let now = hour_of(now_s());
    let cells = |network: &str| {
        let mut out = 0;
        with_shelf(&dir, network, &mut |shelf| out = shelf.read(0, u32::MAX).unwrap().cells.len()).unwrap();
        out
    };
    add(&dir, day_of(now), SUBJECT, &jobs::begin).unwrap();
    assert_eq!(cells("aaaaaaaaaaaaaaaa"), 1, "what was counted before the first network goes along");
    let mut cell = azlin_metrics::tally::Cell::default();
    jobs::begin(&mut cell);
    let mut book = Book::default();
    book.join(&Key { start: day_of(now), span: Span::Day, server: ServerId([5; 8]), subject: "secret-client/project ci.yml build".to_string() }, &cell, 0);
    with_shelf(&dir, "aaaaaaaaaaaaaaaa", &mut |shelf| { shelf.put(&book, now).unwrap(); }).unwrap();
    assert_eq!(cells("aaaaaaaaaaaaaaaa"), 2);
    assert_eq!(cells("bbbbbbbbbbbbbbbb"), 0);
    assert!(dir.join("left-aaaaaaaaaaaa/shelf.txt").is_file());
    let own = Machine { id: ServerId([7; 8]), name: "box".to_string(), network: "bbbbbbbbbbbbbbbb".to_string() };
    name_machine(&dir, &own).unwrap();
    assert_eq!(machine(&dir).unwrap(), own);
}

#[test]
fn a_folder_that_is_busy_holds_no_job_up() {
    let scratch = folder("stats-busy");
    let dir = scratch.join("stats");
    alone(&dir, TURN_TIME, || {
        let began = Instant::now();
        assert!(add(&dir, day_of(hour_of(now_s())), SUBJECT, &jobs::begin).unwrap_err().contains("busy"));
        assert!(began.elapsed() < Duration::from_secs(8));
        Ok(())
    })
    .unwrap();
}
