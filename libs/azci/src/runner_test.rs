use super::*;
use crate::scratch::{Held, Scratch};
use crate::tool_use::Used;

fn tool(name: &str) -> Used {
    Used { name: name.to_string(), digest: format!("sha384:{}", "b".repeat(96)), package: true }
}

fn flag_values(args: &[String], flag: &str) -> Vec<String> {
    args.windows(2)
        .filter(|pair| pair[0] == flag)
        .map(|pair| pair[1].clone())
        .collect()
}

/// The variables of a job, without the search path that every job gets once and first.
fn variables_of(args: &[String]) -> Vec<String> {
    let mut all = flag_values(args, "--env");
    assert_eq!(all.remove(0), format!("PATH={GUEST_PATH}"));
    assert!(!all.iter().any(|v| v.starts_with("PATH=")));
    all
}

#[test]
fn every_job_exports_a_search_path_without_the_current_folder() {
    let args = wasmer_args(None, &Spec::default(), None);
    assert_eq!(flag_values(&args, "--env"), [format!("PATH={GUEST_PATH}")]);
    assert!(GUEST_PATH.split(':').all(|place| place.starts_with('/') && place != "/"));
    // a path that the job names stays, and there is one
    let named = Spec { variables: vec![("PATH".to_string(), "/work/bin:/usr/bin".to_string())], ..Spec::default() };
    assert_eq!(flag_values(&wasmer_args(None, &named, None), "--env"), ["PATH=/work/bin:/usr/bin"]);
}

#[test]
fn cargo_and_rustc_run_with_a_home_a_big_stack_and_the_places_of_the_programs() {
    let wanted: [(Vec<&str>, Vec<&str>); 3] = [
        (vec!["cargo"], vec!["HOME=/tmp", "CARGO=/usr/bin/cargo", "CARGO_INCREMENTAL=0"]),
        (vec!["rustc"], vec!["HOME=/tmp", "RUSTC=/rust/bin/rustc.wasm", "RUSTC_SYSROOT=/rust"]),
        (vec!["cargo", "rustc"], vec!["HOME=/tmp", "CARGO=/usr/bin/cargo", "CARGO_INCREMENTAL=0", "RUSTC=/rust/bin/rustc.wasm", "RUSTC_SYSROOT=/rust"]),
    ];
    for (names, variables) in wanted {
        let spec = Spec { tools: names.iter().map(|n| tool(n)).collect(), ..Spec::default() };
        let args = wasmer_args(None, &spec, None);
        // once each, and in front of the program: `wasmer run <flags> wasmer/bash`
        assert_eq!(flag_values(&args, "--stack-size"), ["33554432"]);
        assert_eq!(variables_of(&args), variables);
        let stack = args.iter().position(|a| a == "--stack-size").unwrap();
        assert!(stack < args.iter().position(|a| a == "wasmer/bash").unwrap());
    }
}

#[test]
fn other_tools_get_no_setting_and_diff_is_never_asked_for_its_version() {
    for name in ["diff", "cmp", "grep", "gh"] {
        let spec = Spec { tools: vec![tool(name)], ..Spec::default() };
        let args = wasmer_args(None, &spec, None);
        assert_eq!(flag_values(&args, "--stack-size"), ["33554432"], "{name}");
        assert!(variables_of(&args).is_empty(), "{name}");
        assert!(!args.iter().any(|a| a.contains("--version")), "{name}");
    }
}

