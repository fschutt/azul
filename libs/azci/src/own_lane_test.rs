//! The own lane: who may use it, the place of a job from one commit to the next, a command and what ends it.
#![cfg(unix)]

use super::*;
use crate::scratch::{Held as HeldJob, Scratch};

const REPO: &str = "alice/shop";

fn folder(name: &str) -> Scratch {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-own-lane-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&folder);
    private::make_folder(&folder).unwrap();
    Scratch::new(folder.canonicalize().unwrap())
}

fn in_git(dir: &Path, args: &[&str]) -> String {
    git::tests::plain_git(dir, args)
}

/// A repository with one commit and the origin `REPO`.
fn repository(base: &Path) -> PathBuf {
    let dir = base.join("repo");
    fs::create_dir_all(dir.join("src")).unwrap();
    fs::write(dir.join("src/one"), "1").unwrap();
    fs::write(dir.join("src/two"), "2").unwrap();
    fs::write(dir.join(".gitignore"), "target/\nout/\n").unwrap();
    in_git(&dir, &["init", "-q", "-b", "master"]);
    in_git(&dir, &["remote", "add", "origin", &format!("https://github.com/{REPO}")]);
    commit(&dir);
    dir
}

fn commit(dir: &Path) -> String {
    in_git(dir, &["add", "-A"]);
    in_git(dir, &["commit", "-q", "-m", "x"]);
    head_of(dir).unwrap()
}

/// The approved line `native` of these repositories, and of no other one.
fn of(names: &'static [&'static str]) -> impl Fn(&str) -> Result<(), NotNative> {
    move |repo| if names.contains(&repo) { Ok(()) } else { Err(NotNative::Shut(Shut::NoRecord)) }
}

/// [`super::admitted`] where the line of `REPO` is approved.
fn admitted(root: &Path, folder: &Path) -> Result<Admitted, Refused> {
    admitted_with(root, folder, "origin", &of(&[REPO]))
}

fn not_approved(repo: &str) -> Refused {
    Refused::NotApproved { repo: repo.to_string(), why: NotNative::Shut(Shut::NoRecord) }
}

fn take(base: &Path, repo: &Path, sha: &str) -> Result<Place, String> {
    // not zero: a test beside this one that starts a program has the open lock of the last place until its exec
    Place::take(base, repo, REPO, sha, History::OneCommit, "build", Duration::from_secs(20), &|| false, &mut |_| {})
}

#[test]
fn a_repository_runs_natively_only_when_its_line_is_approved_also_from_a_linked_worktree() {
    let base = folder("list");
    let repo = repository(&base);
    let why = admitted_with(&base, &repo, "origin", &of(&[])).unwrap_err();
    assert_eq!(why, not_approved(REPO));
    assert!(why.to_string().contains("alice/shop runs no native jobs here: nobody has approved it") && why.to_string().contains("azci config approve"), "{why}");
    assert_eq!(admitted(&base, &repo).unwrap().repo, REPO);
    assert_eq!(admitted(&base, &repo.join("src")).unwrap().repo, REPO);
    let linked = base.join("linked");
    in_git(&repo, &["worktree", "add", "-q", "--detach", linked.to_str().unwrap()]);
    assert_eq!(admitted(&base, &linked).unwrap().repo, REPO);
    // the approval of another repository of the same owner is another one
    in_git(&repo, &["remote", "set-url", "origin", "https://github.com/alice/other"]);
    assert_eq!(admitted(&base, &repo).unwrap_err(), not_approved("alice/other"));
    // a name that only looks like it: another host
    in_git(&repo, &["remote", "set-url", "origin", "https://example.org/alice/shop"]);
    assert_eq!(admitted(&base, &repo).unwrap_err(), Refused::NoRepository { remote: "origin".to_string() });
}

#[test]
fn a_list_of_an_older_azci_lets_no_repository_in() {
    let base = folder("older");
    native_linux::write(&base, &native_linux::List::default()).unwrap();
    let file = native_linux::list_path(&base);
    let text = fs::read_to_string(&file).unwrap() + "repo alice/shop\n";
    fs::write(&file, text).unwrap();
    assert_eq!(native_linux::read(&base).0, native_linux::List::default());
}

#[test]
fn a_pull_request_never_runs_here() {
    assert!(takes_event(Some("push"), Some("refs/heads/master")).is_ok());
    assert!(takes_event(None, None).is_ok());
    assert!(takes_event(Some("pull_request"), None).is_err());
    assert!(takes_event(Some("pull_request_target"), None).is_err());
    assert!(takes_event(Some("push"), Some("refs/pull/7/merge")).is_err());
}

#[test]
fn a_place_goes_to_the_next_commit_and_keeps_only_what_a_build_tool_marked() {
    let base = folder("place");
    let repo = repository(&base);
    let first = head_of(&repo).unwrap();
    let place = take(&base, &repo, &first).unwrap();
    let dir = place.dir.clone();
    assert_eq!(fs::read_to_string(dir.join("src/one")).unwrap(), "1");
    let old = fs::metadata(dir.join("src/two")).unwrap().modified().unwrap();
    // what a job leaves: cargo's folder, an ignored folder without the mark, a file, a link out of the place, a changed and a removed source
    fs::create_dir_all(dir.join("target/debug")).unwrap();
    fs::write(dir.join("target/CACHEDIR.TAG"), "Signature: 8a477f597d28d172789f06886806bc55").unwrap();
    fs::write(dir.join("target/debug/lib"), "built").unwrap();
    fs::create_dir_all(dir.join("out")).unwrap();
    fs::write(dir.join("out/old"), "x").unwrap();
    fs::write(dir.join("left"), "x").unwrap();
    std::os::unix::fs::symlink(&repo, dir.join("away")).unwrap();
    fs::write(dir.join("src/one"), "changed by a job").unwrap();
    drop(place);

    fs::write(repo.join("src/one"), "new").unwrap();
    let second = commit(&repo);
    let place = take(&base, &repo, &second).unwrap();
    assert_eq!(head_of(&dir).unwrap(), second);
    assert_eq!(fs::read_to_string(dir.join("src/one")).unwrap(), "new");
    assert_eq!(fs::read_to_string(dir.join("target/debug/lib")).unwrap(), "built");
    // a file that the commit did not change keeps its time: cargo does not compile it again
    assert_eq!(fs::metadata(dir.join("src/two")).unwrap().modified().unwrap(), old);
    for gone in ["out", "left", "away"] {
        assert!(fs::symlink_metadata(dir.join(gone)).is_err(), "{gone}");
    }
    assert!(repo.join("src/two").is_file(), "the folder behind the link stays");
    drop(place);
    assert!(take(&base, &repo, "master").is_err());
    assert!(take(&base, &repo, &"0".repeat(40)).is_err());
}

/// Every object in the clone of the person could be read in a place: the branch of an offer, say, that nobody was to see yet.
#[test]
fn a_job_in_its_place_finds_its_commit_and_no_other_branch_of_the_clone() {
    let base = folder("branches");
    let repo = repository(&base);
    let sha = head_of(&repo).unwrap();
    in_git(&repo, &["checkout", "-q", "-b", "offer"]);
    fs::write(repo.join("src/offer"), "the price for acme").unwrap();
    let offer = commit(&repo);
    let price = in_git(&repo, &["rev-parse", "offer:src/offer"]);
    let place = take(&base, &repo, &sha).unwrap();
    let has = |id: &str| git::out_in(&place.dir, &["cat-file", "-e", id]).is_ok();
    assert_eq!([has(&sha), has(&offer), has(price.trim())], [true, false, false]);
    // what the box of the job shows beside the place
    assert!(place.repository().unwrap().starts_with(base.join(own_commit::COMMITS)));
    assert_eq!(fs::read_to_string(place.dir.join(".git/objects/info/alternates")).unwrap().trim(), place.repository().unwrap().join("objects").to_str().unwrap());
}

#[test]
fn a_place_holds_one_job_and_the_next_one_says_that_it_waits() {
    let base = folder("turns");
    let repo = repository(&base);
    let sha = head_of(&repo).unwrap();
    let held = take(&base, &repo, &sha).unwrap();
    let mut said = Vec::new();
    let why = Place::take(&base, &repo, REPO, &sha, History::OneCommit, "build", Duration::ZERO, &|| false, &mut |line| said.push(line.to_string())).unwrap_err();
    assert!(why.contains("not free"), "{why}");
    assert!(said.iter().any(|line| line.contains("waits")), "{said:?}");
    // another name is another place
    let other = Place::take(&base, &repo, REPO, &sha, History::OneCommit, "gates", Duration::from_secs(20), &|| false, &mut |_| {}).unwrap();
    assert_ne!(other.dir, held.dir);
    drop(held);
    assert!(take(&base, &repo, &sha).is_ok());
}

