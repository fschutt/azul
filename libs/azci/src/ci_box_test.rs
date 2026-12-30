use super::*;
use crate::{
    end::{
        tests::{report as report_of, step},
        Cause, StepEnd,
    },
    scratch::{write_exe, Held, Scratch},
};

fn store_in(name: &str) -> Held<Store> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-box-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    let root = path.canonicalize().unwrap();
    Held::new(Store { root: root.clone() }, Scratch::new(root))
}

const FILE: &str = ".github/workflows/ci.yml";

fn ask() -> Ask {
    Ask {
        run: "r".to_string(),
        attempt: 1,
        file: FILE.to_string(),
        key: "test".to_string(),
        id: "test".to_string(),
        variables: vec![("GITHUB_SHA".to_string(), "abc".to_string())],
        needs: vec![ci_ask::Need { id: "build".to_string(), artifacts: vec!["app".to_string(), "none".to_string()] }],
        ..Ask::default()
    }
}

fn fill(work: &Path) -> Result<(), String> {
    let put = |name: &str, text: &str| {
        let file = work.join(name);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, text).unwrap();
    };
    put(FILE, "jobs: {}\n");
    put("src/a.txt", "a");
    put(".gitignore", "ignored\n");
    put("ignored", "tracked all the same");
    put(".azci-given/0/app/bin", "built");
    Ok(())
}

/// The job as it is signed: the question, and the files of the tools it runs from.
fn spec() -> Spec {
    let tools = crate::tool_use::BASE.iter().map(|base| crate::tool_use::Used { package: true, name: base.tool.to_string(), digest: base.digest.to_string() }).collect();
    Spec { command: ask().to_command(), tools, ..Spec::default() }
}

/// A job folder of the question, as the listener makes it. The process that `start` starts is this test program, which finds no test of
/// that name and ends; the test calls the watch itself. On a busy machine it can end before `start` has written the secrets to it, and
/// `start` says so: that is right for a real job, so the test begins again.
fn made(store: &Store) -> Job {
    let spec = spec();
    for _ in 0..20 {
        match start(store, &spec, &[], "sender-id", &mut |work| fill(work)) {
            Err(why) if why.contains("Broken pipe") => {}
            other => return other.unwrap(),
        }
    }
    panic!("the process of the job ended 20 times before it was given its secrets");
}

/// `azci job` for the tests: a script that knows its artifact folder as `$ART`.
fn program(store: &Store, body: &str) -> PathBuf {
    let exe = store.root.join("fake-azci");
    write_exe(&exe, &format!("#!/bin/sh\nART=\"$8\"\n{body}\n")).unwrap();
    exe
}

/// The shell command that prints the report of these steps.
fn prints(steps: &[(&str, StepEnd, &str)]) -> String {
    format!("echo '{}'", report_of(steps))
}

fn good() -> String {
    prints(&[("Build", StepEnd::Passed, "exit 0")])
}

fn run(name: &str, body: &str) -> (Held<Store>, Job, Option<Answer>) {
    let store = store_in(name);
    let job = made(&store);
    let exe = program(&store, body);
    supervise_with(&store, &job, &exe, &[], LEASE).unwrap();
    let answer = fs::read_to_string(out_of(&job).join(ci_ask::RESULT)).ok().and_then(|t| Answer::parse(&t).ok());
    (store, job, answer)
}

#[test]
fn a_job_that_passes_gives_an_answer_that_counts_with_its_artifacts_and_its_log() {
    let body = format!("echo \"$GITHUB_SHA $*\" >&2; for word; do case \"$word\" in build=*) given=\"${{word#build=}}\";; esac; done; cat \"$given/app/bin\" >&2; mkdir -p \"$ART/pkg\"; echo hi > \"$ART/pkg/f\"; {}", good());
    let (store, job, answer) = run("pass", &body);
    let answer = answer.unwrap();
    assert_eq!((job.state().status, job.state().exit), (Status::Passed, Some(0)), "{}", job.log_tail(20));
    let text = job.log_tail(20);
    assert!(text.contains("abc job .github/workflows/ci.yml test --cell test --json --collect"), "{text}");
    assert!(text.ends_with("built\n"), "what the job before it made: {text}");
    let digest = ci_ask::digest_of(&ask().to_command());
    assert_eq!(answer.artifacts, ["pkg"]);
    assert_eq!(answer.log_bytes, job.log_bytes());
    assert!(ci_ask::judge(&digest, "passed", Some(0), &out_of(&job)).is_ok());
    assert!(waits(&job, now_ms()), "its files stay until they are fetched");
    fetched(&job);
    assert!(!waits(&job, now_ms()));
    assert!(!job.work().join("src").exists(), "the checkout is gone");
    drop(store);
}

