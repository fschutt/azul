use std::{cell::Cell, rc::Rc};

use azlin_update_flow::flow::Why;

use super::*;
use crate::scratch::{write_exe, Scratch};

/// A machine whose job works when the program does not hold the word `broken`, and that counts what it is asked for.
#[derive(Default)]
pub(crate) struct Made {
    pub restarts: usize,
    pub watched: usize,
    pub ended: usize,
    pub jobs_run: bool,
    /// The program at each restart.
    pub started: Vec<String>,
    /// The listener fails to start with a new program.
    pub no_start: bool,
    /// The power goes at this call.
    pub cut_at: Option<usize>,
    pub calls: Rc<Cell<usize>>,
}

impl Made {
    fn call(&self) {
        let now = self.calls.get();
        self.calls.set(now + 1);
        if self.cut_at == Some(now) {
            std::panic::panic_any("cut");
        }
    }
}

impl Machine for Made {
    fn test(&mut self, program: &Path, _when: When) -> Findings {
        self.call();
        let mut out = Findings::default();
        out.note("start", starts(program));
        let works = !fs::read_to_string(program).unwrap().contains("broken");
        out.note("job", if works { Finding::Works } else { Finding::Bad("no line".to_string()) });
        out
    }

    fn wait_for_jobs(&mut self) -> Result<(), String> {
        self.call();
        if self.jobs_run { Err("2 jobs still run".to_string()) } else { Ok(()) }
    }

    fn restart(&mut self, program: &Path) -> Result<(), String> {
        self.call();
        self.restarts += 1;
        let text = fs::read_to_string(program).unwrap();
        let is_new = text.contains("0.2.0");
        self.started.push(text);
        if self.no_start && is_new { Err("the listener: exit 1".to_string()) } else { Ok(()) }
    }

    fn watch_over(&mut self, kept: &Path) -> Result<(), String> {
        self.call();
        assert!(kept.is_file(), "the service would start a program that is not there");
        self.watched += 1;
        Ok(())
    }

    fn end_watch(&mut self) {
        self.ended += 1;
    }
}

fn folder(name: &str) -> Scratch {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-machine-update-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&folder);
    fs::create_dir_all(&folder).unwrap();
    Scratch::new(folder)
}

fn says(version: &str, tail: &str) -> String {
    format!("#!/bin/sh\necho \"azci {version}\"\n# {tail}\n")
}

/// `azci` 0.1.0 with the new program beside it.
fn put(dir: &Path, new: &str) -> Files {
    let files = Files::of(&dir.join("azci"));
    write_exe(&files.program, &says("0.1.0", "old")).unwrap();
    write_exe(&files.new, new).unwrap();
    fs::write(&files.new_serial, "7\n").unwrap();
    files
}

fn go(files: &Files, machine: &mut Made) -> Report {
    let turn = turn(files).unwrap();
    bring(&turn, files.clone(), "0.1.0", "0.2.0", machine, &mut |_| {}).unwrap()
}

fn text(path: &Path) -> String {
    fs::read_to_string(path).unwrap()
}

#[test]
fn a_good_program_stays_with_its_serial_and_the_old_one_beside_it() {
    let dir = folder("good");
    let files = put(&dir, &says("0.2.0", "new"));
    let mut machine = Made::default();
    let report = go(&files, &mut machine);
    assert!(matches!(report.end, End::Done { .. }), "{report:?}");
    assert!(text(&files.program).contains("0.2.0") && text(&files.prev).contains("0.1.0"));
    assert_eq!(text(&files.serial), "7\n");
    assert!(!files.new.exists() && !files.new_serial.exists());
    assert_eq!((machine.restarts, machine.watched, machine.ended), (1, 1, 1));
    assert_eq!(unfinished(&files).unwrap(), None);
    assert!(end_lines(&report)[0].starts_with("azci 0.1.0 -> 0.2.0, 2 tests good"));
}

#[test]
fn a_program_that_breaks_a_job_or_does_not_start_goes_back_by_itself() {
    let no_start = "#!/bin/sh\nexit 127\n# broken\n".to_string();
    for (name, new) in [("job", says("0.2.0", "broken")), ("start", no_start)] {
        let dir = folder(name);
        let files = put(&dir, &new);
        fs::write(&files.serial, "3\n").unwrap();
        let mut machine = Made::default();
        let report = go(&files, &mut machine);
        assert!(matches!(&report.end, End::WentBack { why: Why::Worse(worse), .. } if worse.iter().any(|one| one.name == name)), "{report:?}");
        assert!(text(&files.program).contains("0.1.0"));
        assert_eq!(text(&files.serial), "3\n");
        // the services run the old program again
        assert_eq!(machine.started.len(), 2);
        assert!(machine.started[1].contains("0.1.0"));
        assert_eq!(machine.ended, 1);
    }
}

