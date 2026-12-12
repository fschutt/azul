use super::*;

/// A store of its own under the target folder.
fn store(name: &str) -> Store {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/azci-tests")
        .join(format!("{name}-{}-{}", std::process::id(), now_ms()));
    Store { root }
}

#[test]
fn state_survives_its_text() {
    let state = State { status: Status::Failed, exit: Some(7), started_ms: 1000, ended_ms: 3500 };
    assert_eq!(State::parse(&state.to_text()), Some(state.clone()));
    assert_eq!(state.describe(), "failed (exit 7), 2.5 s");
    assert_eq!(State::parse("nonsense"), None);
}

#[test]
fn spec_keeps_a_command_of_several_lines() {
    let spec = Spec {
        packages: vec!["python/python".to_string()],
        command: "echo use=1\n\necho 2".to_string(),
        trace: true,
        engine: Engine::Singlepass,
        outputs: true,
        variables: vec![("CI".to_string(), "a=b".to_string())],
        tools: vec![crate::tool_use::Used {
            name: "grep".to_string(),
            digest: format!("sha384:{}", "a".repeat(96)),
            package: true,
        }],
    };
    assert_eq!(Spec::parse(&spec.to_text()), spec);
    let plain = Spec { command: "use=x".to_string(), ..Spec::default() };
    assert_eq!(Spec::parse(&plain.to_text()), plain);
}

#[test]
fn an_engine_is_known_by_its_name() {
    assert_eq!(Engine::default().name(), "wasmer:cranelift");
    assert_eq!(Engine::parse("wasmer:v8"), Ok(Engine::V8));
    assert_eq!(Engine::parse("wasmer:llvm").unwrap().wasmer_flag(), "--llvm");
    assert!(Engine::parse("wasmtime").unwrap_err().contains("wasmer:singlepass"));
}

#[test]
fn jobs_are_numbered_and_listed_newest_first() {
    let store = store("numbers");
    let first = store.create(&Spec::default()).unwrap();
    let second = store.create(&Spec::default()).unwrap();
    assert_eq!((first.number, second.number), (1, 2));
    let listed: Vec<u64> = store.jobs().iter().map(|j| j.number).collect();
    assert_eq!(listed, [2, 1]);
    assert_eq!(first.state().status, Status::Preparing);
    assert!(store.job(3).is_err());
}

#[test]
fn a_silent_running_job_is_lost() {
    let job = store("lost").create(&Spec::default()).unwrap();
    let running = State { status: Status::Running, exit: None, started_ms: 1, ended_ms: 0 };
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
    let job = store("files").create(&Spec::default()).unwrap();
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
