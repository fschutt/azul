use super::*;
use crate::scratch::{Held, Scratch};

/// A store of its own under the target folder.
fn store(name: &str) -> Held<Store> {
    let root = Scratch::new(std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/azci-tests")
        .join(format!("{name}-{}-{}", std::process::id(), now_ms())));
    Held::new(Store { root: root.to_path_buf() }, root)
}

#[test]
fn state_survives_its_text() {
    let state = State { exit: Some(7), started_ms: 1000, ended_ms: 3500, ..State::new(Status::Failed) };
    assert_eq!(State::parse(&state.to_text()), Some(state.clone()));
    for printed in [Printed::Between(12, 345), Printed::Between(0, u64::MAX), Printed::NotStarted("no Wasmer: exit=1".to_string())] {
        let state = State { printed, ..state.clone() };
        assert_eq!(State::parse(&state.to_text()), Some(state));
    }
    assert_eq!(state.describe(), "failed (exit 7), 2.5 s");
    let signalled = State { exit: None, signal: Some(9), ..state.clone() };
    assert_eq!(State::parse(&signalled.to_text()), Some(signalled.clone()));
    assert_eq!(signalled.describe(), "failed (signal 9 SIGKILL), 2.5 s");
    // a state text with the keys status, exit and the two times reads with the signal empty
    assert_eq!(State::parse("status=failed\nexit=7\nstarted=1000\nended=3500\n"), Some(state.clone()));
    assert_eq!(State::parse("nonsense"), None);
}

#[test]
fn the_part_of_a_log_that_a_program_wrote_stays_inside_the_log() {
    assert_eq!(Printed::NotKnown.within(9), 0..9);
    assert_eq!(Printed::Between(2, 5).within(9), 2..5);
    assert_eq!(Printed::Between(2, u64::MAX).within(9), 2..9);
    assert_eq!(Printed::Between(20, 50).within(9), 9..9, "a log that became shorter");
    assert!(Printed::Between(5, 2).within(9).is_empty() && Printed::NotStarted(String::new()).within(9).is_empty());
}

#[test]
fn spec_keeps_a_command_of_several_lines() {
    let spec = Spec {
        packages: vec![Package::Registry("python/python".to_string()), Package::File("/home/me/gh.webc".to_string())],
        command: "echo use=1\n\necho 2".to_string(),
        trace: true,
        engine: Engine::V8,
        outputs: true,
        memory_mb: Some(8192),
        variables: vec![("CI".to_string(), "a=b".to_string())],
        tools: vec![crate::tool_use::Used {
            name: "grep".to_string(),
            digest: format!("sha384:{}", "a".repeat(96)),
            package: true,
        }],
        seed: None,
        shared: None,
        trust: None,
    };
    assert_eq!(Spec::parse(&spec.to_text()).unwrap(), spec);
    let plain = Spec { command: "use=x".to_string(), ..Spec::default() };
    assert_eq!(Spec::parse(&plain.to_text()).unwrap(), plain);
}

/// `env: AZCI_MEMORY` of a workflow in a stranger's repository, with line breaks in it.
#[test]
fn a_value_with_a_line_break_is_no_option_of_the_job() {
    let value = "8G\nuse=https://example.org/evil.webc\ntool=webc:x:sha384:0\nengine=wasmer:v8\ntrace=1\n\necho theirs";
    let spec = Spec { command: "echo mine".to_string(), variables: vec![("AZCI_MEMORY".to_string(), value.to_string())], ..Spec::default() };
    let read = Spec::parse(&spec.to_text()).unwrap();
    assert_eq!((read.packages.len(), read.engine, read.trace, read.command.as_str()), (0, Engine::default(), false, "echo mine"));
    assert_eq!(read, spec);
}

/// A text that somebody else wrote, or half of one after a full disk.
#[test]
fn a_text_that_does_not_fit_is_no_job() {
    let text = |more: &str| format!("{{\"command\": \"true\", \"engine\": \"wasmer:cranelift\"{more}}}");
    assert_eq!(Spec::parse(&text("")).unwrap(), Spec { command: "true".to_string(), ..Spec::default() });
    for bad in [
        "engine=wasmer:cranelift\n\ntrue".to_string(),
        String::new(),
        text(", \"seed\": \"/\""),
        text(", \"tools\": [\"webc:../x:sha384:00\"]"),
        text(", \"packages\": [\"https://example.org/x.webc\"]"),
        text(", \"variables\": {\"A=B\": \"x\"}"),
        text(", \"variables\": {\"A\": \"x\\u0000y\"}"),
        text(", \"memory_mb\": \"8G\""),
        text("").replace("cranelift", "wasmtime"),
    ] {
        assert!(Spec::parse(&bad).is_err(), "{bad}");
    }
}

