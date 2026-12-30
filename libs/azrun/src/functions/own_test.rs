use std::os::unix::process::ExitStatusExt;

use super::{
    super::{
        guest::{set_of, Of},
        pool::Start,
        set::{FunctionSet, Runtime},
    },
    *,
};
use crate::{cap::Caps, engine::Landlock, testkit::Scratch};

/// Sandboxes in a folder of the test. None of its processes is started.
fn sandboxes(dir: &Scratch, caps: Caps) -> Sandboxes {
    let home = dir.path().join("home");
    Sandboxes::new(&home, "/opt/azrun".into(), dir.path().join("tools"), dir.path().join("cache"), Arc::new(caps), Arc::default(), Landlock::Needed).unwrap()
}

/// A version of a site as the proxy has it on the disk, with a program of its own.
fn version(dir: &Scratch, site: &str, number: u64) -> FunctionSet {
    let tree = dir.path().join("sites").join(site).join("versions").join(format!("{number}-ab")).join("tree");
    set_of(Of::TheSite, site, number, &tree)
}

fn own(sandboxes: &Sandboxes, set: &FunctionSet) -> Arc<Own> {
    announce(sandboxes, set);
    made(sandboxes, set).unwrap()
}

fn announce(sandboxes: &Sandboxes, set: &FunctionSet) {
    if let Some(work) = sandboxes.announced(set) {
        work();
    }
}

/// What a start of `set` gets, whatever was announced since.
fn made(sandboxes: &Sandboxes, set: &FunctionSet) -> Result<Arc<Own>, String> {
    let Runtime::OfTheSite { module, called } = &set.runtime else { panic!("{set:?}") };
    sandboxes.own_of(set, module, called)
}

#[test]
fn each_site_has_a_host_a_folder_and_a_cap_of_its_own() {
    let dir = Scratch::new("own");
    let groups = dir.path().join("groups");
    fs::create_dir(&groups).unwrap();
    let sandboxes = sandboxes(&dir, Caps::at(groups, 16_384));
    let sets = [version(&dir, "a.test", 1), version(&dir, "a.test", 2), version(&dir, "b.test", 1)];
    let all: Vec<Arc<Own>> = sets.iter().map(|set| own(&sandboxes, set)).collect();
    for (set, of) in sets.iter().zip(&all) {
        assert!(Arc::ptr_eq(of, &own(&sandboxes, set)), "one version has one host");
        let (compiler, host) = (of.to_compile(&sandboxes), of.to_serve(&sandboxes));
        // The compiler sees the program and no other file, the host one tree. Both write one folder, which is there and empty.
        assert_eq!(compiler.walls.read, [of.module.as_path()]);
        // Nothing of /proc: the other processes of the runner are there.
        assert_eq!(host.walls.read, [set.tree.as_path()]);
        // When the memory of the server runs out, the compiler goes before the calls of visitors.
        assert_eq!((compiler.mark, host.mark), (room::Mark::OneOfSeveral, room::Mark::OfAnApp));
        assert_eq!((&compiler.walls.write, &host.walls.write), (&vec![of.folder.0.clone()], &vec![of.folder.0.clone()]));
        assert_eq!(fs::read_dir(&of.folder.0).unwrap().count(), 0);
        for launch in [&compiler, &host] {
            assert!(launch.walls.bind.is_empty() && launch.walls.connect.is_empty(), "{launch:?}");
            let words = format!("{:?}", launch.words);
            assert!(!words.contains("sk-"), "a secret stands in a command line: {words}");
            for other in all.iter().filter(|other| !Arc::ptr_eq(other, of)) {
                let theirs = [other.tree.as_path(), other.folder.0.as_path()];
                assert!(launch.walls.read.iter().chain(&launch.walls.write).all(|mine| theirs.iter().all(|theirs| !theirs.starts_with(mine) && !mine.starts_with(theirs))), "{launch:?}");
            }
        }
    }
    let caps: Vec<_> = all.iter().map(|_| sandboxes.caps.functions_of_one_site(sandboxes.caps.one_site_mib(), &|why| panic!("{why}"))).collect();
    assert!(caps.iter().all(|place| place.cap_mib() == Some(2048)));
}

