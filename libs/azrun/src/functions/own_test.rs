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
    let Runtime::OfTheSite { module, called } = &set.runtime else { panic!("{set:?}") };
    sandboxes.own_of(set, module, called).unwrap()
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
        assert_eq!(host.walls.read, [set.tree.as_path(), Path::new("/proc")]);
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
    sandboxes.over("a.test", 1);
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

#[test]
fn a_program_that_is_too_large_is_not_even_read() {
    let dir = Scratch::new("own");
    let set = version(&dir, "a.test", 1);
    let sandboxes = sandboxes(&dir, Caps::default()).with_limits(ProgramLimits { file_bytes: 10, ..ProgramLimits::default() });
    let Err(why) = own(&sandboxes, &set).host(&sandboxes) else { panic!("it has a host") };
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
    // The compiler broke over it: signal 11, or a fault with the code 101.
    broken(None, ended(11));
    broken(None, ended(101 << 8));
    // None of these is the fault of the program.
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
