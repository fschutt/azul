use std::time::Instant;

use super::*;
use crate::scratch::{Held, Scratch};

const MINUTE: u64 = 60_000;
const DAY: u64 = 86_400_000;
/// A time of the tests, in milliseconds: every job of a test ends around it.
const T: u64 = 1_700_000_000_000;

fn store(name: &str) -> Held<Store> {
    let root = Scratch::new(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/azci-tests").join(format!("logkeep-{name}-{}-{}", std::process::id(), now_ms())));
    Held::new(Store { root: root.to_path_buf() }, root)
}

/// A job that runs `command`, ended with `status` at `ended_ms`, with the log `log`.
fn job_of(store: &Store, command: &str, status: Status, log: &str, ended_ms: u64) -> Job {
    let job = store.create(&Spec { command: command.to_string(), ..Spec::default() }).expect("a job");
    fs::write(job.log_path(), log).expect("a log");
    job.write_state(&State { ended_ms, ..State::new(status) }).expect("its state");
    job
}

fn job(store: &Store, status: Status, log: &str, ended_ms: u64) -> Job {
    job_of(store, "echo hello", status, log, ended_ms)
}

fn defaults() -> Policy {
    Policy::of(&Settings::default()).0
}

fn has_log(job: &Job) -> bool {
    job.log_path().is_file()
}

/// The policy that keeps a copy of the logs in `folder`.
fn kept_in(folder: Folder, stream: Stream) -> Policy {
    Policy { location: Some(folder), stream, ..defaults() }
}

/// Waits until `done` holds, at most ten seconds.
fn until(done: impl Fn() -> bool) -> bool {
    let began = Instant::now();
    while began.elapsed() < Duration::from_secs(10) {
        if done() {
            return true;
        }
        thread::sleep(Duration::from_millis(20));
    }
    done()
}

#[test]
fn the_policy_has_the_defaults_of_the_table_and_brings_values_into_range() {
    let (policy, notes) = Policy::of(&Settings::default());
    assert_eq!((policy.passed_ms, policy.failed_ms), (10 * MINUTE, 7 * DAY));
    assert_eq!((policy.location.clone(), policy.stream, policy.shorten), (None, Stream::All, 0));
    assert_eq!(policy.kinds, vec![Class::Generator, Class::Builder, Class::Runner, Class::Publisher]);
    assert_eq!(policy.important, vec!["error", "FAILED", "panicked"]);
    assert!(notes.is_empty(), "{notes:?}");
    let file = settings::parse(
        "[storage]\nlocation = \"drive:ci-logs\"\n[logs]\npassed_minutes = 99999999\nfailed_days = 5000\nstream = \"failed\"\nstream_kinds = [\"runner\", \"builder\"]\nimportant = [\"warning\"]\nshorten = 2000000\n",
        "ci.toml",
    );
    let (policy, notes) = Policy::of(&file);
    assert_eq!((policy.passed_ms, policy.failed_ms), (MOST_PASSED_MINUTES * MINUTE, MOST_FAILED_DAYS * DAY));
    assert_eq!(policy.shorten, MOST_SHORTEN);
    assert_eq!(policy.stream, Stream::Failed);
    assert_eq!(policy.kinds, vec![Class::Builder, Class::Runner], "the classes keep the order of the table");
    assert_eq!(policy.important, vec!["error", "FAILED", "panicked", "warning"], "the three built-in words stay in every setting");
    assert_eq!(policy.location.as_ref().map(Folder::name).as_deref(), Some("drive:ci-logs"));
    assert_eq!(notes.len(), 3, "{notes:?}");
    assert!(notes[0].contains("[logs] passed_minutes 99999999 is over the most, 5256000"), "{notes:?}");
    assert!(notes[1].contains("[logs] failed_days 5000 is over the most, 3650"), "{notes:?}");
    assert!(notes[2].contains("[logs] shorten 2000000 is over the most, 1000000"), "{notes:?}");
}

#[test]
fn the_log_of_a_passed_job_goes_after_ten_minutes_and_the_log_of_a_failed_job_after_seven_days() {
    let store = store("ages");
    let passed = job(&store, Status::Passed, "all fine\n", T);
    let failed = job(&store, Status::Failed, "it broke\n", T);
    let cancelled = job(&store, Status::Cancelled, "stopped\n", T);
    let silent = job(&store, Status::Passed, "", T);
    let policy = defaults();
    assert_eq!(sweep(&store, &policy, T + 10 * MINUTE, 0), Aged::default(), "ten minutes after the end the log is there");
    let aged = sweep(&store, &policy, T + 10 * MINUTE + 1, 0);
    assert_eq!(aged, Aged { passed: 1, failed: 0, bytes: 9 });
    assert!(!has_log(&passed) && has_log(&failed) && has_log(&cancelled));
    assert!(has_log(&silent), "an empty log is left as it is");
    assert_eq!(passed.log_removed().as_deref(), Some("the log of a passed job stays 10 minutes ([logs] passed_minutes of ci.toml)"));
    assert_eq!(passed.state().status, Status::Passed, "the state of the job stays");
    assert!(!passed.dir.join("log.times").exists());
    assert_eq!(sweep(&store, &policy, T + 7 * DAY, 0), Aged::default());
    let aged = sweep(&store, &policy, T + 7 * DAY + 1, 0);
    assert_eq!(aged, Aged { passed: 0, failed: 2, bytes: 17 });
    assert!(!has_log(&failed) && !has_log(&cancelled));
    assert_eq!(failed.log_removed().as_deref(), Some("the log of a failed job stays 7 days ([logs] failed_days of ci.toml)"));
}

#[test]
fn a_log_that_was_there_before_the_first_start_counts_from_that_start() {
    let store = store("update");
    let passed = job(&store, Status::Passed, "old and fine\n", T - DAY);
    let failed = job(&store, Status::Failed, "old and broken\n", T - 30 * DAY);
    let read = job(&store, Status::Passed, "old and read\n", T - DAY);
    read.pin();
    let policy = defaults();
    // the line of the first start: the counts and the dates, the log that a person read left out
    let line = first_notice(&store, &policy, T).expect("a line");
    assert_eq!(line, format!("1 log of passed jobs stays until {}, 1 log of failed jobs stays until {} ([logs] of ci.toml)", iso_time(T + 10 * MINUTE), iso_time(T + 7 * DAY)));
    assert!(line.contains("until 2023-11-14T22:23:20Z") && line.contains("until 2023-11-21T22:13:20Z"), "{line}");
    assert_eq!(sweep(&store, &policy, T, T), Aged::default(), "the first start removes zero logs");
    assert_eq!(sweep(&store, &policy, T + 10 * MINUTE, T), Aged::default());
    assert_eq!(sweep(&store, &policy, T + 10 * MINUTE + 1, T), Aged { passed: 1, failed: 0, bytes: 13 });
    assert!(!has_log(&passed) && has_log(&failed) && has_log(&read));
    assert_eq!(sweep(&store, &policy, T + 7 * DAY, T), Aged::default());
    assert_eq!(sweep(&store, &policy, T + 7 * DAY + 1, T), Aged { passed: 0, failed: 1, bytes: 15 });
    assert!(!has_log(&failed));
    assert!(has_log(&read), "a log that a person read stays past every time");
    // two logs of one kind are told as two; a folder with zero logs has zero lines
    let more = store_with_two_passed();
    let line = first_notice(&more, &policy, T).expect("a line");
    assert_eq!(line, format!("2 logs of passed jobs stay until {} ([logs] of ci.toml)", iso_time(T + 10 * MINUTE)));
    assert_eq!(first_notice(&self::store("update-empty"), &policy, T), None);
}

fn store_with_two_passed() -> Held<Store> {
    let store = store("update-two");
    job(&store, Status::Passed, "one\n", T - DAY);
    job(&store, Status::Passed, "two\n", T - 2 * DAY);
    store
}

#[test]
fn the_first_start_is_noted_once() {
    let store = store("since");
    fs::create_dir_all(&store.root).expect("a folder");
    assert_eq!(kept_since(&store, T), (T, true));
    assert_eq!(kept_since(&store, T + DAY), (T, false), "a second start reads the time of the first");
    assert_eq!(fs::read_to_string(store.root.join(SINCE)).expect("the note").trim(), T.to_string());
    // a folder that cannot be written counts from every start and tells nothing
    let missing = self::store("since-missing");
    assert_eq!(kept_since(&missing, T), (T, false));
}

#[test]
fn a_pin_is_one_file_and_the_first_stays() {
    let store = store("pin");
    let one = job(&store, Status::Passed, "read me\n", T);
    assert!(!one.pinned());
    one.pin();
    assert!(one.pinned());
    fs::write(one.dir.join("pinned"), "42").expect("an older pin");
    one.pin();
    assert_eq!(fs::read_to_string(one.dir.join("pinned")).expect("the pin"), "42");
    assert_eq!(sweep(&store, &defaults(), T + 3650 * DAY, 0), Aged::default());
    assert!(has_log(&one));
}

#[test]
fn a_job_that_goes_on_keeps_its_log_and_a_silent_one_has_ended_with_its_last_beat() {
    let store = store("running");
    let now = now_ms();
    let running = job(&store, Status::Running, "so far\n", 0);
    running.beat();
    let silent = job(&store, Status::Running, "then silence\n", 0);
    let last = now - crate::retention::LOST_FOR_MS - 1000;
    fs::write(silent.dir.join("alive"), last.to_string()).expect("an old beat");
    assert_eq!(ended_at(&running, now), None);
    assert_eq!(ended_at(&silent, now), Some((true, last)), "a job with a beat older than half an hour counts as lost at that beat");
    let done = job(&store, Status::Passed, "done\n", 0);
    assert_eq!(ended_at(&done, now).map(|(failed, _)| failed), Some(false));
    // every log is past its time under this policy: the one of the job that goes on stays
    let at_once = Policy { passed_ms: 0, failed_ms: 0, ..defaults() };
    let aged = sweep(&store, &at_once, now + MINUTE, 0);
    assert_eq!((aged.passed, aged.failed), (1, 1));
    assert!(has_log(&running) && !has_log(&silent) && !has_log(&done));
}

#[test]
fn the_class_of_a_command_is_the_highest_of_its_programs() {
    assert_eq!(class_of("cargo check --workspace"), Some(Class::Generator));
    assert_eq!(class_of("cargo build --release -p azul-dll"), Some(Class::Builder));
    assert_eq!(class_of("cargo build --release -p azul-dll\ncargo test -p azul-core"), Some(Class::Runner));
    assert_eq!(class_of("cargo test -p azul-core && cargo publish -p azul-css"), Some(Class::Publisher));
    assert_eq!(class_of("echo hello"), None, "a command that starts zero programs has zero classes");
    assert_eq!(class_of("cargo build && some-program-of-mine"), None, "one program that cannot be classed leaves the command unclassed");
}

#[test]
fn the_settings_say_which_logs_go_to_the_storage_location() {
    let folder = Folder::Disk(std::path::PathBuf::from("/var/ci-logs"));
    let all = kept_in(folder.clone(), Stream::All);
    assert!(all.streams("cargo build") && all.streams("echo hello"));
    assert!(!defaults().streams("cargo build"), "zero logs leave a machine that names zero locations");
    assert!(!kept_in(folder.clone(), Stream::None).streams("cargo build"));
    let publishers = Policy { kinds: vec![Class::Publisher], ..kept_in(folder, Stream::All) };
    assert!(publishers.streams("cargo publish -p azul-css"));
    assert!(!publishers.streams("cargo build"));
    assert!(publishers.streams("some-program-of-mine"), "a command whose class cannot be read counts for every list");
}

#[test]
fn a_log_goes_to_a_folder_and_comes_back() {
    let store = store("folder");
    let kept = store.root.join("kept");
    let folder = Folder::Disk(kept.clone());
    let failed = job(&store, Status::Failed, "one\ntwo\n", T);
    assert!(!holds(&failed));
    assert_eq!(put(&store, &failed, &folder), Ok(8));
    let there = kept.join(format!("logs/{}.log", failed.code));
    assert_eq!(fs::read_to_string(&there).expect("the copy"), "one\ntwo\n");
    assert!(holds(&failed));
    // a log that grew since the put is held again after the next put
    fs::write(failed.log_path(), "one\ntwo\nthree\n").expect("a longer log");
    assert!(!holds(&failed));
    assert_eq!(put(&store, &failed, &folder), Ok(14));
    assert!(holds(&failed));
    // a log that the location holds leaves this folder with the time of a passed log, also the log of a failed job
    let policy = kept_in(folder.clone(), Stream::All);
    assert_eq!(sweep(&store, &policy, T + 10 * MINUTE, 0), Aged::default());
    assert_eq!(sweep(&store, &policy, T + 10 * MINUTE + 1, 0), Aged { passed: 0, failed: 1, bytes: 14 });
    assert_eq!(failed.log_removed().as_deref(), Some("the storage location holds the log ([storage] location of ci.toml)"));
    assert!(holds(&failed), "the copy is the log now");
    fetch(&store, &failed, &folder).expect("the log comes back");
    assert_eq!(fs::read_to_string(failed.log_path()).expect("the log"), "one\ntwo\nthree\n");
    assert_eq!(failed.log_removed(), None);
    assert!(there.is_file(), "the copy of a folder stays where it is");
    // a location that lost the log says so
    fs::remove_file(failed.log_path()).expect("the log goes");
    fs::remove_file(&there).expect("the copy goes");
    let why = fetch(&store, &failed, &folder).expect_err("a message");
    assert!(why.ends_with(&format!("holds no log of job {}", failed.code)), "{why}");
}

#[test]
fn a_log_that_is_asked_for_comes_back_or_the_answer_says_why_it_is_gone() {
    let store = store("ask");
    let kept = store.root.join("kept");
    let here = job(&store, Status::Passed, "here\n", T);
    assert_eq!(bring_back(&store, &here), Ok(()), "a log that is in its folder is left as it is");
    // without a storage location a removed log is gone, and the answer names the rule that took it
    let gone = job(&store, Status::Passed, "gone\n", T);
    sweep(&store, &Policy { passed_ms: 0, ..defaults() }, T + 1, 0);
    assert!(!has_log(&gone) && !has_log(&here));
    let why = bring_back(&store, &gone).expect_err("a message");
    assert_eq!(why, format!("job {} has no log here: the log of a passed job stays 0 minutes ([logs] passed_minutes of ci.toml)", gone.code));
    // with a storage location in ci.toml the log that went there comes back
    fs::write(store.root.join("ci.toml"), format!("[storage]\nlocation = \"{}\"\n", kept.display())).expect("settings");
    let stored = job(&store, Status::Failed, "stored\n", T);
    let policy = Policy::load(&store).0;
    assert_eq!(policy.location, Some(Folder::Disk(kept.clone())), "the location of ci.toml is read");
    Streamer::with(&store, &stored, policy.clone(), Duration::from_secs(3600)).finish(&stored, true, Printed::NotKnown, |_| Ok(())).expect("the end of the job");
    sweep(&store, &policy, T + DAY, 0);
    assert!(!has_log(&stored));
    assert_eq!(bring_back(&store, &stored), Ok(()));
    assert_eq!(fs::read_to_string(stored.log_path()).expect("the log"), "stored\n");
    // the log that was gone before the location was named stays gone
    assert!(bring_back(&store, &gone).is_err());
}

#[cfg(unix)]
#[test]
fn a_log_goes_to_a_drive_through_azdrive_and_comes_back() {
    let store = store("drive");
    fs::create_dir_all(&store.root).expect("a folder");
    // takes `get <remote> <file> ...` and `put <file> <remote> ...`, like azdrive; a file that the drive lacks ends with 66
    let script = store.root.join("azdrive.sh");
    fs::write(
        &script,
        "bucket=\"$(dirname \"$0\")/bucket\"\n\
         case \"$1\" in\n\
         put) mkdir -p \"$(dirname \"$bucket/$3\")\" && cp \"$2\" \"$bucket/$3\" ;;\n\
         get) test -f \"$bucket/$2\" || exit 66; cp \"$bucket/$2\" \"$3\" ;;\n\
         *) exit 2 ;;\n\
         esac\n",
    )
    .expect("a stand-in for azdrive");
    let drive = Folder::Drive { program: vec!["sh".to_string(), script.display().to_string()], folder: "team/ci".to_string() };
    let one = job(&store, Status::Passed, "from the drive\n", T);
    assert_eq!(put(&store, &one, &drive), Ok(15));
    assert!(store.root.join(format!("bucket/team/ci/logs/{}.log", one.code)).is_file());
    sweep(&store, &kept_in(drive.clone(), Stream::All), T + DAY, 0);
    assert!(!has_log(&one));
    fetch(&store, &one, &drive).expect("the log comes back");
    assert_eq!(fs::read_to_string(one.log_path()).expect("the log"), "from the drive\n");
    assert!(fs::read_dir(store.root.join("log-fetch")).expect("the folder of the downloads").next().is_none(), "the download is moved into the folder of the job");
    let other = job(&store, Status::Passed, "never put\n", T);
    fs::remove_file(other.log_path()).expect("the log goes");
    let why = fetch(&store, &other, &drive).expect_err("a message");
    assert_eq!(why, format!("drive:team/ci holds no log of job {}", other.code));
}

#[test]
fn the_streamer_puts_a_growing_log_while_the_job_runs_and_the_whole_log_at_its_end() {
    let store = store("stream");
    let kept = store.root.join("kept");
    let folder = Folder::Disk(kept.clone());
    let running = job(&store, Status::Running, "first\n", 0);
    let there = kept.join(format!("logs/{}.log", running.code));
    let stream = Streamer::with(&store, &running, kept_in(folder.clone(), Stream::All), Duration::from_millis(60));
    assert!(until(|| fs::read_to_string(&there).is_ok_and(|text| text == "first\n")), "the log is in the location while the job runs");
    fs::write(running.log_path(), "first\nsecond\n").expect("a longer log");
    assert!(until(|| fs::read_to_string(&there).is_ok_and(|text| text == "first\nsecond\n")), "a log that grew goes again");
    fs::write(running.log_path(), "first\nsecond\nlast\n").expect("the whole log");
    let mut ended = false;
    stream.finish(&running, false, Printed::NotKnown, |_| {
        ended = true;
        Ok(())
    })
    .expect("the end of the job");
    assert!(ended, "the end of the job is recorded");
    assert_eq!(fs::read_to_string(&there).expect("the copy"), "first\nsecond\nlast\n");
    assert!(holds(&running));
    // an end that cannot be recorded is the error of the job
    let other = job(&store, Status::Running, "x\n", 0);
    let why = Streamer::with(&store, &other, defaults(), Duration::from_secs(3600)).finish(&other, true, Printed::NotKnown, |_| Err("the disk is full".to_string())).expect_err("an error");
    assert_eq!(why, "the disk is full");
}

#[test]
fn stream_failed_puts_the_log_of_a_failed_job_once_and_stream_none_puts_zero_logs() {
    let store = store("stream-failed");
    let kept = store.root.join("kept");
    let copy = |job: &Job| kept.join(format!("logs/{}.log", job.code));
    let policy = kept_in(Folder::Disk(kept.clone()), Stream::Failed);
    let passed = job(&store, Status::Passed, "fine\n", T);
    Streamer::with(&store, &passed, policy.clone(), Duration::from_millis(20)).finish(&passed, false, Printed::NotKnown, |_| Ok(())).expect("the end");
    assert!(!copy(&passed).exists());
    let failed = job(&store, Status::Failed, "broken\n", T);
    let stream = Streamer::with(&store, &failed, policy, Duration::from_millis(20));
    thread::sleep(Duration::from_millis(200));
    assert!(!copy(&failed).exists(), "while the job runs its result is open, so the log waits");
    stream.finish(&failed, true, Printed::NotKnown, |_| Ok(())).expect("the end");
    assert_eq!(fs::read_to_string(copy(&failed)).expect("the copy"), "broken\n");
    let quiet = job(&store, Status::Failed, "stays here\n", T);
    Streamer::with(&store, &quiet, kept_in(Folder::Disk(kept.clone()), Stream::None), Duration::from_millis(20)).finish(&quiet, true, Printed::NotKnown, |_| Ok(())).expect("the end");
    assert!(!copy(&quiet).exists());
    // the classes of the list: the log of a build stays here, the log of a release goes
    let publishers = Policy { kinds: vec![Class::Publisher], ..kept_in(Folder::Disk(kept.clone()), Stream::All) };
    let build = job_of(&store, "cargo build", Status::Failed, "build\n", T);
    Streamer::with(&store, &build, publishers.clone(), Duration::from_millis(20)).finish(&build, true, Printed::NotKnown, |_| Ok(())).expect("the end");
    assert!(!copy(&build).exists());
    let release = job_of(&store, "cargo publish -p azul-css", Status::Passed, "release\n", T);
    Streamer::with(&store, &release, publishers, Duration::from_millis(20)).finish(&release, false, Printed::NotKnown, |_| Ok(())).expect("the end");
    assert!(copy(&release).is_file());
}

#[test]
fn a_copy_that_fails_is_a_line_of_the_log() {
    let store = store("stream-refused");
    // the location is a file, so a folder below it cannot be made
    fs::create_dir_all(&store.root).expect("a folder");
    let blocked = store.root.join("a-file");
    fs::write(&blocked, "x").expect("a file");
    let one = job(&store, Status::Failed, "broken\n", T);
    Streamer::with(&store, &one, kept_in(Folder::Disk(blocked), Stream::All), Duration::from_secs(3600)).finish(&one, true, Printed::NotKnown, |_| Ok(())).expect("the end of the job");
    let log = fs::read_to_string(one.log_path()).expect("the log");
    assert!(log.starts_with("broken\nAzCI: the log did not reach the storage location: "), "{log}");
    assert!(!holds(&one));
}

#[test]
fn a_line_is_important_by_the_three_words_in_any_case_and_by_the_words_of_the_settings() {
    let built_in = defaults().important;
    for line in ["error: mismatched types", "an ERROR of the linker", "test a::b ... FAILED", "it failed", "thread 'main' panicked at src/main.rs", "PANICKED"] {
        assert!(is_important(line.as_bytes(), &built_in), "{line}");
    }
    for line in ["", "Compiling azul v1", "warning: unused variable", "err", "all 12 tests passed"] {
        assert!(!is_important(line.as_bytes(), &built_in), "{line}");
    }
    let more = Policy::of(&settings::parse("[logs]\nimportant = [\"Warning\"]\n", "ci.toml")).0.important;
    assert!(is_important(b"warning: unused variable", &more) && is_important(b"error[E0308]", &more));
    assert!(!is_important(b"\xff\xfe binary", &built_in), "bytes that are no text are read as they are");
}

#[test]
fn a_shortened_log_keeps_its_last_lines_and_every_important_line() {
    let store = store("shorten");
    let text = "line 1\nline 2\nline 3 has an Error\nline 4\nline 5 panicked\nline 6\nline 7\nline 8\nline 9\nline 10\n";
    let one = job(&store, Status::Failed, text, T);
    fs::write(one.dir.join("log.times"), "10 5\n").expect("a time note");
    let words = defaults().important;
    assert_eq!(shorten(&one, 10, &words, &mut Printed::NotKnown).expect("a log that is read"), None, "a log of ten lines keeps ten lines");
    assert_eq!(fs::read_to_string(one.log_path()).expect("the log"), text);
    assert_eq!(shorten(&one, 3, &words, &mut Printed::NotKnown).expect("a log that is read"), Some((10, 5)));
    let short = "AzCI: 2 lines left out ([logs] shorten of ci.toml)\nline 3 has an Error\nAzCI: 1 line left out ([logs] shorten of ci.toml)\nline 5 panicked\nAzCI: 2 lines left out ([logs] shorten of ci.toml)\nline 8\nline 9\nline 10\n";
    assert_eq!(fs::read_to_string(one.log_path()).expect("the log"), short);
    assert!(!one.dir.join("log.times").exists(), "the time notes go with the lines");
    assert!(!one.dir.join("log.part").exists());
    // every line before the last ones is important: the log stays as it is
    let errors = job(&store, Status::Failed, "error 1\nerror 2\nlast\n", T);
    assert_eq!(shorten(&errors, 1, &words, &mut Printed::NotKnown).expect("a log that is read"), None);
    assert_eq!(fs::read_to_string(errors.log_path()).expect("the log"), "error 1\nerror 2\nlast\n");
    assert!(!errors.dir.join("log.part").exists());
    // a last line with no end of line stays the last line
    let open = job(&store, Status::Passed, "a\nb\nc", T);
    assert_eq!(shorten(&open, 1, &words, &mut Printed::NotKnown).expect("a log that is read"), Some((3, 2)));
    assert_eq!(fs::read_to_string(open.log_path()).expect("the log"), "AzCI: 2 lines left out ([logs] shorten of ci.toml)\nc");
    // a word of the settings keeps its lines too
    let warned = job(&store, Status::Passed, "warning: old\nx\ny\nz\n", T);
    let with_warning: Vec<String> = words.iter().cloned().chain(["warning".to_string()]).collect();
    assert_eq!(shorten(&warned, 1, &with_warning, &mut Printed::NotKnown).expect("a log that is read"), Some((4, 2)));
    assert_eq!(fs::read_to_string(warned.log_path()).expect("the log"), "warning: old\nAzCI: 2 lines left out ([logs] shorten of ci.toml)\nz\n");
}

#[test]
fn the_part_of_the_log_that_the_program_wrote_moves_with_its_lines_when_the_log_is_shortened() {
    let store = store("shorten-part");
    let words = defaults().important;
    let part_of = |name: &str, before: &str, own: &str, after: &str, keep: u64| {
        let one = job_of(&store, name, Status::Failed, &format!("{before}{own}{after}"), T);
        let mut printed = Printed::Between(before.len() as u64, (before.len() + own.len()) as u64);
        shorten(&one, keep, &words, &mut printed).expect("a log that is read");
        let log = fs::read_to_string(one.log_path()).expect("the log");
        let within = printed.within(log.len() as u64);
        log[within.start as usize..within.end as usize].to_string()
    };
    let (before, after) = ("azci: a remark\nazci: another (os error 13)\n", "azci: the step held at most 9 MiB\nazci: the end\n");
    assert_eq!(part_of("whole", before, "a\nb\n", after, 99), "a\nb\n", "a log that stays as it is");
    assert_eq!(part_of("last", before, "a\nb\nc\n", after, 3), "c\n");
    assert_eq!(part_of("important", before, "a\nan error\nb\nc\n", after, 1), "an error\n", "neither the remarks nor the line about a gap");
    assert_eq!(part_of("nothing", before, "a\nb\n", after, 1), "", "every line of the program is left out");
    // what nobody noted stays so
    let one = job(&store, Status::Failed, "a\nb\nc\n", T);
    let mut printed = Printed::NotKnown;
    shorten(&one, 1, &words, &mut printed).expect("a log that is read");
    assert_eq!(printed, Printed::NotKnown);
}

#[test]
fn the_end_of_a_job_shortens_its_log_before_the_copy_goes() {
    let store = store("shorten-end");
    let kept = store.root.join("kept");
    let one = job(&store, Status::Running, "a\nb\nan error\nc\nd\n", 0);
    let policy = Policy { shorten: 1, ..kept_in(Folder::Disk(kept.clone()), Stream::All) };
    Streamer::with(&store, &one, policy, Duration::from_secs(3600)).finish(&one, true, Printed::NotKnown, |_| Ok(())).expect("the end of the job");
    let short = "AzCI: 2 lines left out ([logs] shorten of ci.toml)\nan error\nAzCI: 1 line left out ([logs] shorten of ci.toml)\nd\n";
    assert_eq!(fs::read_to_string(one.log_path()).expect("the log"), short);
    assert_eq!(fs::read_to_string(kept.join(format!("logs/{}.log", one.code))).expect("the copy"), short);
    assert!(holds(&one));
}

#[test]
fn the_log_of_a_step_that_failed_outside_a_guest_is_a_job_of_the_store() {
    let store = store("step");
    fs::create_dir_all(&store.root).expect("a folder");
    let log = store.root.join("log.1");
    fs::write(&log, "compiling\nerror: it broke\n").expect("the log of a step");
    let code = keep_step(&store, "bash .azci-job/step.1.sh", &log, Some(3), None, T).expect("a job");
    let job = store.job(code).expect("the job of the log");
    assert_eq!(fs::read_to_string(job.log_path()).expect("its log"), "compiling\nerror: it broke\n");
    let state = job.state();
    assert_eq!((state.status, state.exit, state.signal, state.started_ms), (Status::Failed, Some(3), None, T));
    assert!(state.ended_ms >= T);
    assert_eq!(job.spec().command, "bash .azci-job/step.1.sh");
    assert!(!job.work().exists(), "the files of the step are in its checkout");
    assert_eq!(job.work_removed().as_deref(), Some("a step of the native lane: its files are in the checkout"));
    assert!(log.is_file(), "the log of the step is copied");
    // the rules of the logs hold for it: seven days, and a pin keeps it
    let policy = defaults();
    assert_eq!(sweep(&store, &policy, state.ended_ms + 7 * DAY, 0), Aged::default());
    job.pin();
    assert_eq!(sweep(&store, &policy, state.ended_ms + 8 * DAY, 0), Aged::default());
    // a step that a signal ended keeps the number of the signal
    let code = keep_step(&store, "bash .azci-job/step.2.sh", &log, None, Some(9), T).expect("a job");
    let state = store.job(code).expect("the job of the log").state();
    assert_eq!((state.exit, state.signal), (None, Some(9)));
    let why = keep_step(&store, "bash x", &store.root.join("no-such-log"), Some(1), None, T).expect_err("a message");
    assert!(why.starts_with("the log of the step: "), "{why}");
}

#[cfg(unix)]
#[test]
fn the_log_of_a_passed_job_that_a_full_drive_did_not_take_stays_as_long_as_a_failure() {
    let store = store("fulldrive");
    fs::create_dir_all(&store.root).expect("a folder");
    let script = store.root.join("azdrive.sh");
    fs::write(&script, "echo 'the drive is full' >&2\nexit 11\n").expect("a stand-in for azdrive");
    let drive = Folder::Drive { program: vec!["sh".to_string(), script.display().to_string()], folder: "ci".to_string() };
    let one = job(&store, Status::Passed, "worth keeping\n", T);
    let policy = kept_in(drive, Stream::All);
    Streamer::with(&store, &one, policy.clone(), Duration::from_secs(3600)).finish(&one, false, Printed::NotKnown, |_| Ok(())).expect("the end");
    assert!(one.log_tail(3).contains("did not reach the storage location: drive:ci is full"), "{}", one.log_tail(3));
    assert!(crate::kept_places::full_line(&store).is_some_and(|line| line.starts_with("drive:ci was full at")));
    sweep(&store, &policy, T + DAY, 0);
    assert!(has_log(&one), "a passed log would be gone after ten minutes");
    sweep(&store, &policy, T + policy.failed_ms + 1, 0);
    assert!(!has_log(&one));
}