#[test]
fn a_listener_that_does_not_start_takes_the_program_back() {
    let dir = folder("listener");
    let files = put(&dir, &says("0.2.0", "new"));
    let report = go(&files, &mut Made { no_start: true, ..Made::default() });
    assert!(matches!(&report.end, End::WentBack { why: Why::NotPutIn(why), .. } if why.to_string().contains("exit 1")), "{report:?}");
    assert!(text(&files.program).contains("0.1.0"));
}

#[test]
fn jobs_that_do_not_end_leave_everything_as_it_was() {
    let dir = folder("jobs");
    let files = put(&dir, &says("0.2.0", "new"));
    let mut machine = Made { jobs_run: true, ..Made::default() };
    let report = go(&files, &mut machine);
    assert_eq!(report.end, End::StayedOld { why: Why::NoCopy("2 jobs still run".into()) });
    assert!(text(&files.program).contains("0.1.0") && !files.prev.exists() && !files.new.exists());
    assert_eq!(machine.restarts, 0);
}

#[test]
fn after_a_cut_at_any_call_a_good_program_runs() {
    let mut cuts = 0;
    for (name, new) in [("cut-good", says("0.2.0", "new")), ("cut-broken", says("0.2.0", "broken"))] {
        for at in 0..12 {
            let dir = folder(&format!("{name}-{at}"));
            let files = put(&dir, &new);
            let mut machine = Made { cut_at: Some(at), ..Made::default() };
            let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| go(&files, &mut machine)));
            match done {
                Ok(_) => continue,
                Err(what) if what.downcast_ref::<&str>() == Some(&"cut") => cuts += 1,
                Err(what) => std::panic::resume_unwind(what),
            }
            assert!(files.program.is_file());
            let mut machine = Made::default();
            let report = go_on(files.clone(), &mut machine, &mut |_| {}).unwrap().unwrap();
            assert!(report.end.is_over(), "{name} {at}: {report:?}");
            assert!(!text(&files.program).contains("broken"), "{name} {at}: {report:?}");
            assert_eq!(machine.ended, 1);
            assert_eq!(unfinished(&files).unwrap(), None);
        }
    }
    assert!(cuts >= 8, "only {cuts} cuts");
}

#[test]
fn a_process_that_runs_still_finds_its_own_file() {
    let dir = folder("own-file");
    let files = put(&dir, &says("0.2.0", "new"));
    fs::copy(&files.program, &files.prev).unwrap();
    let was = std::os::unix::fs::MetadataExt::ino(&fs::metadata(&files.program).unwrap());
    swap(&files).unwrap();
    assert!(text(&files.program).contains("0.2.0") && text(&files.prev).contains("0.1.0"));
    if cfg!(target_os = "linux") {
        // the file was renamed, so it has the same inode as before
        assert_eq!(std::os::unix::fs::MetadataExt::ino(&fs::metadata(&files.prev).unwrap()), was);
    }
}

#[test]
fn whichever_name_the_file_of_a_running_program_has_its_place_is_the_same() {
    let files = Files::of(Path::new("/opt/azci"));
    for own in [&files.program, &files.prev, &files.new, &files.failed, &PathBuf::from("/opt/azci.new")] {
        assert_eq!(Files::of(&program_of(own)), files, "{}", own.display());
    }
}

#[test]
fn after_a_way_back_a_process_of_the_new_program_still_finds_its_own_file() {
    let dir = folder("own-file-back");
    let files = put(&dir, &says("0.2.0", "broken"));
    let new = std::os::unix::fs::MetadataExt::ino(&fs::metadata(&files.new).unwrap());
    assert!(matches!(go(&files, &mut Made::default()).end, End::WentBack { .. }));
    assert!(text(&files.program).contains("0.1.0") && text(&files.prev).contains("0.1.0") && !files.new.exists());
    if cfg!(target_os = "linux") {
        assert_eq!(std::os::unix::fs::MetadataExt::ino(&fs::metadata(&files.failed).unwrap()), new, "the file itself, not a copy");
        // the way back comes a second time when it was broken off
        swap_back(&files).unwrap();
        assert!(text(&files.program).contains("0.1.0") && text(&files.failed).contains("0.2.0"));
    }
    // the next good update takes it away
    write_exe(&files.new, &says("0.3.0", "new")).unwrap();
    assert!(matches!(go(&files, &mut Made::default()).end, End::Done { .. }));
    assert!(!files.failed.exists());
}