#[test]
fn what_a_version_had_compiled_goes_with_it() {
    let dir = Scratch::new("own");
    let left = dir.path().join("home/sandbox/own/v9-9");
    fs::create_dir_all(&left).unwrap();
    fs::write(left.join("of-an-earlier-runner.bin"), "x").unwrap();
    let sandboxes = sandboxes(&dir, Caps::default());
    assert!(!left.exists(), "what an earlier runner left is of no version that is known");
    let sets = [version(&dir, "a.test", 1), version(&dir, "b.test", 1)];
    let folders = sets.each_ref().map(|set| own(&sandboxes, set).folder.0.clone());
    fs::write(folders[0].join("program.bin"), "x").unwrap();
    sandboxes.over("a.test", 1).unwrap()();
    assert_eq!(folders.each_ref().map(|folder| folder.exists()), [false, true]);
    assert_ne!(own(&sandboxes, &sets[0]).folder.0, folders[0], "one that comes back begins anew");
}

/// The engine tests met this: each begins with a new home, and its path was the one of the test before, whose last host was still ending.
#[test]
fn a_host_that_ends_late_leaves_the_folder_of_the_next_runner() {
    let dir = Scratch::new("own");
    let set = version(&dir, "a.test", 1);
    let late = Arc::clone(&own(&sandboxes(&dir, Caps::default()), &set).folder);
    let next = sandboxes(&dir, Caps::default());
    let folder = own(&next, &set).folder.0.clone();
    drop(late);
    assert!(folder.is_dir(), "{} is gone", folder.display());
}

/// A site under development announces version 1 again with other files. A start of before that comes through late.
#[test]
fn a_late_start_does_not_bring_the_old_program_back() {
    let dir = Scratch::new("own");
    let sandboxes = sandboxes(&dir, Caps::default());
    let old = version(&dir, "a.test", 1);
    let new = set_of(Of::TheSite, "a.test", 1, &dir.path().join("sites/a.test/versions/1-cd/tree"));
    let before = own(&sandboxes, &old);
    let now = own(&sandboxes, &new);
    assert!(before.over.load(Ordering::SeqCst), "the old one has ended");
    assert!(made(&sandboxes, &old).is_err());
    assert!(Arc::ptr_eq(&now, &made(&sandboxes, &new).unwrap()) && !now.over.load(Ordering::SeqCst));
    // The same after the end of the version.
    sandboxes.over("a.test", 1).unwrap()();
    assert!(made(&sandboxes, &new).is_err());
    assert_eq!(fs::read_dir(dir.path().join("home/sandbox/own")).unwrap().count(), 2, "nothing was made for a start that came late");
    drop((before, now));
    assert_eq!(fs::read_dir(dir.path().join("home/sandbox/own")).unwrap().count(), 0);
}

/// On a server that is busy a compiler stands behind everybody who serves a visitor. The clock says nothing about its program then.
#[test]
fn a_compiler_is_over_its_time_by_the_work_of_the_processors_and_not_by_the_clock() {
    let limits = ProgramLimits::default();
    let used = |processors: u64, clock: u64| Used { processors: Worked::Known(Duration::from_secs(processors)), clock: Duration::from_secs(clock), memory: Memory::Kib(1000) }.over(&limits);
    assert_eq!([used(5, 590), used(60, 60), used(61, 61), used(5, 601)], [None, None, Some(Came::TooLong), Some(Came::NoTurn)]);
}

#[test]
fn what_cannot_be_measured_of_a_compiler_is_no_leave_to_take_it() {
    let limits = ProgramLimits::default();
    let used = |processors: Worked, clock: u64, memory: Memory| Used { processors, clock: Duration::from_secs(clock), memory }.over(&limits);
    // The time of the processors: the clock counts from what the system said last. The program is not called one over its limit for it.
    let (began, second) = (Instant::now(), Duration::from_secs(1));
    for not_said in [Spent::NotKnown, Spent::Gone] {
        let mut said = LastSaid { time: Duration::ZERO, at: began };
        assert_eq!(said.next(Spent::Known(5 * second), began + 100 * second), Worked::Known(5 * second));
        // One look that failed, after more than a minute of the clock.
        let one = said.next(not_said, began + 101 * second);
        assert_eq!((one, used(one, 101, Memory::Kib(1000))), (Worked::Assumed(6 * second), None), "{not_said:?}");
        let last = [155, 156].map(|clock| used(said.next(not_said, began + clock * second), 156, Memory::Kib(1000)));
        assert_eq!(last, [None, Some(Came::NotMeasured)], "{not_said:?}");
    }
    // The memory: a process that ends has none for a moment. After that nobody would keep the limit, but where the system does it itself.
    let known = Worked::Known(second);
    let memory = [Memory::Kib(768 << 10), Memory::Kib((768 << 10) + 1), Memory::NotKnownFor(LAST_STEP), Memory::NotKnownFor(LAST_STEP * 2), Memory::Capped];
    assert_eq!(memory.map(|memory| used(known, 30, memory)), [None, Some(Came::TooMuch), None, Some(Came::NotMeasured), None]);
}