#[test]
fn the_checkout_knows_every_file_and_the_given_artifacts_lie_beside_it() {
    let store = store_in("checkout");
    let job = made(&store);
    let mut files = runner::checkout_files(&job.work().join("src")).unwrap();
    files.sort();
    assert_eq!(files, [FILE, ".gitignore", "ignored", "src/a.txt"], "an ignored file that was sent is a file of the job");
    assert_eq!(crate::ci_ref::of_checkout(&job.work().join("src")), None, "the checkout is on no branch");
    assert_eq!(fs::read_to_string(job.work().join("given/0/app/bin")).unwrap(), "built");
    assert!(job.work().join("given/0/none").is_dir(), "an artifact without a file");
}

#[test]
fn a_tree_with_a_git_folder_or_without_its_workflow_is_refused() {
    let store = store_in("gitdir");
    let spec = spec();
    for name in ["sub/.git/config", "sub/.GIT"] {
        let why = start(&store, &spec, &[], "sender-id", &mut |work| {
            fill(work)?;
            let file = work.join(name);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, "x").map_err(|e| e.to_string())
        })
        .unwrap_err();
        assert!(why.contains("git folder"), "{why}");
    }
    let why = start(&store, &spec, &[], "sender-id", &mut |_| Ok(())).unwrap_err();
    assert!(why.contains("have no .github/workflows/ci.yml"), "{why}");
}

#[test]
fn a_job_that_ran_in_part_says_so_with_its_own_code() {
    let (_store, job, answer) = run("partly", &format!("{}; exit 3", prints(&[("Build", StepEnd::Passed, ""), ("Publish", StepEnd::LeftOut(Cause::Publishes), "")])));
    assert_eq!((job.state().status, job.state().exit), (Status::Partly, Some(3)), "{}", job.log_tail(20));
    let digest = ci_ask::digest_of(&ask().to_command());
    assert_eq!(ci_ask::judge(&digest, "partly", Some(3), &out_of(&job)).unwrap(), answer.unwrap());
    assert!(ci_ask::judge(&digest, "passed", Some(0), &out_of(&job)).is_err(), "nobody makes a pass of it on the way");
}

/// Every way in which `azci job` can end without a result that says it passed: none of them passes.
#[test]
fn a_job_without_a_good_result_never_passes() {
    let failed = prints(&[("Test", StepEnd::Failed, "exit 1")]);
    let bent = serde_json::json!({"result": "passed", "steps": [step(1, "Test", StepEnd::Failed, "exit 1")], "left_out": []});
    for (name, body, exit) in [
        ("exit1", format!("{failed}; exit 1"), Some(1)),
        ("exit3", format!("{}; exit 3", prints(&[("Test", StepEnd::CouldNotRun, "no docker")])), Some(3)),
        ("noreport", "exit 0".to_string(), Some(0)),
        ("cutreport", "printf '{\"result\":\"pas'; exit 0".to_string(), Some(0)),
        ("badreport", format!("{failed}; exit 0"), Some(0)),
        ("bentreport", format!("echo '{bent}'; exit 0"), Some(0)),
        ("killed", "kill -9 $$".to_string(), None),
        ("link", format!("mkdir -p \"$ART/p\"; ln -s /etc/passwd \"$ART/p/l\"; {}", good()), None),
    ] {
        let (_store, job, answer) = run(name, &body);
        let state = job.state();
        assert_eq!(state.status, Status::Failed, "{name}");
        assert_ne!(state.exit, Some(0), "{name}");
        let answer = answer.unwrap_or_else(|| panic!("{name}: it gives an answer all the same"));
        assert_eq!((answer.exit(), answer.status()), (exit, Status::Failed), "{name}: {:?}", answer.end);
        assert!(matches!(&answer.end, Ended::Halted(halt) if !halt.why().is_empty()) == exit.is_none(), "{name}: the reason is said: {:?}", answer.end);
    }
}

#[test]
fn a_program_that_is_not_there_is_a_failed_job_with_its_reason() {
    let store = store_in("noexe");
    let job = made(&store);
    supervise_with(&store, &job, &store.root.join("not-there"), &[], LEASE).unwrap();
    assert_eq!(job.state().status, Status::Failed);
    let answer = Answer::parse(&fs::read_to_string(out_of(&job).join(ci_ask::RESULT)).unwrap()).unwrap();
    assert!(matches!(&answer.end, Ended::Halted(Halt::NoAnswer(why)) if why.contains("starting azci job")), "{:?}", answer.end);
}