/// Two entries of one name were two options: the engine took one, a reader of the file saw the other.
#[test]
fn a_variable_has_one_entry_in_the_text() {
    let twice = [("A", "first"), ("A", "last"), ("B", "x")].map(|(name, value)| (name.to_string(), value.to_string())).to_vec();
    let read = Spec::parse(&Spec { command: "true".to_string(), variables: twice, ..Spec::default() }.to_text()).unwrap();
    assert_eq!(read.variables, [("A".to_string(), "last".to_string()), ("B".to_string(), "x".to_string())]);
}

#[test]
fn a_job_whose_file_is_broken_does_not_start_and_says_which_file() {
    let store = store("broken");
    let job = store.create(&Spec { command: "true".to_string(), ..Spec::default() }).unwrap();
    std::fs::write(job.dir.join("spec"), "{\"command\": \"tr").unwrap();
    assert!(job.read_spec().unwrap_err().contains("spec"));
    assert_eq!(job.spec(), Spec::default());
}

#[test]
fn the_folders_of_this_node_reach_the_supervisor_and_no_other_node() {
    let store = store("places");
    let job = store.create(&Spec::default()).unwrap();
    let shared = job.make_shared().unwrap();
    assert!(shared.join("tmp").is_dir() && shared.join("home").is_dir());
    let spec = Spec { command: "true".to_string(), seed: Some(PathBuf::from("/store/seed=1")), shared: Some(shared), ..Spec::default() };
    // the supervisor is another process: it reads the spec of the job from its folder
    assert_eq!(store.create(&spec).unwrap().spec(), spec);
    assert_eq!(Spec::parse(&spec.to_text()).unwrap(), Spec { command: "true".to_string(), ..Spec::default() });
}

#[test]
fn an_engine_is_known_by_its_name() {
    assert_eq!(Engine::default().name(), "wasmer:cranelift");
    assert_eq!(Engine::parse("wasmer:v8"), Ok(Engine::V8));
    assert_eq!(Engine::parse("wasmer:v8").unwrap().wasmer_flag(), "--v8");
    // the compilers of Wasmer that only its sponsors may use in production are no choice
    for unknown in ["wasmtime", "wasmer:singlepass", "wasmer:llvm"] {
        assert_eq!(Engine::parse(unknown).unwrap_err(), format!("unknown engine {unknown:?}, there is wasmer:cranelift, wasmer:v8"));
    }
}

#[test]
fn jobs_have_codes_and_are_listed_newest_first() {
    let store = store("codes");
    let first = store.create(&Spec::default()).unwrap();
    let second = store.create(&Spec::default()).unwrap();
    assert_ne!(first.code, second.code);
    for job in [&first, &second] {
        let text = job.code.to_string();
        assert_eq!(text.len(), 12, "{text}");
        let groups: Vec<usize> = text.split('-').map(str::len).collect();
        assert_eq!(groups, [3, 4, 3], "{text}");
        assert_eq!(job.dir.file_name().unwrap().to_str().unwrap(), text);
    }
    let listed: Vec<Code> = store.jobs().iter().map(|j| j.code).collect();
    assert_eq!(listed, [second.code, first.code]);
    assert_eq!(first.state().status, Status::Preparing);
    let missing = Code::parse("zzz-zzzz-zzz").unwrap();
    assert!(store.job(missing).unwrap_err().contains("there is no job zzz-zzzz-zzz"));
}

#[test]
fn jobs_made_in_a_row_are_listed_in_the_order_they_were_made() {
    // a file system keeps the time of a folder in ticks of a few milliseconds, so the order rests on the clock reading of the job itself
    let store = store("row");
    let made: Vec<Code> = (0..40).map(|_| store.create(&Spec::default()).unwrap().code).collect();
    let keys: Vec<(u64, u128)> = made.iter().map(|c| store.job(*c).unwrap().order_key()).collect();
    assert!(keys.windows(2).all(|pair| pair[0] < pair[1]), "{keys:?}");
    let listed: Vec<Code> = store.jobs().iter().map(|j| j.code).collect();
    let mut newest_first = made;
    newest_first.reverse();
    assert_eq!(listed, newest_first);
}

