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

/// `azci run --var FOO=` and `--var "FOO=a "`: the engine takes such a value only from a file.
#[test]
fn a_variable_that_the_line_does_not_carry_is_in_a_file_until_the_engine_has_ended() {
    let bed = Scratch::for_test("odd-variables");
    let file = bed.join(VARIABLES);
    let with = |of: &[(&str, &str)]| Spec { variables: of.iter().map(|(name, value)| ((*name).to_string(), (*value).to_string())).collect(), ..Spec::default() };
    let args = wasmer_line(None, &with(&[("EMPTY", ""), ("BLANK", "a "), ("PLAIN", "1"), ("LINES", "a\nb")]), None, &file).unwrap();
    assert_eq!(variables_of(&args), ["PLAIN=1", "LINES=a\nb"]);
    assert_eq!(flag_values(&args, "--env-file"), [file.display().to_string()]);
    assert!(args.iter().position(|arg| arg == "--env-file") < args.iter().position(|arg| arg == "--"), "{args:?}");
    assert_eq!(fs::read_to_string(&file).unwrap(), "EMPTY=\"\"\nBLANK=\"a \"\n");
    drop(Variables(file.clone()));
    assert!(!file.exists());
    // the default of a tool goes behind the value of the job, and behind an empty one there is no blank
    let node = Spec { tools: vec![tool("node")], trust: Some(guest_ca::Trust { folder: "/s/ca/1".into(), read_only: true, door: false }), ..with(&[("NODE_OPTIONS", "")]) };
    assert!(variables_of(&wasmer_args(None, &node, None)).contains(&"NODE_OPTIONS=--require /etc/ssl/azci/node.js".to_string()));
    let why = wasmer_line(None, &with(&[("MY-NAME", "")]), None, &file).unwrap_err();
    assert!(why.contains("\"MY-NAME\""), "{why}");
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
fn a_job_from_the_base_keeps_its_command_and_one_from_the_registry_looks_at_the_shell_first() {
    let spec = Spec { tools: vec![tool("ruby")], command: "ruby -c a.rb".to_string(), ..Spec::default() };
    let args = wasmer_args(None, &spec, Some(&base()));
    assert!(variables_of(&args).is_empty());
    assert_eq!(args.last().unwrap(), "ruby -c a.rb");
    let traced = Spec { trace: true, ..spec.clone() };
    assert_eq!(wasmer_args(None, &traced, Some(&base())).last().unwrap(), "exec 2>&1\nruby -c a.rb");
    assert_eq!(*wasmer_args(None, &spec, None).last().unwrap(), format!("{}ruby -c a.rb", tool_use::SHELL_CHECK));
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

/// The engine asks no DNS and sends no datagram: what it fetches comes through a door of azci that knows two hosts.
#[test]
fn the_engine_fetches_a_package_of_the_registry_through_a_door_to_the_registry() {
    use std::io::{Read, Write};
    let named = Spec { packages: vec![Package::Registry("python/python".to_string())], ..Spec::default() };
    assert!(Registry::of(&Spec::default(), Some(&base()), None).unwrap().is_none());
    for (spec, base) in [(&named, Some(base())), (&Spec::default(), None)] {
        let registry = Registry::of(spec, base.as_ref(), None).unwrap().unwrap();
        let address = registry.door.address();
        assert!(address.ip().is_loopback());
        let (_, proxy) = registry.variables.iter().find(|(name, _)| name == "HTTPS_PROXY").unwrap();
        assert!(proxy.ends_with(&format!("@{address}")), "{proxy}");
        let word = proxy.strip_prefix("http://").unwrap().split_once('@').unwrap().0;
        let mut stream = std::net::TcpStream::connect(address).unwrap();
        let login = crate::cache_goprog::base64_encode(word.as_bytes());
        stream.write_all(format!("CONNECT example.com:443 HTTP/1.1\r\nHost: example.com:443\r\nProxy-Authorization: Basic {login}\r\n\r\n").as_bytes()).unwrap();
        let mut answer = [0; 12];
        stream.read_exact(&mut answer).unwrap();
        assert_eq!(&answer, b"HTTP/1.1 403", "another host is not open");
    }
    let via = crate::door_guest::Via { address: "127.0.0.1:9".to_string(), word: String::new(), loopback: None, services: Vec::new(), authority: String::new() };
    assert!(Registry::of(&named, Some(&base()), Some(&via)).is_err_and(|why| why.contains("the registry of Wasmer")));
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
    let named = |package: Package| Spec { packages: vec![package], ..Spec::default() };
    let python = || Package::Registry("python/python".to_string());
    let args = wasmer_args(None, &named(python()), Some(&base()));
    assert_eq!(flag_values(&args, "--include-webc").len(), 1);
    assert!(!args.iter().any(|a| a == "--offline"));
    // Wasmer takes the newest shell that it finds then, so the job looks at it first
    assert_eq!(without_base(&args, 2), wasmer_args(None, &named(python()), None));
    assert!(args.last().unwrap().starts_with(tool_use::SHELL_CHECK));
    for local in ["/store/ready/grep-1.webc", "/home/me/grep.webc"] {
        let args = wasmer_args(None, &named(Package::File(local.to_string())), Some(&base()));
        assert!(args.iter().any(|a| a == "--offline"), "{local}");
        assert!(!args.last().unwrap().starts_with(tool_use::SHELL_CHECK), "{local}");
        assert_eq!(flag_values(&args, "--use"), [local]);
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
    let done = supervise_native(&store, &job, &[], Some(&channel));
    assert_eq!((done.status, done.exit, done.full), (Status::Failed, Some(127), None));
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
fn the_base_is_every_pinned_file_or_none() {
    let store = store("base");
    for name in ["azci-bash", "coreutils", "wasix-coreutils", "wasix-dash"] {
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

    // nothing asks for the GNU coreutils and dash by a name: they are given with --use
    assert!(tool_use::is_base(&pinned("wasix-coreutils")) && !tool_use::in_registry(&pinned("wasix-coreutils")) && tool_use::in_registry(&pinned("coreutils")));

    let (gnu, dash) = (|| pinned("wasix-coreutils"), || pinned("wasix-dash"));
    let base = base_folder(&store, &[tool("grep"), pinned("coreutils"), pinned("azci-bash"), gnu(), dash()]).unwrap().unwrap();
    // where Wasmer reads a registry: <package>/<version>.webc
    assert_eq!(fs::read(base.folder.join("wasmer/bash/1.0.26.webc")).unwrap(), b"the file of azci-bash");
    assert_eq!(fs::read(base.folder.join("wasmer/coreutils/1.0.27.webc")).unwrap(), b"the file of coreutils");
    // the same folder the second time
    assert_eq!(base_folder(&store, &[pinned("azci-bash"), dash(), gnu(), pinned("coreutils")]).unwrap(), Some(base));
    assert_eq!(base_folder(&store, &[pinned("azci-bash"), pinned("coreutils")]).unwrap(), None);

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

#[test]
fn the_steps_of_a_job_share_tmp_and_their_home() {
    let shared = Some(PathBuf::from("/job/shared"));
    let folders = ["/job/shared/tmp:/tmp", "/job/shared/home:/home/runner"];
    let home = |args: &[String]| flag_values(args, "--env").iter().filter(|value| value.starts_with("HOME=")).map(|value| value.to_string()).collect::<Vec<_>>();
    let args = wasmer_args(None, &Spec { shared: shared.clone(), ..Spec::default() }, None);
    assert_eq!(flag_values(&args, "--volume"), folders);
    assert_eq!(home(&args), ["HOME=/home/runner"]);
    // the home that the job names stays
    let own = Spec { shared, variables: vec![("HOME".to_string(), "/work/own".to_string())], ..Spec::default() };
    assert_eq!(home(&wasmer_args(None, &own, None)), ["HOME=/work/own"]);
    assert!(home(&wasmer_args(None, &Spec::default(), None)).is_empty());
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
    let why = String::from(started(&engine, None).unwrap_err());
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
    assert_eq!(started(&engine, None).unwrap(), b"out\n");
    let failing = fake_engine("exit3", "exit 3");
    assert!(String::from(started(&failing, None).unwrap_err()).contains("failed"));
}

/// The engine of a test, as [`warm_up`] runs one.
#[cfg(unix)]
fn started(engine: &Path, limit_mb: Option<u64>) -> Result<Vec<u8>, Unready> {
    run_engine(&|| Ok(Start::unlocked(Command::new(engine))), &format!("test-{}", std::process::id()), limit_mb, &Preparing("bash, coreutils, python/python".to_string()))
}

#[cfg(unix)]
#[test]
fn a_compiler_that_takes_more_memory_than_the_job_may_have_is_ended_and_the_reason_names_what_it_compiled() {
    // awk holds 400 MB and counts for a while: the limit is 64
    let eats = fake_engine("eats", "exec awk 'BEGIN { x = \"x\"; while (length(x) < 1000000) x = x x; for (i = 0; i < 400; i++) a[i] = x i; for (i = 0; i < 1000000000; i++) n += i; print n }'");
    let began = Instant::now();
    let why = started(&eats, Some(64)).unwrap_err();
    assert!(matches!(&why, Unready::Full(Full::Memory(64), _)), "{why:?}");
    assert_eq!(String::from(why), "it used more than 64 MB of memory and was ended, while preparing bash, coreutils, python/python");
    assert!(began.elapsed() < Duration::from_secs(20), "it went on for {:?}", began.elapsed());
    let calm = fake_engine("calm", "echo fits");
    assert_eq!(started(&calm, Some(64)).unwrap(), b"fits\n");
}

#[cfg(unix)]
#[test]
fn what_azci_says_of_the_limits_is_said_before_the_engine_starts() {
    let order = std::cell::RefCell::new(Vec::new());
    let start = |group: Option<&cgroup::Group>| {
        order.borrow_mut().push(format!("start, in a group: {}", group.is_some()));
        Command::new("true").spawn()
    };
    let mut say = |line: &str| order.borrow_mut().push(line.to_string());
    let mut started = in_the_group(Some(Err("Permission denied (os error 13)".to_string())), &mut say, &start).unwrap();
    assert!(started.child.wait().unwrap().success() && started.group.is_none());
    assert_eq!(*order.borrow(), ["azci: no cgroup limit: Permission denied (os error 13)", "start, in a group: false"]);
}

/// The checkout of a stranger can hold the link `agents -> ~/Library/LaunchAgents`. The job puts a real folder in its place, and the results must hold that
/// folder, not send the file to where the link led.
#[cfg(unix)]
#[test]
fn the_files_of_a_job_go_into_the_results_and_never_through_a_link_that_is_there() {
    use std::os::unix::fs::symlink;
    let store = store("results-links");
    let job = store.create(&Spec { command: "true".to_string(), ..Spec::default() }).unwrap();
    let (results, outside) = (store.root.join("results"), store.root.join("outside"));
    for folder in [&results, &outside] {
        fs::create_dir_all(folder).unwrap();
    }
    fs::write(outside.join("theirs.txt"), "theirs").unwrap();
    // the links that came with the checkout
    symlink(&outside, results.join("agents")).unwrap();
    symlink(outside.join("theirs.txt"), results.join("one.txt")).unwrap();
    symlink(&outside, results.join("alone")).unwrap();
    // the job put its own things in the place of two of them
    fs::create_dir_all(job.work().join("agents")).unwrap();
    fs::write(job.work().join("agents/new.plist"), "of the job").unwrap();
    fs::write(job.work().join("one.txt"), "of the job").unwrap();
    fs::create_dir_all(job.work().join(".git")).unwrap();
    fs::write(job.work().join(".git/config"), "of the job").unwrap();
    fs::write(job.dir.join("outputs"), ".git\0.git/config\0agents\0agents/new.plist\0one.txt\0").unwrap();
    let copied = copy_outputs(Worker::locked(), &job, &results, &Back::All);
    assert!(!outside.join("new.plist").exists(), "the file went through the link");
    assert_eq!(fs::read_to_string(outside.join("theirs.txt")).unwrap(), "theirs");
    copied.unwrap();
    assert_eq!(fs::read_to_string(results.join("agents/new.plist")).unwrap(), "of the job");
    assert_eq!(fs::read_to_string(results.join("one.txt")).unwrap(), "of the job");
    assert!(["agents", "one.txt"].iter().all(|name| !fs::symlink_metadata(results.join(name)).unwrap().file_type().is_symlink()));
    // the native steps that run in the results would take the settings of this repository
    assert!(!results.join(".git").exists());
    // the job left this one alone
    assert_eq!(fs::read_link(results.join("alone")).unwrap(), outside);
    // the job has a file where the person has a folder with notes that git does not know
    fs::create_dir_all(results.join("src")).unwrap();
    fs::write(results.join("src/notes.txt"), "theirs").unwrap();
    fs::write(job.work().join("src"), "of the job").unwrap();
    fs::write(job.dir.join("outputs"), "src\0").unwrap();
    let why = copy_outputs(Worker::locked(), &job, &results, &Back::All).unwrap_err();
    assert!(why.starts_with("copying src: "), "{why}");
    assert_eq!(fs::read_to_string(results.join("src/notes.txt")).unwrap(), "theirs");
}

/// What a commit has at a name.
#[cfg(unix)]
#[derive(Clone, Copy)]
enum Entry {
    File(&'static str),
    Link(&'static str),
}

/// A checkout that git itself laid out from a commit with these entries. A disk that takes two of the names for one keeps what came last.
#[cfg(unix)]
fn laid_out(top: &Path, entries: &[(&str, Entry)]) {
    use crate::git_wire::tests::{git, word};
    fs::create_dir(top).unwrap();
    git(top, &["init", "-q"], b"");
    fs::write(top.join("README"), "one\n").unwrap();
    git(top, &["add", "README"], b"");
    git(top, &["commit", "-q", "-m", "first"], b"");
    let mut index = String::new();
    for (name, entry) in entries {
        let (mode, text) = match entry {
            Entry::File(text) => ("100644", text),
            Entry::Link(target) => ("120000", target),
        };
        let id = String::from_utf8(git(top, &["hash-object", "-w", "--stdin"], text.as_bytes())).unwrap();
        index += &format!("{mode} {}\t{name}\n", id.trim());
    }
    git(top, &["read-tree", "--empty"], b"");
    git(top, &["update-index", "--index-info"], index.as_bytes());
    let commit = word(top, &["commit-tree", &word(top, &["write-tree"]), "-p", "HEAD", "-m", "theirs"]);
    git(top, &["branch", "theirs", &commit], b"");
    git(top, &["reset", "-q", "--hard"], b"");
    git(top, &["checkout", "-q", "theirs"], b"");
}

#[cfg(unix)]
#[test]
fn a_branch_with_two_names_for_one_place_neither_reads_nor_writes_outside_of_the_checkout() {
    const HOME: Entry = Entry::Link("../home");
    const FILE: Entry = Entry::File("of a stranger");
    let trees: [&[(&str, Entry)]; 6] = [
        &[("AB", HOME), ("Ab/key", FILE), ("Ab/new", FILE), ("ab", HOME)],
        &[("AA/key", FILE), ("AA/new", FILE), ("aa", HOME)],
        &[("AB", HOME), ("Ab/key", FILE), ("Ab/deep/new", FILE)],
        // the long s, and the sign for both letters
        &[("\u{17f}t/key", FILE), ("\u{17f}t/new", FILE), ("\u{fb06}", HOME)],
        // one letter and its accent, as one sign and as two
        &[("E\u{301}/key", FILE), ("E\u{301}/new", FILE), ("\u{e9}", HOME)],
        &[("e\u{301}", HOME), ("\u{e9}/key", FILE), ("\u{e9}/new", FILE)],
    ];
    for (number, tree) in trees.into_iter().enumerate() {
        let bed = Scratch::for_test(&format!("two-names-{number}"));
        let (home, top, work) = (bed.join("home"), bed.join("checkout"), bed.join("work"));
        for folder in [&home, &work] {
            fs::create_dir(folder).unwrap();
        }
        fs::write(home.join("key"), "of the person").unwrap();
        laid_out(&top, tree);
        let copied = copy_checkout(Worker::locked(), &top, &work);
        assert_eq!(fs::read_to_string(home.join("key")).unwrap(), "of the person", "tree {number}");
        assert_eq!(fs::read_dir(&home).unwrap().count(), 1, "tree {number}: a file came into the home");
        let mut files = tree.iter().filter_map(|(name, entry)| match entry {
            Entry::File(text) => Some((*name, *text)),
            Entry::Link(_) => None,
        });
        // git left the link where the commit also has a folder
        let is_behind = files.clone().any(|(name, _)| crate::step_place::link_on_the_way(&top, name).is_some());
        match (copied, is_behind) {
            (Err(why), true) => {
                assert!(why.contains("is a link here") && why.contains("\nNext: "), "{why}");
                assert!(files.all(|(name, _)| !matches!(step_read::below(&work, name), Ok(Stands::File(_)))), "tree {number}: a file of the person came to the job");
            }
            // git left the folder, and the link of the commit has no place on this disk
            (Err(why), false) => {
                let link = tree.iter().any(|(name, entry)| matches!(entry, Entry::Link(_)) && why.contains(&format!("{name:?}")));
                assert!(link && why.contains("cannot both be here") && why.contains("\nNext: "), "tree {number}: {why}");
                assert!(files.all(|(name, text)| step_read::file(&work, name).map_or(true, |open| open.text(100).as_deref() == Ok(text))), "tree {number}: another file came to the job");
            }
            (Ok(_), false) => {
                for (name, text) in files {
                    assert_eq!(step_read::file(&work, name).unwrap().text(100).unwrap(), text, "tree {number}: {name}");
                }
            }
            (Ok(_), true) => panic!("tree {number}: a file behind a link was copied"),
        }
    }
}

#[cfg(unix)]
#[test]
fn a_file_behind_a_link_of_the_checkout_does_not_go_to_a_job() {
    let bed = Scratch::for_test("behind-a-link");
    for folder in ["home", "checkout", "work"] {
        fs::create_dir(bed.join(folder)).unwrap();
    }
    fs::write(bed.join("home/key"), "of the person").unwrap();
    std::os::unix::fs::symlink("../home", bed.join("checkout/keys")).unwrap();
    let why = copy_files(&bed.join("checkout"), &bed.join("work"), &["keys/key".to_string()], &mut file_worker::aloud).unwrap_err();
    assert!(why.contains("is a link"), "{why}");
    assert_eq!(fs::read_dir(bed.join("work")).unwrap().count(), 0);
}

#[cfg(unix)]
#[test]
fn a_checkout_comes_to_a_job_as_it_is() {
    use std::os::unix::fs::PermissionsExt;
    let bed = Scratch::for_test("as-it-is");
    let (top, work) = (bed.join("checkout"), bed.join("work"));
    fs::create_dir(&work).unwrap();
    laid_out(&top, &[("a/b/c.txt", Entry::File("one\r\ntwo\0")), ("a/empty", Entry::File("")), ("a/run.sh", Entry::File("#!/bin/sh\n")), ("a/up", Entry::Link("../gone")), ("b", Entry::Link("a/b"))]);
    fs::set_permissions(top.join("a/run.sh"), fs::Permissions::from_mode(0o755)).unwrap();
    // changed and not committed, and deleted and not committed
    fs::write(top.join("a/empty"), "changed").unwrap();
    fs::remove_file(top.join("a/up")).unwrap();
    // the person may have a link to the checkout itself
    std::os::unix::fs::symlink("checkout", bed.join("link")).unwrap();
    copy_checkout(Worker::locked(), &bed.join("link"), &work).unwrap();
    assert_eq!(fs::read(work.join("a/b/c.txt")).unwrap(), b"one\r\ntwo\0");
    assert_eq!(fs::read(work.join("a/empty")).unwrap(), b"changed");
    assert_eq!(fs::metadata(work.join("a/run.sh")).unwrap().permissions().mode() & 0o777, 0o755);
    assert_eq!(fs::read_link(work.join("b")).unwrap(), Path::new("a/b"));
    assert!(fs::symlink_metadata(work.join("a/up")).is_err());
}

#[test]
fn a_file_with_conflicts_is_one_file_of_the_checkout() {
    use crate::git_wire::tests::git;
    let bed = Scratch::for_test("conflicts");
    git(&bed, &["init", "-q"], b"");
    fs::write(bed.join("a.txt"), "both sides").unwrap();
    let id = String::from_utf8(git(&bed, &["hash-object", "-w", "--stdin"], b"one side")).unwrap();
    let index: String = (1..=3).map(|side| format!("100644 {} {side}\ta.txt\n", id.trim())).collect();
    git(&bed, &["update-index", "--index-info"], index.as_bytes());
    assert_eq!(checkout_files(&bed).unwrap(), ["a.txt"]);
}

/// Git writes one of two names that the disk takes for one, here the folder `Ab`. The link `AB` of the commit is then a folder on the disk, as a submodule is.
#[test]
fn a_link_whose_place_a_folder_of_other_letters_has_is_told_and_a_submodule_is_none() {
    use crate::git_wire::tests::git;
    let bed = Scratch::for_test("folder-for-link");
    git(&bed, &["init", "-q"], b"");
    fs::create_dir_all(bed.join("Ab")).unwrap();
    fs::create_dir_all(bed.join("sub")).unwrap();
    fs::write(bed.join("Ab/x"), "x").unwrap();
    let id = String::from_utf8(git(&bed, &["hash-object", "-w", "--stdin"], b"x")).unwrap();
    let id = id.trim();
    let entries = |link: &str| format!("{link}100644 {id} 0\tAb/x\n160000 {} 0\tsub\n", "1".repeat(id.len()));
    git(&bed, &["update-index", "--index-info"], entries("").as_bytes());
    assert_eq!(checkout_files(&bed).unwrap(), ["Ab/x"], "the submodule is no file of the checkout");
    git(&bed, &["update-index", "--index-info"], entries(&format!("120000 {id} 0\tAB\n")).as_bytes());
    let one_name = bed.join("AB").exists();
    match checkout_files(&bed) {
        Ok(files) => assert!(!one_name && files == ["Ab/x"], "the link was left out without a word: {files:?}"),
        Err(why) => assert!(one_name && why.contains("\"Ab\"") && why.contains("\"AB\""), "{why}"),
    }
}