#[test]
fn an_answer_that_cannot_be_written_is_no_pass() {
    let store = store_in("nowrite");
    let job = made(&store);
    // a folder where the answer goes
    let exe = program(&store, &format!("mkdir -p \"$ART/../result.json/x\"; {}", good()));
    assert!(supervise_with(&store, &job, &exe, &[], LEASE).is_err());
    assert_eq!(job.state().status, Status::Failed);
}

#[test]
fn a_cancel_and_a_sender_that_is_gone_stop_the_job_and_all_it_started() {
    for (name, lease, cancel) in [("cancel", LEASE, true), ("lease", Duration::from_millis(1), false)] {
        let store = store_in(name);
        let job = made(&store);
        let mark = store.root.join("still");
        let exe = program(&store, &format!("(sleep 3; touch {}) & sleep 60", mark.display()));
        if cancel {
            job.request_cancel().unwrap();
        } else {
            thread::sleep(Duration::from_millis(20));
        }
        let began = Instant::now();
        supervise_with(&store, &job, &exe, &[], lease).unwrap();
        assert!(began.elapsed() < Duration::from_secs(20), "{name}");
        assert_eq!(job.state().status, Status::Cancelled, "{name}");
        thread::sleep(Duration::from_millis(3500));
        assert!(!mark.exists(), "{name}: a process of the job went on");
    }
}

#[test]
fn the_secrets_reach_azci_job_over_its_input_and_are_in_no_file() {
    let store = store_in("secret");
    let job = made(&store);
    let exe = program(&store, &format!("case \"$*\" in *--from-run*) ;; *) exit 9;; esac; got=$(tr '\\0' ' '); [ \"$got\" = 'TOKEN hush-hush ' ] || exit 8; {}", good()));
    supervise_with(&store, &job, &exe, b"TOKEN\0hush-hush\0", LEASE).unwrap();
    assert_eq!(job.state().status, Status::Passed, "{}", job.log_tail(20));
    let mut folders = vec![job.dir.clone()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder).unwrap().flatten() {
            if entry.file_type().unwrap().is_dir() {
                folders.push(entry.path());
            } else {
                let bytes = fs::read(entry.path()).unwrap();
                assert!(!bytes.windows(9).any(|w| w == b"hush-hush"), "{} holds the secret", entry.path().display());
            }
        }
    }
}

#[test]
fn artifacts_that_come_with_a_link_are_refused_and_the_job_does_not_start() {
    let store = store_in("givenlink");
    let spec = spec();
    // a link that stays inside the tree it was sent in points out of the folder it is moved to
    let why = start(&store, &spec, &[], "sender-id", &mut |work| {
        fill(work)?;
        std::os::unix::fs::symlink("../../..", work.join(".azci-given/0/up")).map_err(|e| e.to_string())
    })
    .unwrap_err();
    assert!(why.contains("hold the link 0/up"), "{why}");
}

#[test]
fn azci_job_is_told_which_machine_sent_the_job() {
    let (_store, job, _) = run("sender", &format!("echo \"from [$AZCI_CI_SENDER]\" >&2; {}", good()));
    assert!(job.log_tail(9).contains("from [sender-id ]"), "{}", job.log_tail(9));
}

#[test]
fn a_process_number_of_an_earlier_start_is_not_killed() {
    let store = store_in("oldpid");
    let job = made(&store);
    let mut other = std::os::unix::process::CommandExt::process_group(&mut Command::new(azul_testroom::child()), 0).args(["wait", "30000"]).spawn().unwrap();
    crate::private::write(&mark(&job, "inner.pid"), format!("{} 1-another-start", other.id())).unwrap();
    reap(&store, &job);
    assert!(other.try_wait().unwrap().is_none(), "the process with the same number goes on");
    fs::remove_file(mark(&job, "reaped")).unwrap();
    crate::private::write(&mark(&job, "inner.pid"), format!("{} {}", other.id(), crate::system::started(other.id()).unwrap())).unwrap();
    reap(&store, &job);
    let began = Instant::now();
    while other.try_wait().unwrap().is_none() {
        assert!(began.elapsed() < Duration::from_secs(10), "the process of the job is stopped");
        thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn the_job_runs_from_the_files_that_came_with_it_and_not_without_the_shell_of_this_machine() {
    let store = store_in("tools");
    let job = made(&store);
    let exe = program(&store, &format!("echo \"$*\" >&2; {}", good()));
    supervise_with(&store, &job, &exe, &[], LEASE).unwrap();
    let said = job.log_tail(9);
    assert!(crate::tool_use::BASE.iter().all(|base| said.contains(base.digest)) && !said.contains("--tool "), "{said}");
    for without in 0..2 {
        let mut less = spec();
        less.tools.remove(without);
        assert!(start(&store, &less, &[], "sender-id", &mut |work| fill(work)).unwrap_err().contains("came without the"));
    }
}