#[test]
fn a_job_with_ruby_runs_ruby_in_the_folder_of_the_shell_and_the_other_jobs_keep_their_command() {
    let spec = Spec { tools: vec![tool("ruby")], command: "ruby -c a.rb".to_string(), ..Spec::default() };
    let args = wasmer_args(None, &spec, Some(&base()));
    assert_eq!(variables_of(&args), ["RUBYOPT=-rrubygems -r/usr/local/lib/azci-cwd.rb"]);
    assert_eq!(args.last().unwrap(), "ruby() { command ruby -C \"$PWD\" \"$@\"; }\nruby -c a.rb");
    assert_eq!(flag_values(&args, "--stack-size"), ["33554432"]);
    // a traced job keeps the redirect in front, and the function stays in front of the command of the job
    let traced = Spec { trace: true, ..spec.clone() };
    assert_eq!(wasmer_args(None, &traced, Some(&base())).last().unwrap(), "exec 2>&1\nruby() { command ruby -C \"$PWD\" \"$@\"; }\nruby -c a.rb");
    // a job with another tool gets its command as it is
    let plain = Spec { tools: vec![tool("grep")], command: "grep -c x y".to_string(), ..Spec::default() };
    assert_eq!(wasmer_args(None, &plain, Some(&base())).last().unwrap(), "grep -c x y");
    // the shell of the registry is looked at first
    assert_eq!(*wasmer_args(None, &plain, None).last().unwrap(), format!("{}grep -c x y", tool_use::SHELL_CHECK));
}

#[test]
fn what_the_job_names_wins_over_a_default() {
    let spec = Spec {
        tools: vec![tool("cargo")],
        variables: vec![("HOME".to_string(), "/work/home".to_string())],
        ..Spec::default()
    };
    assert_eq!(variables_of(&wasmer_args(None, &spec, None)), ["HOME=/work/home", "CARGO=/usr/bin/cargo", "CARGO_INCREMENTAL=0"]);
    // a variable of the job is not set twice
    let named = Spec { variables: vec![("CARGO".to_string(), "/mine/cargo".to_string())], ..spec };
    assert_eq!(variables_of(&wasmer_args(None, &named, None)), ["CARGO=/mine/cargo", "HOME=/tmp", "CARGO_INCREMENTAL=0"]);
}

#[test]
fn a_rubyopt_of_the_job_keeps_the_default_behind_its_own_value() {
    let spec = Spec { tools: vec![tool("ruby")], variables: vec![("RUBYOPT".to_string(), "-W0".to_string())], ..Spec::default() };
    assert_eq!(variables_of(&wasmer_args(None, &spec, None)), ["RUBYOPT=-W0 -rrubygems -r/usr/local/lib/azci-cwd.rb"]);
    // a job that names another variable gets the default of RUBYOPT as it is, and its own variable stays as it was named
    let other = Spec { tools: vec![tool("ruby")], variables: vec![("GEM_HOME".to_string(), "/work/gems".to_string())], ..Spec::default() };
    assert_eq!(
        variables_of(&wasmer_args(None, &other, None)),
        ["GEM_HOME=/work/gems", "RUBYOPT=-rrubygems -r/usr/local/lib/azci-cwd.rb"]
    );
}

fn base() -> Base {
    Base { folder: PathBuf::from("/store/tools/registry/base") }
}

/// The arguments of a job that runs from the registry, with its command as the person wrote it (the line that looks at the shell is left out).
fn from_registry(work: Option<&Path>, spec: &Spec) -> Vec<String> {
    let mut args = wasmer_args(work, spec, None);
    let command = args.pop().unwrap();
    assert!(command.starts_with(tool_use::SHELL_CHECK), "{command}");
    args.push(tool_use::received_command(&command));
    args
}

/// The arguments of `wasmer`, without what the base adds (`--include-webc <folder>`, and `--offline` unless it is left out).
fn without_base(args: &[String], count: usize) -> Vec<String> {
    let at = args.iter().position(|a| a == "--include-webc").unwrap();
    let mut rest = args.to_vec();
    rest.drain(at..at + count);
    rest
}