#[test]
fn a_program_that_was_taken_back_stays_while_a_process_runs_from_it_and_leads_no_update() {
    let dir = folder("taken-back");
    let files = put(&dir, &says("0.2.0", "new"));
    // a compiled program, because a process of a shell script runs from the file of the shell
    fs::copy("/bin/sh", &files.failed).unwrap();
    let mut runs = crate::system::when_free(|| Command::new(&files.failed).args(["-c", "read line"]).stdin(Stdio::piped()).spawn()).unwrap();
    if cfg!(target_os = "linux") {
        assert!(runs_from(&files.failed));
        assert!(matches!(go(&files, &mut Made::default()).end, End::Done { .. }));
        assert!(files.failed.exists());
    }
    runs.kill().unwrap();
    runs.wait().unwrap();
    assert!(!runs_from(&files.failed));
    let taken = turn_of(&files.failed, &files);
    assert!(matches!(&taken, Err(NoUpdate::TakenBack(program)) if *program == files.program), "{taken:?}");
    assert!(turn_of(&files.prev, &files).is_ok());
}

#[test]
fn two_updates_of_one_program_do_not_run_at_once() {
    let dir = folder("turn");
    let files = Files::of(&dir.join("azci"));
    let held = turn(&files).unwrap();
    assert_eq!(turn(&files).unwrap_err(), NoUpdate::Turn(NoTurn::Busy));
    drop(held);
    assert!(turn(&files).is_ok());
}

#[test]
fn a_test_ends_in_its_time_and_says_the_last_line() {
    let run = |script: &str, time: u64| {
        let mut command = Command::new("sh");
        command.arg("-c").arg(script);
        ends_well(command, Duration::from_millis(time))
    };
    assert_eq!(run("echo one; echo two", 20_000).unwrap(), "one\ntwo\n");
    assert!(run("echo first >&2; echo last >&2; exit 3", 20_000).unwrap_err().ends_with("last"));
    let began = Instant::now();
    assert!(run("sleep 60 & sleep 60", 300).unwrap_err().contains("no end"));
    assert!(began.elapsed() < Duration::from_secs(20));
    // more than the pipe holds
    assert_eq!(run("head -c 300000 /dev/zero | tr '\\0' x", 20_000).unwrap().len() as u64, MOST_SAID);
}

/// A node: the program that was sent beside the one that works.
fn sent(dir: &Path, new: &str) -> (Files, String) {
    let files = Files::of(&dir.join("azci"));
    write_exe(&files.program, &says("0.1.0", "old")).unwrap();
    let sent = dir.join("azci.new");
    write_exe(&sent, new).unwrap();
    let id = crate::replicate::sha384_of(&sent).unwrap();
    (files, id.strip_prefix("sha384:").unwrap().to_string())
}

#[test]
fn a_sent_program_is_put_in_and_a_broken_one_goes_back() {
    let dir = folder("sent");
    let (files, id) = sent(&dir, &says("0.2.0", "new"));
    let report = put_sent(&turn(&files).unwrap(), &files, &id, &mut Made::default()).unwrap();
    assert!(matches!(report.end, End::Done { .. }), "{report:?}");
    assert_eq!((report.from.as_str(), report.to.as_str()), ("0.1.0", "0.2.0"));
    assert!(text(&files.program).contains("0.2.0") && text(&files.prev).contains("0.1.0") && !dir.join("azci.new").exists());

    let dir = folder("sent-broken");
    let (files, id) = sent(&dir, &says("0.2.0", "broken"));
    let report = put_sent(&turn(&files).unwrap(), &files, &id, &mut Made::default()).unwrap();
    assert!(matches!(report.end, End::WentBack { .. }), "{report:?}");
    assert!(text(&files.program).contains("0.1.0"));
}

#[test]
fn a_sent_program_with_other_bytes_changes_nothing() {
    let dir = folder("sent-other");
    let (files, _) = sent(&dir, &says("0.2.0", "new"));
    let why = put_sent(&turn(&files).unwrap(), &files, &"0".repeat(96), &mut Made::default()).unwrap_err();
    assert!(why.contains("azci.next"), "{why}");
    assert!(text(&files.program).contains("0.1.0") && !files.prev.exists() && !files.new.exists());
}

#[test]
fn the_sender_reads_the_end_of_an_update_that_was_broken_off() {
    let dir = folder("sent-cut");
    let (files, id) = sent(&dir, &says("0.2.0", "new"));
    let answer = files.state.join(node_bring::ANSWER);
    crate::fsio::write_private(&answer, r#"{"run":"r1","end":"running"}"#).unwrap();
    let report = put_sent(&turn(&files).unwrap(), &files, &id, &mut Made::default()).unwrap();
    tell_sender(&files, &report);
    assert_eq!(node_bring::read("r1", &text(&answer)), node_bring::Said::Done { notes: Vec::new() });
    // an answer that was given stays
    crate::fsio::write_private(&answer, r#"{"run":"r2","end":"went-back","why":"w"}"#).unwrap();
    tell_sender(&files, &report);
    assert_eq!(node_bring::read("r2", &text(&answer)), node_bring::Said::WentBack("w".to_string()));
}