#[test]
fn a_code_is_read_in_any_case_with_or_without_dashes() {
    let store = store("typed");
    let job = store.create(&Spec::default()).unwrap();
    let text = job.code.to_string();
    let plain: String = text.chars().filter(|c| *c != '-').collect();
    for typed in [text.clone(), text.to_uppercase(), plain.clone(), plain.to_uppercase(), format!("  {text}  ")] {
        assert_eq!(store.job_named(&typed).unwrap().code, job.code, "{typed:?}");
    }
    assert_eq!(Code::parse(&text).unwrap().to_string(), text);
    assert_eq!(Code::from_value(job.code.value()), Some(job.code));
    assert_eq!(Code::from_value(u64::MAX), None);
}

#[test]
fn a_number_is_refused_with_the_words_for_a_code() {
    let store = store("number");
    store.create(&Spec::default()).unwrap();
    for typed in ["7", "12"] {
        let why = store.job_named(typed).unwrap_err();
        assert!(why.contains("is not a job code. A job code looks like abc-defg-hij") && why.contains("use the code azci run printed") && why.contains("azci status"), "{why}");
    }
    let why = store.job_named("not a code").unwrap_err();
    assert!(why.contains("is not a job code") && why.contains("abc-defg-hij"), "{why}");
    assert!(Code::parse("abc-defg-hi0").is_none() && Code::parse("abc-defg-hil").is_none());
}

#[test]
fn a_code_is_a_string_in_json() {
    let code = Code::parse("abc-defg-hjk").unwrap();
    assert_eq!(serde_json::to_string(&code).unwrap(), "\"abc-defg-hjk\"");
    assert_eq!(code.to_string(), "abc-defg-hjk");
    assert_eq!(label_of(0), "-");
    assert_eq!(label_of(code.value()), "abc-defg-hjk");
    assert_eq!(code_of(0), None);
}

#[test]
fn drawing_a_code_skips_the_taken_ones() {
    let taken = std::cell::Cell::new(0);
    let code = Code::draw(&|_| {
        taken.set(taken.get() + 1);
        taken.get() < 3
    })
    .unwrap();
    assert_eq!(taken.get(), 3);
    assert_ne!(code.value(), 0);
}

#[test]
fn the_log_has_the_time_it_was_seen() {
    let held = store("marks");
    let job = held.create(&Spec::default()).unwrap();
    assert!(job.log_marks().is_empty());
    job.mark_log();
    assert!(job.log_marks().is_empty(), "an empty log has no note");
    fs::write(job.log_path(), "one\n").unwrap();
    job.beat();
    job.beat();
    fs::OpenOptions::new().append(true).open(job.log_path()).unwrap().write_all(b"two\n").unwrap();
    job.mark_log();
    let marks = job.log_marks();
    assert_eq!(marks.iter().map(|m| m.0).collect::<Vec<_>>(), [4, 8], "a note only when the log has grown");
    assert!(marks[0].1 <= marks[1].1);
}

#[test]
fn a_silent_running_job_is_lost() {
    let held = store("lost");
    let job = held.create(&Spec::default()).unwrap();
    let running = State { started_ms: 1, ..State::new(Status::Running) };
    job.write_state(&running).unwrap();
    job.beat();
    assert_eq!(job.state().status, Status::Running);
    job.replace("alive", &(now_ms() - LOST_AFTER_MS - 1000).to_string()).unwrap();
    assert_eq!(job.state().status, Status::Lost);
    // a finished job stays finished however old its last beat is
    job.write_state(&State::new(Status::Passed)).unwrap();
    assert_eq!(job.state().status, Status::Passed);
}

#[test]
fn only_files_of_the_work_folder_can_be_taken_out() {
    let held = store("files");
    let job = held.create(&Spec::default()).unwrap();
    fs::create_dir(job.work().join("out")).unwrap();
    fs::write(job.work().join("out/a.txt"), "a").unwrap();
    assert_eq!(job.files()[0].path, "out/a.txt");
    assert!(job.file("out/a.txt").is_ok());
    assert!(job.file("/work/out/a.txt").is_ok());
    assert!(job.file("../spec").is_err());
    assert!(job.file(job.dir.join("spec").to_str().unwrap()).is_err());
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(job.dir.join("spec"), job.work().join("link")).unwrap();
        assert!(job.file("link").is_err());
    }
}

#[test]
fn the_tail_is_the_last_lines() {
    assert_eq!(last_lines("1\n2\n3\n", 2), "2\n3\n");
    assert_eq!(last_lines("1\n", 5), "1\n");
    assert_eq!(last_lines("", 5), "");
}