#[test]
fn the_base_is_given_to_wasmer_as_a_folder_and_the_job_runs_offline() {
    let spec = Spec {
        command: "ls".to_string(),
        tools: vec![tool("cargo")],
        variables: vec![("A".to_string(), "b".to_string())],
        ..Spec::default()
    };
    let plain = from_registry(Some(Path::new("/w")), &spec);
    let args = wasmer_args(Some(Path::new("/w")), &spec, Some(&base()));
    assert_eq!(flag_values(&args, "--include-webc"), ["/store/tools/registry/base"]);
    assert_eq!(args.iter().filter(|a| *a == "--offline").count(), 1);
    // the name of the registry never stands without the folder, behind it
    let name = args.iter().position(|a| a == "wasmer/bash").unwrap();
    assert_eq!(args[name + 1], "--include-webc");
    assert_eq!(args[name + 2], "/store/tools/registry/base");
    assert_eq!(args[name + 3], "--offline");
    // and nothing else is different
    assert_eq!(without_base(&args, 3), plain);
    assert!(!plain.iter().any(|a| a == "--offline" || a == "--include-webc"));
}

#[test]
fn a_package_of_the_registry_is_not_offline_and_a_file_is() {
    let named = |package: &str| Spec { packages: vec![package.to_string()], ..Spec::default() };
    let args = wasmer_args(None, &named("python/python"), Some(&base()));
    assert_eq!(flag_values(&args, "--include-webc").len(), 1);
    assert!(!args.iter().any(|a| a == "--offline"));
    assert_eq!(without_base(&args, 2), from_registry(None, &named("python/python")));
    for local in ["/store/ready/grep-1.webc", "./grep.webc", "grep.webc", "/some/folder"] {
        let args = wasmer_args(None, &named(local), Some(&base()));
        assert!(args.iter().any(|a| a == "--offline"), "{local}");
        assert_eq!(flag_values(&args, "--use"), [local]);
    }
}

#[test]
fn what_names_a_package_of_the_registry() {
    for name in ["python/python", "wasmer/coreutils", "wasmer/bash@1.0.26", "python"] {
        assert!(registry_name(name), "{name}");
    }
    for local in ["", "/abs/x.webc", "./x", "../x", "~/x", "x.webc", "dir/x.webc", "https://example.org/x.webc", "C:\\x"] {
        assert!(!registry_name(local), "{local}");
    }
}