/// The compiler has a line and pauses of its own. A sandbox that starts takes one of the places of all sites, and does not wait there for a compiler.
#[test]
fn a_start_compiles_nothing() {
    let dir = Scratch::new("own");
    let sandboxes = sandboxes(&dir, Caps::default());
    let Err(why) = own(&sandboxes, &version(&dir, "a.test", 1)).host(&sandboxes) else { panic!("it has a host") };
    assert!(matches!(&why, NoStart::NotMade(why) if why.contains("server/own.wasm")), "{why:?}");
}

#[test]
fn a_program_that_is_too_large_is_not_even_read() {
    let dir = Scratch::new("own");
    let set = version(&dir, "a.test", 1);
    let sandboxes = sandboxes(&dir, Caps::default()).with_limits(ProgramLimits { file_bytes: 10, ..ProgramLimits::default() });
    let Err(why) = own(&sandboxes, &set).make_ready(&sandboxes) else { panic!("it was compiled") };
    assert!(matches!(&why, NoStart::OverLimit(why) if why.contains("server/own.wasm") && why.contains("may have 10")), "{why:?}");
}

#[test]
fn the_end_of_a_compiler_says_which_limit_it_met_or_what_is_wrong_with_the_program() {
    let limits = ProgramLimits::default();
    let ended = |code: i32| Came::Ended(End::Status(ExitStatus::from_raw(code)));
    let of = |word: Option<Word>, came: Came| verdict("server/pay.wasm", &limits, word, came);
    let over = |word: Option<Word>, came: Came, part: &str| assert!(matches!(of(word.clone(), came), Err(NoStart::OverLimit(why)) if why.contains(part) && why.contains("server/pay.wasm")), "{word:?} {came:?}");
    let failed = |word: Option<Word>, came: Came| assert!(matches!(of(word.clone(), came), Err(NoStart::Failed(_))), "{word:?} {came:?}");
    let broken = |word: Option<Word>, came: Came| assert!(matches!(of(word.clone(), came), Err(NoStart::Broken(why)) if why.contains("server/pay.wasm")), "{word:?} {came:?}");
    assert_eq!(of(Some(Word::Compiled), ended(0)), Ok(()));
    over(None, Came::TooLong, "60 seconds");
    over(None, Came::TooMuch, "768 MiB");
    over(None, Came::Ended(End::OwnCap { cap_mib: 768 }), "768 MiB");
    // It wrote its last word and was ended after that: a limit is a limit.
    over(Some(Word::Compiled), Came::TooLong, "60 seconds");
    broken(Some(Word::Broken("it has no start".to_string())), ended(0));
    // Nobody knows whether the program did one of these: the compiler broke over it (signal 11, or a fault with the code 101), or something of the server was in
    // the way. It is tried again, each time after a longer pause.
    failed(None, ended(11));
    failed(None, ended(101 << 8));
    failed(None, Came::Ended(End::NotKnown));
    failed(None, Came::NoTurn);
    failed(None, Came::NotMeasured);
    failed(Some(Word::Failed("the disk is full".to_string())), ended(0));
    failed(None, ended(9));
    failed(None, Came::Ended(End::ServerMemory));
    failed(None, Came::Ended(End::AllAppsCap { cap_mib: 1 }));
    failed(None, Came::Unneeded);
}

#[test]
fn a_last_word_is_read_as_it_was_written_without_what_would_spoil_the_log() {
    for word in [Word::Compiled, Word::Broken("it has no start".to_string()), Word::Failed("the disk is full".to_string())] {
        assert_eq!(Word::read(&word.line()), Some(word));
    }
    // A name from inside the program stands in the sentence.
    let long = Word::Broken(format!("no \n\u{1b}[2J{}", "x".repeat(10_000))).line();
    let Some(Word::Broken(why)) = Word::read(&long) else { panic!("{long}") };
    assert!(why.chars().count() == MOST_WHY && !why.contains(char::is_control), "{why}");
    assert_eq!(["", "text", "{}", "[1]", "{\"broken\":1}"].map(Word::read), [const { None }; 5]);
}