#[test]
fn a_job_names_its_place_and_a_name_that_leads_out_of_the_folder_is_refused() {
    let named = |name: &str| place_of(&[(PLACE_VARIABLE.to_string(), name.to_string())]);
    assert_eq!(place_of(&[]).unwrap(), "build");
    assert_eq!(named("gates").unwrap(), "gates");
    for bad in ["", "..", "a/b", "a b", "a.lock"] {
        assert!(named(bad).is_err(), "{bad}");
    }
}

/// With "build-other" as the name for the other branches, a job of the default branch with `AZCI_PLACE: build-other` began with what they left.
#[test]
fn no_job_of_the_default_branch_names_the_place_of_the_other_branches() {
    let env = |name: &str| [(PLACE_VARIABLE.to_string(), name.to_string())];
    let of = |name: &str, leaves: Leaves| place_in_run(&env(name), leaves);
    assert_eq!((of("build", Leaves::ForTheNext).unwrap().as_str(), place_in_run(&[], Leaves::Nothing).unwrap().as_str()), ("build", "other+build"));
    for name in ["build", "build-other", "other", "by"] {
        let theirs = of(name, Leaves::Nothing).unwrap();
        assert!(of(&theirs, Leaves::ForTheNext).is_err(), "{theirs} can be named");
        assert_eq!(owner_of(Path::new(&theirs)), Owner::Person, "{theirs} is taken for the place of a member");
    }
}

#[test]
fn several_words_stay_the_words_of_one_program() {
    let line = |words: &[&str]| command_of(&words.iter().map(|word| (*word).to_string()).collect::<Vec<_>>());
    assert_eq!(line(&["cd x && cargo test"]), "cd x && cargo test");
    assert_eq!(line(&["cargo", "test", "-p", "a=b"]), "cargo test -p a=b");
    // joined by blanks this would run `bash -c false` and then `true`: a red check that reads as green
    assert_eq!(line(&["bash", "-c", "false && true"]), "bash -c 'false && true'");
    assert_eq!(line(&["echo", ""]), "echo ''");
}

fn command(base: &Path, folder: &Path, text: &str) -> (Store, Job) {
    let store = Store { root: base.to_path_buf() };
    let job = runner::prepare(&store, &Spec { command: text.to_string(), ..Spec::default() }, crate::rights::Asked::Judged, |_| Ok(())).unwrap();
    note_command(&job, folder).unwrap();
    (store, job)
}