fn store(name: &str) -> Held<Store> {
    let root = Scratch::new(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target").join(format!("azci-runner-{name}-{}", std::process::id())));
    Held::new(Store { root: root.to_path_buf() }, root)
}

#[cfg(unix)]
#[test]
fn a_native_step_writes_start_end_and_exit_to_the_ring_of_its_job() {
    let store = store("native-ring");
    let job = store.create(&Spec { command: "@linux listed-by-nobody --flag".to_string(), ..Spec::default() }).unwrap();
    let path = job.dir.join("metrics");
    let channel = Channel::new(Ring::open(&path, 1 << 20, Vec::new()));
    let (status, exit, _) = supervise_native(&store, &job, &[], Some(&channel));
    assert_eq!((status, exit), (Status::Failed, Some(127)));
    let events: Vec<Event> = fs::read_to_string(&path)
        .unwrap()
        .lines()
        .filter_map(metrics::parse_line)
        .filter_map(|(_, record)| match record {
            metrics::Record::Event(event) => Some(event),
            _ => None,
        })
        .collect();
    assert_eq!(events.iter().map(|e| e.kind).collect::<Vec<_>>(), [Kind::Start, Kind::End, Kind::Exit]);
    assert_eq!(events[0].program, "listed-by-nobody");
    assert_eq!(events[2].value, 127);
}

/// The package of the base `tool`, as the tool store holds it: the name and the digest that the base pins.
fn pinned(tool: &str) -> Used {
    let base = tool_use::BASE.iter().find(|base| base.tool == tool).unwrap();
    Used { name: tool.to_string(), digest: base.digest.to_string(), package: true }
}

#[test]
fn the_base_is_both_pinned_files_of_bash_and_coreutils_or_none() {
    let store = store("base");
    for name in ["azci-bash", "coreutils"] {
        // the test lays the blobs down itself: the files of the pins are not here
        let blob = tool_use::blob(&store, &pinned(name));
        fs::create_dir_all(blob.parent().unwrap()).unwrap();
        fs::write(&blob, format!("the file of {name}")).unwrap();
    }
    // a single program of that name, and a file of another digest, are not the base
    let program = Used { package: false, ..pinned("azci-bash") };
    let other = Used { digest: format!("sha384:{}", "b".repeat(96)), ..pinned("azci-bash") };
    assert!(tool_use::is_base(&pinned("coreutils")));
    assert!(!tool_use::is_base(&program));
    assert!(!tool_use::is_base(&other));
    assert!(!tool_use::is_base(&tool("grep")));

    let base = base_folder(&store, &[tool("grep"), pinned("coreutils"), pinned("azci-bash")]).unwrap().unwrap();
    // where Wasmer reads a registry: <package>/<version>.webc
    assert_eq!(fs::read(base.folder.join("wasmer/bash/1.0.26.webc")).unwrap(), b"the file of azci-bash");
    assert_eq!(fs::read(base.folder.join("wasmer/coreutils/1.0.27.webc")).unwrap(), b"the file of coreutils");
    // the same folder the second time
    assert_eq!(base_folder(&store, &[pinned("azci-bash"), pinned("coreutils")]).unwrap(), Some(base));

    assert_eq!(base_folder(&store, &[pinned("azci-bash"), tool("grep")]).unwrap(), None);
    assert_eq!(base_folder(&store, &[pinned("coreutils")]).unwrap(), None);
    assert_eq!(base_folder(&store, &[program, pinned("coreutils")]).unwrap(), None);
    assert_eq!(base_folder(&store, &[other, pinned("coreutils")]).unwrap(), None);
    assert_eq!(base_folder(&store, &[]).unwrap(), None);
}

/// The time of the last beat of a job.
fn last_beat(job: &Job) -> u64 {
    fs::read_to_string(job.dir.join("alive")).unwrap().trim().parse().unwrap()
}

/// Waits until the beat of the job is newer than `than`, at most 10 s.
fn beat_after(job: &Job, than: u64) -> bool {
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while std::time::Instant::now() < deadline {
        if last_beat(job) > than {
            return true;
        }
        thread::sleep(Duration::from_millis(10));
    }
    false
}

#[test]
fn the_heartbeat_keeps_a_job_alive_while_the_supervisor_is_busy_and_ends_with_its_value() {
    let held = store("heartbeat");
    let job = held.create(&Spec::default()).unwrap();
    job.write_state(&State::new(Status::Running)).unwrap();
    // the last beat is older than a job may be silent
    fs::write(job.dir.join("alive"), (now_ms() - crate::job::LOST_AFTER_MS - 1000).to_string()).unwrap();
    assert_eq!(job.state().status, Status::Lost);

    let heartbeat = Heartbeat::start(&job, Duration::from_millis(30));
    assert!(beat_after(&job, now_ms() - 5000), "the first beat");
    assert_eq!(job.state().status, Status::Running);
    let seen = last_beat(&job);
    assert!(beat_after(&job, seen), "the next beat");

    drop(heartbeat);
    let last = last_beat(&job);
    thread::sleep(Duration::from_millis(200));
    assert_eq!(last_beat(&job), last, "the thread has ended");
}

/// The state letters of the process `pid` as `ps` prints them; empty when the process is gone.
#[cfg(unix)]
fn process_state(pid: u32) -> String {
    let out = Command::new("ps").args(["-o", "stat=", "-p", &pid.to_string()]).output().unwrap();
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

#[cfg(unix)]
#[test]
fn a_process_that_ended_is_waited_for_by_the_process_that_started_it() {
    let store = store("reap");
    let job = store.create(&Spec { command: "true".to_string(), ..Spec::default() }).unwrap();
    let pid = spawn_program(Path::new("true"), &store, &job, "__supervise", &[], &job.dir.join("reap.err")).unwrap();
    // this test process stays alive: an ended child stays a defunct entry until its parent waits for it
    let mut last = String::new();
    for _ in 0..200 {
        last = process_state(pid);
        if last.is_empty() {
            return;
        }
        thread::sleep(Duration::from_millis(25));
    }
    panic!("the process {pid} ended and still shows {last:?} in the table of processes: its parent has to wait for it");
}

#[test]
fn a_job_with_seeded_files_gets_the_folder_at_seed_read_only_and_a_job_without_gets_no_volume_of_the_kind() {
    let plain = wasmer_args(None, &Spec::default(), None);
    assert!(flag_values(&plain, "--volume").is_empty());
    assert!(flag_values(&plain, "--volume-ro").is_empty());
    let spec = Spec { seed: Some(PathBuf::from("/store/seed-out/1-2")), ..Spec::default() };
    let args = wasmer_args(Some(Path::new("/job/work")), &spec, None);
    assert_eq!(flag_values(&args, "--volume-ro"), ["/store/seed-out/1-2:/seed"]);
    assert_eq!(flag_values(&args, "--volume"), ["/job/work:/work"]);
    // the text of a spec leaves the folder of the host out
    assert!(!spec.to_text().contains("seed-out"));
}

/// A program that stands for the engine: a shell script in a scratch folder.
#[cfg(unix)]
fn fake_engine(name: &str, script: &str) -> Held<PathBuf> {
    let folder = Scratch::new(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target").join(format!("azci-runner-engine-{name}-{}", std::process::id())));
    fs::create_dir_all(&*folder).unwrap();
    let file = folder.join("wasmer");
    crate::scratch::write_exe(&file, &format!("#!/bin/sh\n{script}\n")).unwrap();
    Held::new(file, folder)
}

#[cfg(unix)]
#[test]
fn an_engine_run_that_prints_the_host_panic_of_its_tag_fails_even_with_exit_0() {
    let engine = fake_engine(
        "panics",
        "echo \"thread 'tokio-runtime-worker' panicked at lib/wasix/src/a.rs:1:2:\" >&2\n\
         echo \"wasmer host panic [$WASMER_HOST_PANIC_TAG]: panicked at lib/wasix/src/a.rs:1:2: boom\" >&2\nexit 0",
    );
    let why = run_engine(&mut Command::new(&*engine)).unwrap_err();
    assert!(why.ends_with("the engine panicked (host): panicked at lib/wasix/src/a.rs:1:2: boom"), "{why}");
}

#[cfg(unix)]
#[test]
fn an_engine_run_with_the_panic_message_of_the_guest_or_another_tag_passes() {
    let engine = fake_engine(
        "guest",
        "echo out\necho \"thread 'main' panicked at src/lib.rs:3:5:\" >&2\n\
         echo 'wasmer host panic [0123456789abcdef0123456789abcdef]: panicked at x:1:1: y' >&2\nexit 0",
    );
    assert_eq!(run_engine(&mut Command::new(&*engine)).unwrap(), b"out\n");
    let failing = fake_engine("exit3", "exit 3");
    assert!(run_engine(&mut Command::new(&*failing)).unwrap_err().contains("failed"));
}

#[test]
fn a_command_that_asks_for_the_status_of_a_whole_pipeline_is_no_job_while_the_base_hides_it() {
    let store = store("pipefail");
    let spec = |command: &str| Spec { command: command.to_string(), ..Spec::default() };
    let script = |work: &Path| fs::write(work.join("t.sh"), "set -eo pipefail\ncargo test | tee log\n").map_err(|e| e.to_string());
    for command in ["set -o pipefail; cargo test | tee log", "bash t.sh"] {
        let made = prepare(&store, &spec(command), script);
        assert_eq!(made.is_err(), crate::pipeline::base_is_faulty(), "{command}");
        if let Err(why) = made {
            assert!(why.contains("hides a failure") && why.contains("native node"), "{why}");
        }
    }
    // without pipefail the status is the one of the last command, as in every shell
    assert!(prepare(&store, &spec("cat t.sh | wc -l"), script).is_ok());
}