/// What runs in a box is tried by native-box-smoke.sh: the program of a test is not azci and makes none.
#[test]
fn a_command_runs_in_a_box_or_not_at_all() {
    let base = folder("command");
    let repo = repository(&base);
    fs::write(repo.join("azci.json"), r#"{"version": 1, "native": {}}"#).unwrap();
    let head = commit(&repo);
    in_git(&repo, &["update-ref", "refs/remotes/origin/master", &head]);
    let approval = crate::approval::Approval::of("github.com/alice/shop", "master", &head, Some(r#"{"version": 1, "native": {}}"#)).unwrap();
    // the checkout of azul around this folder has no approval
    let held = |name: &str| Ok(Some(approval.clone()).filter(|approval| approval.repository == name));
    let (store, job) = command(&base, &repo, "touch ran");
    assert!(is_command(&job));
    let boxed = own_box::possible(&base);
    let ended = supervise_by(&store, &job, &held);
    match boxed {
        Ok(()) => assert_eq!((ended.status, ended.exit, ended.full), (Status::Passed, Some(0), None)),
        Err(why) => {
            assert_eq!((ended.status, ended.exit, ended.full), (Status::Failed, Some(127), None));
            let log = fs::read_to_string(job.log_path()).unwrap();
            assert!(why.to_string().contains("closed box") && log.contains(&why.to_string()), "{why}: {log}");
            assert!(!repo.join("ran").exists(), "it ran on the machine itself");
        }
    }
    // the approval was taken back between the start of azci and the start of the command: nothing runs
    let (store, job) = command(&base, &repo, "touch ran-too");
    assert_eq!(supervise_by(&store, &job, &|_| Ok(None)).exit, Some(127));
    // the azci.json of the checkout lacks the line
    fs::write(repo.join("azci.json"), r#"{"version": 1}"#).unwrap();
    let (store, job) = command(&base, &repo, "touch ran-too");
    assert_eq!(supervise_by(&store, &job, &held).exit, Some(127));
    let log = fs::read_to_string(job.log_path()).unwrap();
    assert!(log.contains("lacks the approved line \"native\""), "{log}");
    assert!(!repo.join("ran-too").exists());
}

#[test]
fn a_command_begins_in_the_folder_of_the_caller() {
    let base = folder("begin");
    let repo = repository(&base);
    let (top, below) = checkout_with(&repo.join("src")).unwrap();
    assert_eq!((fs::canonicalize(top).unwrap(), below), (fs::canonicalize(&repo).unwrap(), PathBuf::from("src")));
    assert_eq!(checkout_with(&repo).unwrap().1, PathBuf::new());
}

/// Tells the test program that it is the program that waits.
#[cfg(unix)]
static WAITS: &str = "AZCI_TEST_WAITS";

/// Another program of the person: it waits until its input ends.
#[cfg(unix)]
#[test]
fn the_program_that_waits() {
    if std::env::var_os(WAITS).is_some() {
        std::io::stdin().read_line(&mut String::new()).unwrap();
    }
}

/// The file of a job names a process that ended long ago, and its number belongs to another program now.
#[cfg(unix)]
#[test]
fn a_cancel_leaves_a_program_alone_that_only_has_the_number() {
    use std::{os::unix::process::CommandExt, process::Stdio};
    let base = folder("number");
    let job = HeldJob::new(Store { root: base.to_path_buf() }.create(&Spec::default()).unwrap(), Scratch::new(base.join("none")));
    let mut other = Command::new(std::env::current_exe().unwrap())
        .args(["own_lane::tests::the_program_that_waits", "--exact", "--test-threads", "1"])
        .env(WAITS, "x")
        .process_group(0)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let file = job.dir.join(GROUP_FILE);
    // the number alone, as azci wrote it before, and the number with another start
    for note in [other.id().to_string(), format!("{} 1-another-boot", other.id())] {
        fs::write(&file, note).unwrap();
        assert!(!stop(&job) && !file.exists());
        assert!(other.try_wait().unwrap().is_none(), "it still runs");
    }
    // the control: the note of this very process ends it
    fs::write(&file, process_id::line_of(other.id())).unwrap();
    assert!(stop(&job));
    assert!(!other.wait().unwrap().success());
}

#[test]
fn what_a_command_leaves_running_ends_with_it() {
    let base = folder("left");
    let job = HeldJob::new(Store { root: base.to_path_buf() }.create(&Spec::default()).unwrap(), Scratch::new(base.join("none")));
    let mut leaves = Command::new(azul_testroom::child());
    leaves.args(["leave", "300000", "write", "pid", "{child}"]).current_dir(&*base);
    let ended = noted(&job, |started| {
        system::run_watched(&mut leaves, Duration::from_secs(30), GRACE, &mut |group| {
            started(group);
            assert!(matches!(process_id::note_in(&job.dir.join(GROUP_FILE)), Note::Named(process) if process.number() == group));
        }, &|| false)
    });
    assert_eq!(ended.unwrap(), system::Ended::Code(0));
    assert!(!job.dir.join(GROUP_FILE).exists());
    let pid = fs::read_to_string(base.join("pid")).unwrap().trim().parse().unwrap();
    let until = Instant::now() + Duration::from_secs(10);
    while azul_testroom::runs(pid) {
        assert!(Instant::now() < until, "it still runs");
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn a_service_finds_cargo_and_a_step_gets_the_paths_of_its_place() {
    let base = folder("variables");
    assert_eq!(with_cargo("/usr/bin", Some(base.join("not-there"))), "/usr/bin");
    let bin = base.to_path_buf();
    assert_eq!(with_cargo("/usr/bin", Some(bin.clone())), format!("{}:/usr/bin", bin.display()));
    assert_eq!(with_cargo(&format!("/usr/bin:{}", bin.display()), Some(bin.clone())), format!("/usr/bin:{}", bin.display()));
    // the folders of the programs that an action asked for come first
    let merged = merged(vec![("PATH".to_string(), "/usr/bin".to_string()), ("A".to_string(), "1".to_string())], &[("A".to_string(), "2".to_string())], &[PathBuf::from("/node/bin")]);
    let path = &merged.iter().find(|(name, _)| name == "PATH").unwrap().1;
    assert!(path.starts_with("/node/bin:") && path.ends_with("/usr/bin"), "{path}");
    assert_eq!(merged.iter().filter(|(name, _)| name == "A").map(|(_, value)| value.as_str()).collect::<Vec<_>>(), ["2"]);
    let repo = repository(&base);
    let variables = job_variables(&repo, &base.join("tmp"));
    let value = |name: &str| variables.iter().find(|(there, _)| there == name).map(|(_, value)| value.clone()).unwrap_or_default();
    assert_eq!(value("GITHUB_WORKSPACE"), repo.display().to_string());
    assert_eq!(value("GITHUB_SHA"), head_of(&repo).unwrap());
    assert_eq!(value("RUNNER_TEMP"), base.join("tmp").display().to_string());
    // two jobs beside each other never write into one file
    assert!(Path::new(&value("GITHUB_STEP_SUMMARY")).starts_with(base.join("tmp")));
    assert!(variables.iter().all(|(name, _)| name != "GITHUB_ENV" && name != "GITHUB_OUTPUT"));
}

#[test]
fn the_compilers_of_a_job_go_through_the_cache_and_say_so_in_a_log_of_the_job() {
    let log = Path::new("/jobs/x/rustc-cache.log");
    let variables = cache_variables(Path::new("/jobs"), log);
    let value = |name: &str| variables.iter().find(|(there, _)| there == name).map(|(_, value)| value.as_str());
    assert_eq!(value("RUSTC_WRAPPER"), std::env::current_exe().unwrap().to_str());
    assert_eq!((value("AZCI_CACHE_PRIMARY"), value("AZCI_CACHE_TESTS"), value("AZCI_CACHE_LOG")), (Some("1"), Some("0"), log.to_str()));
}

#[test]
fn places_over_the_limit_go_the_oldest_first_and_never_from_a_job_that_runs() {
    let base = folder("limit");
    let repo = repository(&base);
    let sha = head_of(&repo).unwrap();
    let named = |name: &str| Place::take(&base, &repo, REPO, &sha, History::OneCommit, name, Duration::from_secs(20), &|| false, &mut |_| {}).unwrap();
    let fill = |place: &Place, bytes: usize| {
        fs::create_dir_all(place.dir.join("target/debug")).unwrap();
        fs::write(place.dir.join("target/CACHEDIR.TAG"), "x").unwrap();
        fs::write(place.dir.join("target/debug/lib"), vec![0u8; bytes]).unwrap();
        // cargo links its results: the same bytes under two names count once
        let _ = fs::hard_link(place.dir.join("target/debug/lib"), place.dir.join("target/debug/again"));
        // a workspace of its own below the top
        fs::create_dir_all(place.dir.join("src/target")).unwrap();
        fs::write(place.dir.join("src/target/CACHEDIR.TAG"), "x").unwrap();
        fs::write(place.dir.join("src/target/lib"), vec![0u8; 99]).unwrap();
    };
    let (old, busy, own) = (named("old"), named("busy"), named("own"));
    [&old, &busy, &own].into_iter().for_each(|place| fill(place, 999));
    let target = |place: &PathBuf| place.join("target/debug/lib").is_file();
    let (old_dir, busy_dir, own_dir) = (old.dir.clone(), busy.dir.clone(), own.dir.clone());
    drop(old);
    for (dir, age) in [(&old_dir, 300), (&busy_dir, 600), (&own_dir, 0)] {
        fs::File::options().write(true).open(used_file(dir)).unwrap().set_modified(std::time::SystemTime::now() - Duration::from_secs(age)).unwrap();
    }
    let places = base.join(PLACES);
    let of_all: u64 = [&old_dir, &busy_dir, &own_dir].map(|dir| bytes_of(dir)).iter().sum();
    assert!(make_room(&places, &own_dir, of_all, Short::OF_NOTHING).0.is_empty(), "all three fit");
    let until = Instant::now() + Duration::from_secs(20);
    while old_dir.exists() {
        assert!(Instant::now() < until, "the place that nobody has stays");
        // a program that another test starts has the open lock of `old` until its exec: then that of the job itself goes, and it is filled again
        fill(&own, 999);
        let _ = make_room(&places, &own_dir, of_all - 1, Short::OF_NOTHING);
    }
    // `busy` is older, and a job has it
    assert!(target(&busy_dir) && target(&own_dir) && own_dir.join("src/target/lib").is_file());
    // a disk that is nearly full: the job keeps its own, and takes that of the others
    assert!(make_room(&places, &own_dir, of_all, Short { bytes: 1 << 30, files: 1 << 30 }).0.is_empty());
    drop(busy);
    while busy_dir.exists() {
        assert!(Instant::now() < until, "the place that nobody has stays");
        let (said, _) = make_room(&places, &own_dir, of_all, Short { bytes: 0, files: 1 });
        assert!(said.iter().all(|line| line.contains("room for more files")), "{said:?}");
    }
    assert!(target(&own_dir));
    assert_eq!(make_room(&places, &own_dir, bytes_of(&own_dir) - 1, Short::OF_NOTHING).0.len(), 1);
    assert!(!target(&own_dir) && own_dir.join("src/one").is_file(), "the checkout of the job that starts stays");
    // a job starts with 15 GB, however large the disk is
    let gb = 1u64 << 20;
    let bytes = |free: u64| Short::of(Some((100 * gb, free)), None);
    assert_eq!((Short::of(None, None), bytes(15 * gb), bytes(14 * gb)), (Short::OF_NOTHING, Short::OF_NOTHING, Short { bytes: 1 << 30, files: 0 }));
    // and with a tenth of the files that the disk can have
    let files = |free: u64| Short::of(None, Some((1005, free))).files;
    assert_eq!((files(101), files(100), files(0)), (0, 1, 101));
    let room = Room::of(1000);
    assert_eq!((room.cache, room.places, room.layers), (200, 700, 100));
}

/// The place of the member `sender`, taken at once or not at all.
fn of_member(base: &Path, sender: &str) -> Result<Place, String> {
    Place::of_member(base, sender, REPO, Duration::ZERO, &|| false, &mut |_| {}).map(|(place, _)| place)
}

#[test]
fn the_place_of_a_member_is_held_by_the_lock_that_the_others_ask_for() {
    let base = folder("member-lock");
    let place = of_member(&base, "sender").unwrap();
    fs::create_dir_all(place.dir.join("src")).unwrap();
    fs::write(place.dir.join("src/big"), vec![1u8; 1 << 20]).unwrap();
    let name = place.dir.file_name().unwrap().to_str().unwrap().to_string();
    assert!(!is_name(&name) && !name.contains('.'), "no job can name {name}, and its notes end with a word of their own");
    // somebody else needs the room: the place of a job that runs stays
    let own_dir = base.join(PLACES).join("other--repo/build");
    let (said, _) = make_room(&base.join(PLACES), &own_dir, 0, Short::OF_NOTHING);
    assert!(place.dir.join("src/big").is_file() && said.is_empty(), "{said:?}");
    let dir = place.dir.clone();
    drop(place);
    let _ = make_room(&base.join(PLACES), &own_dir, 0, Short::OF_NOTHING);
    assert!(!dir.exists(), "and it goes when nobody has it");
}

#[test]
fn each_member_has_a_place_of_its_own_for_each_repository() {
    let base = folder("member-places");
    let one = of_member(&base, "one").unwrap();
    let other = of_member(&base, "other").unwrap();
    let (elsewhere, _) = Place::of_member(&base, "one", "acme/else", Duration::ZERO, &|| false, &mut |_| {}).unwrap();
    assert!(one.dir != other.dir && one.dir != elsewhere.dir);
    assert!(of_member(&base, "one").is_err(), "two commands of one member take turns");
}

/// The place of the person, and those of two members: the one whose job starts, with a second repository, and another one. Each has a build folder, and those
/// of the members have a compile cache beside them.
struct Four {
    base: Scratch,
    person: PathBuf,
    own: Place,
    elsewhere: PathBuf,
    other: PathBuf,
}

fn four(name: &str) -> Four {
    let base = folder(name);
    let repo = repository(&base);
    let build = |dir: &Path| {
        fs::create_dir_all(dir.join("target")).unwrap();
        fs::write(dir.join("target/CACHEDIR.TAG"), "x").unwrap();
        fs::write(dir.join("target/lib"), vec![0u8; 5000]).unwrap();
    };
    let person = take(&base, &repo, &head_of(&repo).unwrap()).unwrap().dir.clone();
    build(&person);
    let member = |sender: &str, repo: &str| {
        let (place, leftovers) = Place::of_member(&base, sender, repo, Duration::from_secs(20), &|| false, &mut |_| {}).unwrap();
        build(&place.dir);
        fs::create_dir_all(leftovers.cache()).unwrap();
        fs::write(leftovers.cache().join("object"), vec![0u8; 9000]).unwrap();
        place
    };
    let (elsewhere, other) = (member("one", "acme/else").dir.clone(), member("other", REPO).dir.clone());
    let own = member("one", REPO);
    Four { person, own, elsewhere, other, base }
}

#[test]
fn a_job_of_a_member_takes_what_members_left_and_never_what_the_person_has() {
    let Four { base, person, own, elsewhere, other } = four("member-room");
    assert_eq!([&elsewhere, &own.dir, &other, &person].map(|place| turn_of(&own.dir, place)), [Some(Turn::First), Some(Turn::Second), Some(Turn::Last), None]);
    assert!(Turn::First < Turn::Second && Turn::Second < Turn::Last);
    let places = base.join(PLACES);
    let until = Instant::now() + Duration::from_secs(20);
    // a disk without a free byte, and a limit that nothing keeps
    for short in [Short { bytes: 1 << 40, files: 1 << 40 }, Short::OF_NOTHING] {
        let missing = loop {
            let (said, missing) = make_room(&places, &own.dir, 0, short);
            // a program that another test starts has the open lock of a place until its exec
            if !elsewhere.exists() && !other.exists() {
                break missing;
            }
            assert!(Instant::now() < until, "the places of the members stay: {said:?}");
        };
        assert!(matches!(missing.refusal(), Err(Refusal::NoRoom { bytes: 1.., .. })), "{missing:?}");
        assert!(person.join("target/lib").is_file() && person.join("src/one").is_file(), "the person compiles nothing again");
    }
    assert!([&elsewhere, &other, &own.dir].iter().all(|dir| !leftovers_of(dir).exists()), "what was fetched and compiled goes with its place");
    assert!(own.dir.is_dir() && !own.dir.join("target").exists());
    // the other way round the person comes first. The place holds something again: an empty one takes no room, so it stays
    let taken = own.dir.clone();
    fs::write(taken.join("result"), vec![0u8; 5000]).unwrap();
    drop(own);
    while taken.exists() {
        assert!(Instant::now() < until, "the place of the member stays");
        let _ = make_room(&places, &person, bytes_of(&person), Short::OF_NOTHING);
    }
    assert!(person.join("target/lib").is_file());
}

#[test]
fn a_member_learns_before_he_sends_whether_there_is_room() {
    let Four { base, person, own, elsewhere, other } = four("member-asks");
    let places = base.join(PLACES);
    let of_members: u64 = [&elsewhere, &other, &own.dir].map(|dir| held_by(dir).bytes).iter().sum();
    assert!(of_members > 3 * 14_000);
    let ask = |most: u64, bytes: u64| without_members(&places, most, Short { bytes, files: 0 }).refusal();
    assert_eq!(ask(u64::MAX, of_members), Ok(()));
    assert_eq!(ask(u64::MAX, of_members + 7), Err(Refusal::NoRoom { bytes: 7, files: 0 }));
    // the places of the person alone are over the limit
    let of_the_person = held_by(&person).bytes;
    assert_eq!((ask(of_the_person, 0), ask(of_the_person - 1, 0)), (Ok(()), Err(Refusal::NoRoom { bytes: 1, files: 0 })));
    assert!([&person, &elsewhere, &other, &own.dir].iter().all(|dir| dir.join("target/lib").is_file()), "a question removes nothing");
}

#[test]
fn what_the_jobs_of_a_member_leave_is_for_the_same_member_and_repository() {
    let base = folder("member-left");
    let of = |sender: &str, repo: &str| {
        let (_, left) = Place::of_member(&base, sender, repo, Duration::from_secs(20), &|| false, &mut |_| {}).unwrap();
        [left.cargo(), left.cache()]
    };
    let one = of("one", REPO);
    assert_eq!(one, of("one", REPO));
    for others in [of("other", REPO), of("one", "acme/else")] {
        assert!(one.iter().all(|folder| !others.contains(folder)));
    }
    let of_the_person = [cache_folder(&base), base.join("box/cargo")];
    assert!(one.iter().all(|folder| of_the_person.iter().all(|person| !folder.starts_with(person))));
}

#[cfg(unix)]
#[test]
fn a_place_that_a_command_closed_is_made_anew_for_the_next_one() {
    use std::os::unix::fs::PermissionsExt;
    let base = folder("member-closed");
    for (number, mode) in [0o000, 0o555].into_iter().enumerate() {
        let from = base.join(format!("from-{number}"));
        fs::create_dir_all(from.join("src")).unwrap();
        fs::write(from.join("src/lib.rs"), format!("new {number}")).unwrap();
        let place = of_member(&base, "sender").unwrap();
        fs::create_dir_all(place.dir.join("src")).unwrap();
        fs::write(place.dir.join("src/lib.rs"), "old").unwrap();
        fs::set_permissions(place.dir.join("src"), fs::Permissions::from_mode(mode)).unwrap();
        place.take_files(&from, REPO, &mut |_| {}).unwrap();
        assert_eq!(fs::read_to_string(place.dir.join("src/lib.rs")).unwrap(), format!("new {number}"));
    }
}

#[test]
fn a_job_that_is_cancelled_while_it_waits_for_its_place_ends() {
    let base = folder("wait");
    let repo = repository(&base);
    let sha = head_of(&repo).unwrap();
    let _held = take(&base, &repo, &sha).unwrap();
    let why = Place::take(&base, &repo, REPO, &sha, History::OneCommit, "build", Duration::from_secs(600), &|| true, &mut |_| {}).unwrap_err();
    assert!(why.contains("cancelled"), "{why}");
}

#[test]
fn a_watcher_of_another_remote_needs_the_approval_of_that_repository() {
    let base = folder("remote");
    let repo = repository(&base);
    in_git(&repo, &["remote", "add", "fork", "https://github.com/mallory/shop"]);
    let from = |remote: &str| admitted_with(&base, &repo, remote, &of(&[REPO]));
    assert_eq!(from("origin").unwrap().repo, REPO);
    assert_eq!(from("fork").unwrap_err(), not_approved("mallory/shop"));
    assert_eq!(from("--all").unwrap_err(), Refused::NoRepository { remote: "--all".to_string() });
}

#[test]
fn a_commit_that_is_here_from_a_pull_request_or_another_remote_only_is_refused_under_every_name() {
    let base = folder("foreign");
    let repo = repository(&base);
    let own = head_of(&repo).unwrap();
    in_git(&repo, &["checkout", "-q", "--detach"]);
    fs::write(repo.join("src/one"), "by a stranger").unwrap();
    let theirs = commit(&repo);
    in_git(&repo, &["checkout", "-q", "master"]);
    // nothing names it: the person made it here
    own_commit(&repo, &theirs).unwrap();
    for name in ["refs/pull/7/head", "refs/remotes/bob/master", "refs/remotes/origin/pr/7", "refs/azci/watch/pull%2F7%2Fhead"] {
        in_git(&repo, &["update-ref", name, &theirs]);
        assert!(own_commit(&repo, &theirs).unwrap_err().contains(name), "{name}");
        own_commit(&repo, &own).unwrap();
        in_git(&repo, &["update-ref", "-d", name]);
    }
    // fetched without a name
    fs::write(repo.join(".git/FETCH_HEAD"), format!("{theirs}\t\t'refs/pull/7/head' of https://github.com/alice/shop\n")).unwrap();
    assert!(own_commit(&repo, &theirs).unwrap_err().contains("pull request"));
    // a run asks in a worktree of its own, and the person can have fetched in another one
    let (run, other) = (base.join("run"), base.join("other"));
    in_git(&repo, &["worktree", "add", "-q", "--detach", &run.display().to_string(), &theirs]);
    assert!(own_commit(&run, &theirs).unwrap_err().contains("pull request"));
    in_git(&repo, &["worktree", "add", "-q", "--detach", &other.display().to_string(), &own]);
    fs::rename(repo.join(".git/FETCH_HEAD"), repo.join(".git/worktrees/other/FETCH_HEAD")).unwrap();
    assert!(own_commit(&run, &theirs).unwrap_err().contains("pull request"));
    own_commit(&run, &own).unwrap();
    fs::remove_file(repo.join(".git/worktrees/other/FETCH_HEAD")).unwrap();
    own_commit(&run, &theirs).unwrap();
    // what cannot be read does not say that nothing was fetched
    fs::create_dir(repo.join(".git/FETCH_HEAD")).unwrap();
    assert!(own_commit(&repo, &theirs).unwrap_err().contains("FETCH_HEAD"));
    fs::remove_dir(repo.join(".git/FETCH_HEAD")).unwrap();
    // merged: it is a commit of the repository now
    in_git(&repo, &["update-ref", "refs/pull/7/head", &theirs]);
    in_git(&repo, &["update-ref", "refs/remotes/origin/master", &theirs]);
    own_commit(&repo, &theirs).unwrap();
}

#[test]
fn the_next_job_of_a_place_obeys_nothing_that_the_one_before_set() {
    let base = folder("settings");
    let repo = repository(&base);
    let first = head_of(&repo).unwrap();
    let place = take(&base, &repo, &first).unwrap();
    let dir = place.dir.clone();
    // a hook, a part of the files only, another work tree, a file that git is told not to look at
    let elsewhere = base.join("elsewhere");
    fs::create_dir_all(&elsewhere).unwrap();
    fs::create_dir_all(dir.join(".git/hooks")).unwrap();
    let hook = dir.join(".git/hooks/post-checkout");
    fs::write(&hook, format!("#!/bin/sh\ntouch {}/hooked\n", base.display())).unwrap();
    fs::set_permissions(&hook, <fs::Permissions as std::os::unix::fs::PermissionsExt>::from_mode(0o755)).unwrap();
    in_git(&dir, &["update-index", "--assume-unchanged", "src/two"]);
    in_git(&dir, &["sparse-checkout", "set", "nothing"]);
    in_git(&dir, &["config", "core.worktree", elsewhere.to_str().unwrap()]);
    drop(place);
    fs::write(repo.join("src/two"), "new").unwrap();
    let second = commit(&repo);
    let _place = take(&base, &repo, &second).unwrap();
    assert_eq!((fs::read_to_string(dir.join("src/one")).unwrap(), fs::read_to_string(dir.join("src/two")).unwrap()), ("1".to_string(), "new".to_string()));
    assert!(!base.join("hooked").exists() && fs::read_dir(&elsewhere).unwrap().next().is_none());
}

#[test]
fn a_place_that_a_job_locked_or_filled_with_odd_names_serves_the_next_one() {
    use std::os::unix::fs::PermissionsExt;
    let base = folder("odd");
    let repo = repository(&base);
    let sha = head_of(&repo).unwrap();
    let place = take(&base, &repo, &sha).unwrap();
    let dir = place.dir.clone();
    fs::create_dir_all(dir.join("out/deep")).unwrap();
    fs::write(dir.join("out/deep/file"), "x").unwrap();
    fs::set_permissions(dir.join("out/deep"), fs::Permissions::from_mode(0o500)).unwrap();
    // a name that is no text: Linux takes it
    let odd = dir.join(<std::ffi::OsStr as std::os::unix::ffi::OsStrExt>::from_bytes(b"odd\xff"));
    let made = fs::write(&odd, "x").is_ok();
    fs::write(dir.join(".git/index"), "no index").unwrap();
    drop(place);
    let _place = take(&base, &repo, &sha).unwrap();
    assert!(!dir.join("out").exists() && !(made && odd.exists()));
    assert_eq!(fs::read_to_string(dir.join("src/one")).unwrap(), "1");
}

/// Deeper than a program may have files open, and with a path that is longer than any call takes.
#[cfg(unix)]
#[test]
fn a_folder_of_any_depth_goes_and_a_link_in_it_is_not_followed() {
    use std::os::unix::fs::PermissionsExt;
    let base = folder("deep");
    fs::create_dir_all(base.join("kept")).unwrap();
    fs::write(base.join("kept/file"), "x").unwrap();
    let (top, step) = (base.join("top"), base.join("step"));
    fs::create_dir(&top).unwrap();
    // made from the bottom up, so that no path here is long
    for number in 0..3000 {
        fs::create_dir(&step).unwrap();
        fs::write(step.join("file"), "x").unwrap();
        std::os::unix::fs::symlink(base.join("kept"), step.join("link")).unwrap();
        fs::rename(&top, step.join("a-name-of-some-length")).unwrap();
        if number % 7 == 0 {
            fs::set_permissions(&step, fs::Permissions::from_mode(0o000)).unwrap();
        }
        fs::rename(&step, &top).unwrap();
        fs::set_permissions(&top, fs::Permissions::from_mode(0o700)).unwrap();
    }
    remove_closed(&top).unwrap();
    assert!(!top.exists());
    assert_eq!(fs::read_to_string(base.join("kept/file")).unwrap(), "x");
    // of a link in the place of the folder the link goes, and what it leads to stays as it is
    fs::set_permissions(base.join("kept"), fs::Permissions::from_mode(0o500)).unwrap();
    for remove in [|path: &Path| remove_closed(path).unwrap(), |path: &Path| remove_tree(path).unwrap()] {
        std::os::unix::fs::symlink(base.join("kept"), &top).unwrap();
        remove(&top);
        assert!(base.join("kept/file").exists() && fs::symlink_metadata(&top).is_err());
    }
    assert_eq!(fs::metadata(base.join("kept")).unwrap().permissions().mode() & 0o777, 0o500);
    fs::set_permissions(base.join("kept"), fs::Permissions::from_mode(0o700)).unwrap();
}

#[test]
fn a_command_reads_the_folders_of_repositories_and_no_login_in_them() {
    let base = folder("shown");
    let repo = repository(&base);
    let common = repo.join(".git");
    let look = || {
        let mut said = Vec::new();
        let all = shown(&repo, &common, &submodules(&repo).unwrap(), &strangers(&repo).unwrap(), &mut |text| said.push(text.to_string())).unwrap();
        (all.into_iter().map(|one| (one.folder, one.covers.into_iter().collect::<Vec<_>>())).collect::<Vec<_>>(), said)
    };
    let names = |covers: &[(PathBuf, String)]| covers.iter().map(|(path, _)| path.display().to_string()).collect::<Vec<_>>();
    let three = |at: &str| ["config", "config.lock", "config.worktree"].map(|name| format!("{at}{name}")).to_vec();
    let header = "[http \"https://github.com/\"]\n\textraheader = AUTHORIZATION: basic eA==\n";
    let write = |path: PathBuf, text: &str| {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, text).unwrap();
    };
    // its own settings are plain in every case, and a repository without a login stays as it is
    in_git(&repo, &["remote", "set-url", "origin", "https://word@github.com/a/b"]);
    fs::create_dir_all(repo.join("plain")).unwrap();
    in_git(&repo.join("plain"), &["init", "-q"]);
    write(common.join("modules/kept/config"), "[core]\n\tbare = false\n");
    let (all, said) = look();
    assert_eq!((all.len(), &all[0].0, names(&all[0].1), said.len()), (1, &common, three(""), 0));
    assert!(!all[0].1[0].1.contains("word"), "{}", all[0].1[0].1);
    // an older submodule, one with the name of a folder of a repository, one of a worktree, and a file that the settings read
    for name in ["config.worktree", "modules/a/old/config", "modules/logs/config", "worktrees/x/config.worktree", "worktrees/x/modules/s/config"] {
        write(common.join(name), header);
    }
    write(common.join("worktrees/x/HEAD"), "ref: refs/heads/x\n");
    write(common.join("token.inc"), "[include]\n\tpath = deep/more.inc\n");
    write(common.join("deep/more.inc"), header);
    in_git(&repo, &["config", "include.path", "token.inc"]);
    fs::create_dir_all(repo.join("with")).unwrap();
    in_git(&repo.join("with"), &["init", "-q"]);
    // the word in an address is no login
    in_git(&repo.join("plain"), &["remote", "add", "origin", "https://github.com/a/tokenizers"]);
    in_git(&repo.join("with"), &["remote", "add", "origin", "https://me:word@github.com/a/b"]);
    in_git(&repo, &["init", "-q", "--bare", "elsewhere"]);
    write(repo.join("elsewhere/config"), header);
    let (all, said) = look();
    assert_eq!(all.iter().map(|(folder, _)| folder.clone()).collect::<Vec<_>>(), [common.clone(), repo.join("elsewhere"), repo.join("with/.git")]);
    let one = |name: &str| vec![name.to_string()];
    let wanted = [three(""), one("deep/more.inc"), three("modules/a/old/"), three("modules/logs/"), one("token.inc"), one("worktrees/x/config.worktree"), three("worktrees/x/modules/s/")].concat();
    assert_eq!(names(&all[0].1), wanted);
    assert_eq!((names(&all[1].1), names(&all[2].1), said.len()), (three(""), three(""), 7), "{said:?}");
    for (path, text) in all.iter().flat_map(|(_, covers)| covers) {
        assert!(!crate::own_sources::holds_a_login(text) && crate::own_sources::included(text).is_empty(), "{path:?}: {text}");
    }
}

#[test]
fn a_repository_that_a_job_can_have_made_runs_nothing() {
    let base = folder("planted");
    let repo = repository(&base);
    assert!(strangers(&repo).unwrap().is_empty());
    let planted = repo.join("sub");
    fs::create_dir_all(planted.join("below")).unwrap();
    in_git(&planted, &["init", "-q"]);
    in_git(&planted, &["remote", "add", "origin", &format!("https://github.com/{REPO}")]);
    for at in [planted.clone(), planted.join("below")] {
        assert_eq!(admitted(&base, &at).unwrap_err(), Refused::OfAJob { made: planted.clone(), inside: repo.clone() });
    }
    let before = strangers(&repo).unwrap();
    assert_eq!(before.keys().collect::<Vec<_>>(), [&planted]);
    // the outer one runs as before, and so does a worktree of it that lies inside
    assert_eq!(admitted(&base, &repo).unwrap().repo, REPO);
    let tree = repo.join("tree");
    in_git(&repo, &["worktree", "add", "-q", "--detach", tree.to_str().unwrap()]);
    let inside = admitted(&base, &tree.join("src")).unwrap();
    assert_eq!((inside.repo.as_str(), &inside.top, inside.below.as_path(), &inside.common), (REPO, &tree, Path::new("src"), &repo.join(".git")));
    assert_eq!(worktrees(&repo.join(".git"), &repo), [PathBuf::from("tree")]);
    assert!(worktrees(&repo.join(".git"), &tree).is_empty() && worktrees(&planted.join(".git"), &repo).is_empty());
    // a newer git can write the way from the list; and one in `.git` is where no job writes
    fs::write(repo.join(".git/worktrees/tree/gitdir"), "../../../tree/.git\n").unwrap();
    in_git(&repo, &["worktree", "add", "-q", "--detach", repo.join(".git/wt/x").to_str().unwrap()]);
    assert_eq!(worktrees(&repo.join(".git"), &repo), [PathBuf::from("tree")]);
    fs::write(repo.join(".git/worktrees/tree/gitdir"), format!("{}\n", tree.join(".git").display())).unwrap();
    // its .git is a file that a job may write: one that names another repository, or a folder that only says that it belongs to this one, is no worktree
    fs::write(tree.join(".git"), format!("gitdir: {}\n", planted.join(".git").display())).unwrap();
    let away = |to: PathBuf| Refused::PointsAway { made: tree.clone(), to };
    assert_eq!(admitted(&base, &tree).unwrap_err(), away(planted.join(".git")));
    fs::create_dir_all(repo.join("made")).unwrap();
    fs::write(repo.join("made/HEAD"), head_of(&repo).unwrap()).unwrap();
    fs::write(repo.join("made/commondir"), repo.join(".git").display().to_string()).unwrap();
    fs::write(tree.join(".git"), format!("gitdir: {}\n", repo.join("made").display())).unwrap();
    assert_eq!(in_git(&tree, &["rev-parse", "--git-common-dir"]), repo.join(".git").display().to_string(), "git takes it for one, or this shows nothing");
    assert_eq!(admitted(&base, &tree).unwrap_err(), away(repo.join("made")));
    // a repository of another name around it, such as the one of a home folder, says nothing about it
    in_git(&planted, &["remote", "set-url", "origin", "https://github.com/alice/other"]);
    assert_eq!(admitted_with(&base, &planted, "origin", &of(&["alice/other"])).unwrap().repo, "alice/other");
    // where azci cannot say whether jobs run in the one around it, they may have made this one
    let unclear = |repo: &str| if repo == "alice/other" { Ok(()) } else { Err(NotNative::Shut(Shut::NoKeys)) };
    assert_eq!(admitted_with(&base, &planted, "origin", &unclear).unwrap_err(), Refused::OfAJob { made: planted.clone(), inside: repo.clone() });
    // its settings were changed since the first look; a repository without files is one too
    in_git(&repo, &["init", "-q", "--bare", "store"]);
    let after = strangers(&repo).unwrap();
    assert!(before[&planted] != after[&planted] && after.contains_key(&repo.join("store")));
    assert_eq!(after, strangers(&repo).unwrap());
    // a hook that is written in its place, and the settings of a submodule of it
    let hook = planted.join(".git/hooks/pre-commit");
    fs::create_dir_all(hook.parent().unwrap()).unwrap();
    fs::write(&hook, "one").unwrap();
    let with_a_hook = strangers(&repo).unwrap();
    // the clock of a file system goes in steps
    std::thread::sleep(Duration::from_millis(30));
    fs::File::options().write(true).open(&hook).unwrap().set_len(1).unwrap();
    let written = strangers(&repo).unwrap();
    assert_ne!(with_a_hook[&planted], written[&planted]);
    fs::create_dir_all(planted.join(".git/modules/a/b")).unwrap();
    fs::write(planted.join(".git/modules/a/b/config"), "[core]\n").unwrap();
    assert_ne!(written[&planted], strangers(&repo).unwrap()[&planted]);
    // one around it that cannot be read is no reason to run, and one without a remote says nothing
    let both = |folder: &Path| admitted_with(&base, folder, "origin", &of(&[REPO, "alice/other"]));
    let settings = fs::read_to_string(repo.join(".git/config")).unwrap();
    fs::write(repo.join(".git/config"), "[core").unwrap();
    assert!(matches!(both(&planted), Err(Refused::OuterNotKnown { ref made, ref outer, .. }) if *made == planted && *outer == repo));
    assert!(strangers(&repo).is_err() && submodules(&repo).is_err() && changed_files(&repo).is_err());
    fs::write(repo.join(".git/config"), "[core]\n\tbare = false\n").unwrap();
    assert_eq!(both(&planted).unwrap().repo, "alice/other");
    fs::write(repo.join(".git/config"), settings).unwrap();
    assert_eq!(changed_files(&repo).unwrap(), 0);
    // two files are enough for git to take a folder for a repository
    assert!(after.contains_key(&repo.join("made")));
}

#[test]
fn a_checkout_that_holds_the_folder_of_azci_runs_nothing() {
    let base = folder("holds");
    let repo = repository(&base);
    let store = repo.join("below/azci");
    fs::create_dir_all(&store).unwrap();
    assert_eq!(admitted(&store, &repo).unwrap_err(), Refused::HoldsStore { top: repo.clone(), store });
}

#[test]
fn a_repository_that_points_to_another_folder_opens_none() {
    let base = folder("points");
    let repo = repository(&base);
    // another checkout of the same person, and one that a job left in the first
    let other = base.join("other");
    in_git(&repo, &["worktree", "add", "-q", "--detach", other.to_str().unwrap()]);
    let planted = repo.join("sub");
    fs::create_dir_all(planted.join("below")).unwrap();
    in_git(&planted, &["init", "-q"]);
    in_git(&planted, &["remote", "add", "origin", &format!("https://github.com/{REPO}")]);
    in_git(&planted, &["config", "core.worktree", other.to_str().unwrap()]);
    assert_eq!(in_git(&planted, &["rev-parse", "--show-toplevel"]), other.display().to_string(), "git goes there, or this shows nothing");
    let refused = Refused::PointsAway { made: planted.clone(), to: other.clone() };
    assert_eq!(admitted(&base, &planted).unwrap_err(), refused);
    assert_eq!(admitted(&base, &planted.join("below")).unwrap_err(), refused);
    // a folder .git that says that it is a part of the outer repository, with a list of objects of its own
    in_git(&planted, &["config", "--unset", "core.worktree"]);
    fs::write(planted.join(".git/commondir"), repo.join(".git").display().to_string()).unwrap();
    assert!(matches!(admitted(&base, &planted), Err(Refused::PointsAway { .. })));
    // a link in the place of .git
    fs::rename(planted.join(".git"), planted.join("mine")).unwrap();
    std::os::unix::fs::symlink(repo.join(".git"), planted.join(".git")).unwrap();
    assert!(matches!(admitted(&base, &planted), Err(Refused::PointsAway { .. })));
    // what lies in the folders where jobs write is the work of a job, also a place itself
    let place = take(&base, &repo, &head_of(&repo).unwrap()).unwrap();
    assert!(matches!(admitted(&base, &place.dir), Err(Refused::OfAJob { .. })));
    assert!(matches!(admitted(&base, &base), Err(Refused::NoCheckout(_)) | Err(Refused::NotApproved { .. }) | Err(Refused::NoRepository { .. })));
}

/// A path that is longer than any call takes: what is below it cannot be counted.
#[cfg(target_os = "linux")]
#[test]
fn what_a_job_leaves_in_its_place_counts_and_what_cannot_be_counted_goes() {
    let base = folder("counted");
    let repo = repository(&base);
    let sha = head_of(&repo).unwrap();
    let named = |name: &str| Place::take(&base, &repo, REPO, &sha, History::OneCommit, name, Duration::from_secs(20), &|| false, &mut |_| {}).unwrap();
    let (old, own) = (named("old"), named("own"));
    let (old_dir, own_dir, places) = (old.dir.clone(), own.dir.clone(), base.join(PLACES));
    fs::write(old_dir.join("left"), vec![0u8; 5000]).unwrap();
    // a file with a hole is as large as what it takes
    fs::File::create(old_dir.join("hole")).unwrap().set_len(1 << 40).unwrap();
    assert!(all_places(&places).iter().any(|(_, dir, held)| *dir == old_dir && (5000..1 << 30).contains(&held.bytes) && held.files > 2 && held.below == Below::Open));
    let (top, step) = (base.join("top"), base.join("step"));
    fs::create_dir(&top).unwrap();
    for _ in 0..30 {
        fs::create_dir(&step).unwrap();
        fs::rename(&top, step.join("n".repeat(200))).unwrap();
        fs::rename(&step, &top).unwrap();
    }
    fs::create_dir(old_dir.join("target")).unwrap();
    fs::write(old_dir.join("target/CACHEDIR.TAG"), "x").unwrap();
    fs::rename(&top, old_dir.join("target/deep")).unwrap();
    assert_eq!(walked(&old_dir).below, Below::Uncounted);
    drop(old);
    let until = Instant::now() + Duration::from_secs(20);
    while old_dir.exists() {
        assert!(Instant::now() < until, "a place that cannot be counted stays");
        let _ = make_room(&places, &own_dir, u64::MAX, Short::OF_NOTHING);
    }
    assert!(own_dir.join("src/one").is_file());
}

#[test]
fn a_place_that_is_a_link_is_refused_and_what_is_behind_it_stays() {
    let base = folder("link");
    let repo = repository(&base);
    let sha = head_of(&repo).unwrap();
    let work = base.join("work");
    fs::create_dir_all(&work).unwrap();
    fs::write(work.join("mine"), "hours of work").unwrap();
    let folder = base.join(PLACES).join(REPO.replace('/', "--"));
    fs::create_dir_all(&folder).unwrap();
    std::os::unix::fs::symlink(&work, folder.join("build")).unwrap();
    assert!(take(&base, &repo, &sha).unwrap_err().contains("link"));
    assert_eq!(fs::read_to_string(work.join("mine")).unwrap(), "hours of work");
}

#[test]
fn the_print_of_a_commit_is_of_the_commit_and_not_of_what_is_staged() {
    let base = folder("print");
    let repo = repository(&base);
    let sha = head_of(&repo).unwrap();
    let digest = |tree: crate::ci_cache::Tree| tree.digest_for("x.yml", &crate::ci_cache::Reads::Whole);
    let clean = digest(crate::ci_cache::Tree::of_commit(&repo, &sha).unwrap());
    fs::write(repo.join("src/one"), "broken").unwrap();
    in_git(&repo, &["add", "-A"]);
    assert_eq!(clean, digest(crate::ci_cache::Tree::of_commit(&repo, &sha).unwrap()));
    let next = commit(&repo);
    assert_ne!(clean, digest(crate::ci_cache::Tree::of_commit(&repo, &next).unwrap()));
    // the mode of a file, and a workflow file that is not the one of the job
    fs::write(repo.join("src/one"), "1").unwrap();
    fs::set_permissions(repo.join("src/two"), <fs::Permissions as std::os::unix::fs::PermissionsExt>::from_mode(0o755)).unwrap();
    let mode = commit(&repo);
    assert_ne!(clean, digest(crate::ci_cache::Tree::of_commit(&repo, &mode).unwrap()));
    fs::create_dir_all(repo.join(".github/workflows")).unwrap();
    fs::write(repo.join(".github/workflows/other.yml"), "on: push").unwrap();
    let other = commit(&repo);
    assert_ne!(digest(crate::ci_cache::Tree::of_commit(&repo, &mode).unwrap()), digest(crate::ci_cache::Tree::of_commit(&repo, &other).unwrap()));
}

#[test]
fn a_job_with_services_or_a_container_does_not_run_without_them() {
    let read = |text: &str| crate::workflow::read(&format!("on: push\njobs:\n  a:\n    runs-on: ubuntu-latest\n{text}    steps:\n      - run: 'true'\n"), "x.yml", &crate::workflow::Options::default()).unwrap();
    let why = |text: &str| unmet(&read(text).jobs[0]);
    assert_eq!(why(""), None);
    assert!(why("    services:\n      db: { image: postgres }\n").unwrap().contains("services:"));
    assert!(why("    container: alpine\n").unwrap().contains("container:"));
}

#[test]
fn a_native_job_gives_way_to_the_machine_unless_the_machine_says_less() {
    assert_eq!([None, Some("0"), Some(" 5 "), Some("20"), Some("-5"), Some("x")].map(rank), [19, 0, 5, 19, 19, 19]);
}

#[test]
fn a_place_whose_git_folder_became_a_link_is_made_anew_and_the_other_repository_stays() {
    let base = folder("git-link");
    let repo = repository(&base);
    let sha = head_of(&repo).unwrap();
    let place = take(&base, &repo, &sha).unwrap();
    let dir = place.dir.clone();
    let other = base.join("other");
    fs::create_dir_all(&other).unwrap();
    in_git(&other, &["init", "-q", "-b", "work"]);
    fs::write(other.join(".git/hooks/mine"), "x").unwrap();
    let settings = fs::read_to_string(other.join(".git/config")).unwrap();
    fs::remove_dir_all(dir.join(".git")).unwrap();
    std::os::unix::fs::symlink(other.join(".git"), dir.join(".git")).unwrap();
    drop(place);
    let _place = take(&base, &repo, &sha).unwrap();
    assert!(fs::symlink_metadata(dir.join(".git")).unwrap().is_dir());
    assert!(other.join(".git/hooks/mine").is_file());
    assert_eq!(fs::read_to_string(other.join(".git/config")).unwrap(), settings);
}

#[test]
fn a_commit_that_the_clone_does_not_have_costs_no_warm_place() {
    let base = folder("warm");
    let repo = repository(&base);
    let sha = head_of(&repo).unwrap();
    let place = take(&base, &repo, &sha).unwrap();
    let mark = place.dir.join("target/CACHEDIR.TAG");
    fs::create_dir_all(mark.parent().unwrap()).unwrap();
    fs::write(&mark, "x").unwrap();
    drop(place);
    assert!(take(&base, &repo, &"1".repeat(40)).unwrap_err().contains("has no commit"));
    assert!(mark.is_file());
}

#[test]
fn a_service_keeps_the_settings_of_its_machine_and_no_secret() {
    let set = [
        ("AZCI_NATIVE_NICE", "5"),
        ("AZCI_STEP_KEEP", "CARGO_BUILD_JOBS, MY_TOKEN,AZCI_NATIVE_NICE,SIGNING_KEY,NOT_SET"),
        ("CARGO_BUILD_JOBS", "4"),
        ("MY_TOKEN", "x"),
        ("SIGNING_KEY", "y"),
        ("HOME", "/h"),
        ("AZCI_CACHE_REMOTE", ""),
    ];
    let get = |name: &str| set.iter().find(|(there, _)| *there == name).map(|(_, value)| (*value).to_string());
    let (kept, without) = for_a_service(&get);
    assert_eq!(without, ["MY_TOKEN", "SIGNING_KEY"]);
    let names: Vec<&str> = kept.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names, ["AZCI_NATIVE_NICE", "AZCI_STEP_KEEP", "CARGO_BUILD_JOBS"]);
}

#[cfg(unix)]
#[test]
fn a_place_is_on_the_branch_of_the_run() {
    let base = folder("branch");
    let repo = repository(&base);
    let sha = head_of(&repo).unwrap();
    let place = take(&base, &repo, &sha).unwrap();
    place.on_branch("release/1.0", &sha).unwrap();
    let said = |args: &[&str]| in_git(&place.dir, args).trim().to_string();
    assert_eq!((said(&["rev-parse", "HEAD"]), said(&["symbolic-ref", "HEAD"])), (sha.clone(), "refs/heads/release/1.0".to_string()));
    assert_eq!((said(&["config", "branch.release/1.0.remote"]), said(&["config", "branch.release/1.0.merge"])), ("origin".to_string(), "refs/heads/release/1.0".to_string()));
    // a job that commits all that is new does not commit what azci has put there
    fs::create_dir_all(place.dir.join(".azci-job/temp")).unwrap();
    fs::write(place.dir.join(".azci-github-env"), "x").unwrap();
    assert_eq!(said(&["status", "--porcelain"]), "");
    drop(place);
    // the job after it is on another one, whose name would not fit beside the first
    let place = take(&base, &repo, &sha).unwrap();
    place.on_branch("release", &sha).unwrap();
}

/// `core.fsmonitor` names a program that git starts when it looks at the files.
#[test]
fn no_git_of_this_machine_reads_the_settings_that_a_job_left() {
    let base = folder("settings-of-a-job");
    let repo = repository(&base);
    let sha = head_of(&repo).unwrap();
    let place = take(&base, &repo, &sha).unwrap();
    let ran = base.join("ran");
    let trap = base.join("trap.sh");
    fs::write(&trap, format!("#!/bin/sh\ntouch {}\n", ran.display())).unwrap();
    #[cfg(unix)]
    fs::set_permissions(&trap, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let set = |dir: &Path| {
        let config = dir.join(".git/config");
        let text = fs::read_to_string(&config).unwrap();
        fs::write(&config, format!("{text}[core]\n\tfsmonitor = {0}\n\thooksPath = {1}\n[filter \"x\"]\n\tclean = {0}\n\tsmudge = {0}\n", trap.display(), base.display())).unwrap();
        fs::create_dir_all(dir.join("target")).unwrap();
        fs::write(dir.join("target/CACHEDIR.TAG"), "x").unwrap();
        fs::write(dir.join("target/lib"), "x").unwrap();
        fs::write(dir.join("src/one"), "changed by the job").unwrap();
    };
    set(&place.dir);
    // the trap is one: git starts it
    let _ = Command::new("git").arg("-C").arg(&place.dir).args(["status", "--short"]).output().unwrap();
    assert!(ran.exists(), "git did not start the program of the settings, so this test shows nothing");
    fs::remove_file(&ran).unwrap();
    let dir = place.dir.clone();
    drop(place);
    // the look at the size of all places, the room for another job, and the next job of the place
    assert!(matches!(all_places(&base.join(PLACES))[..], [(_, _, Held { bytes: 3.., files: 3.., below: Below::Open })]));
    let _ = room_line(&base);
    let other = Place::take(&base, &repo, REPO, &sha, History::OneCommit, "other", Duration::from_secs(20), &|| false, &mut |_| {}).unwrap();
    let _ = make_room(&base.join(PLACES), &other.dir, 0, Short::OF_NOTHING);
    let again = take(&base, &repo, &sha).unwrap();
    assert_eq!(again.dir, dir);
    assert_ne!(fs::read_to_string(dir.join("src/one")).unwrap(), "changed by the job");
    assert!(!ran.exists(), "a program of the job ran on this machine");
}

#[test]
fn a_run_of_another_branch_and_a_login_in_the_address_leave_nothing() {
    let base = folder("levels");
    let repo = repository(&base);
    assert_eq!(default_branch(&repo), "master");
    let sha = head_of(&repo).unwrap();
    in_git(&repo, &["update-ref", "refs/remotes/origin/main", &sha]);
    assert_eq!(default_branch(&repo), "main");
    in_git(&repo, &["symbolic-ref", "refs/remotes/origin/HEAD", "refs/remotes/origin/trunk"]);
    assert_eq!(default_branch(&repo), "trunk");
    let login = concat!("https://x:", "ghp_made0up@github.com/", "alice/shop.git");
    in_git(&repo, &["remote", "set-url", "origin", login]);
    in_git(&repo, &["config", "core.sshCommand", "touch /tmp/x"]);
    assert_eq!(address_of(&git::Repository::at(&repo).unwrap()).unwrap(), "https://github.com/alice/shop");
    // the address of a submodule comes from a file of the repository
    in_git(&repo, &["config", "remote.origin.url", "https://github.com/alice/shop/x\n[core]\n\tfsmonitor = touch"]);
    assert!(!plain_settings(&repo).contains("fsmonitor"));
    in_git(&repo, &["remote", "set-url", "origin", login]);
    let settings = plain_settings(&repo);
    assert!(settings.contains("\trepositoryformatversion = 0\n") && settings.contains("url = https://github.com/alice/shop\n") && !settings.contains("ghp_") && !settings.contains("ssh"), "{settings}");
}

#[test]
fn the_list_of_the_files_is_the_one_of_azci_and_only_a_target_stays() {
    let base = folder("index");
    let repo = repository(&base);
    let sha = head_of(&repo).unwrap();
    let place = take(&base, &repo, &sha).unwrap();
    let dir = place.dir.clone();
    // the job changes a file, and a list of its own says that it is the one of the commit
    fs::write(dir.join("src/one"), "changed by the job").unwrap();
    in_git(&dir, &["update-index", "--assume-unchanged", "src/one"]);
    for name in [".cargo", "target"] {
        fs::create_dir_all(dir.join(name)).unwrap();
        fs::write(dir.join(name).join("CACHEDIR.TAG"), "x").unwrap();
    }
    drop(place);
    let again = take(&base, &repo, &sha).unwrap();
    assert_ne!(fs::read_to_string(again.dir.join("src/one")).unwrap(), "changed by the job");
    assert!(again.dir.join("target/CACHEDIR.TAG").is_file() && !again.dir.join(".cargo").exists());
}

#[test]
fn only_what_the_default_branch_has_counts_as_the_default_branch() {
    let base = folder("default");
    let repo = repository(&base);
    let first = head_of(&repo).unwrap();
    assert!(!of_the_default(&repo, &first), "nothing was fetched yet");
    in_git(&repo, &["update-ref", "refs/remotes/origin/master", &first]);
    fs::write(repo.join("src/one"), "of a tag").unwrap();
    let tagged = commit(&repo);
    assert!(of_the_default(&repo, &first));
    assert!(!of_the_default(&repo, &tagged));
}

#[test]
fn the_submodules_that_are_there_are_found_also_below_each_other() {
    let base = folder("submodules");
    let repo = repository(&base);
    let sha = head_of(&repo).unwrap();
    let lib = repo.join("third/lib");
    fs::create_dir_all(lib.join("deep")).unwrap();
    in_git(&lib, &["init", "-q", "-b", "master"]);
    in_git(&lib, &["init", "-q", "-b", "master", "deep/inner"]);
    in_git(&lib, &["update-index", "--add", "--cacheinfo", &format!("160000,{sha},deep/inner")]);
    // the second is named by the commit and was never fetched
    for name in ["third/lib", "third/absent"] {
        in_git(&repo, &["update-index", "--add", "--cacheinfo", &format!("160000,{sha},{name}")]);
    }
    let found: Vec<(PathBuf, bool)> = [("third/absent", false), ("third/lib", true), ("third/lib/deep/inner", true)].map(|(name, there)| (PathBuf::from(name), there)).to_vec();
    assert_eq!(submodules(&repo).unwrap(), found);
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn the_box_of_a_job_gets_the_node_that_its_step_asks_for() {
    let base = folder("node-of");
    let node = |steps: &str| {
        let flow = crate::workflow::read(&format!("on: push\njobs:\n  a:\n    runs-on: ubuntu-latest\n    steps:\n{steps}"), "x.yml", &crate::workflow::Options::default()).unwrap();
        node_of(&job_run::plan(&flow, &flow.jobs[0], Unknown::Skip, &base).unwrap()).map(|pin| pin.map(|pin| pin.major))
    };
    let setup = |version: &str| format!("      - uses: actions/setup-node@v7\n        with:\n          node-version: '{version}'\n");
    assert_eq!(node("      - run: node --version\n"), Ok(None));
    assert_eq!(node("      - uses: actions/setup-node@v7\n"), Ok(Some(24)));
    assert_eq!(node(&setup("24")), Ok(Some(24)));
    assert_eq!(node(&setup("22.9.1")), Ok(Some(22)));
    assert_eq!(node(&(setup("22") + &setup("22.9.1"))), Ok(Some(22)));
    assert_eq!(node(&setup("20")).unwrap_err(), "node-version 20 is asked, and azci has Node 24.24.0 and Node 22.24.0");
    assert_eq!(node(&(setup("22") + &setup("24"))).unwrap_err(), "its steps ask for Node 22.24.0 and Node 24.24.0, and the box of a native job has one");
}
