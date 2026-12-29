#[path = "../../../scripts/ci/leave_out.rs"]
mod leave_out;

use azlin_sdt::sitemeta::{self, Mode as SdtMode, Options};

use super::*;
use crate::{
    mounts::MountPath,
    plan::{Announce, Mode},
    testkit::{at, author_toml, Scratch},
};

fn plan_in(dir: &Path, toml_extra: &str) -> Plan {
    std::fs::create_dir_all(dir.join("tree")).unwrap();
    let text = author_toml("blog.test", "memory_mb = 64", toml_extra);
    let meta = sitemeta::parse(&text, &Options { mode: SdtMode::Author, program_version: "0.2.0".to_string() }, &azlin_sdt::limits::Limits::default()).unwrap();
    let announce = Announce { site: "blog.test".to_string(), version: 1, dir: dir.to_path_buf(), mode: Mode::Live, secrets: vec![("APP_SECRET".to_string(), "the-secret-value".to_string())], relay: None, outside: None, apart: false };
    Plan::from_meta(&announce, &meta).unwrap()
}

fn mounts(plan: &Plan) -> Vec<MountPath> {
    vec![
        MountPath { guest: "/app".to_string(), host: plan.tree.clone(), persist: None },
        MountPath { guest: "/data/db".to_string(), host: plan.dir.join("db"), persist: None },
    ]
}

#[test]
fn the_direct_engine_runs_the_command_as_it_is_with_the_port_and_the_secret_in_its_environment() {
    let scratch = Scratch::new("engine");
    let plan = plan_in(scratch.path(), "");
    let command = vec!["app".to_string(), "--port=${PORT}".to_string()];
    let line = line(&Engine::Direct, &plan, &mounts(&plan), &scratch.path().join("secrets"), &scratch.path().join("run"), Some(&at(20001)), &command).unwrap();
    assert_eq!(line.argv, ["app", "--port=20001"]);
    let get = |name: &str| line.env.iter().find(|(have, _)| have == name).map(|(_, value)| value.as_str());
    assert_eq!(get("AZRUN_FAKE_APP_PORT"), Some("20001"));
    assert_eq!(get("AZRUN_TEST_SECRET"), Some("the-secret-value"));
    assert_eq!(get("HOST_SEEN"), Some("blog.test"));
    assert_eq!(line.cwd.as_deref(), Some(plan.tree.as_path()));
}

#[cfg(unix)]
#[test]
fn the_wasmer_line_has_the_volumes_the_env_and_the_package_and_no_secret() {
    let scratch = Scratch::new("engine2");
    let mut plan = plan_in(scratch.path(), "");
    let tools = scratch.path().join("tools");
    std::fs::create_dir_all(&tools).unwrap();
    let hex = "f201cfa808fb34f2aa284861ab11ea7c7186dde303024f945f13f0b137f9c407";
    std::fs::write(tools.join(hex), b"webc").unwrap();
    plan.run.program = Program::Package { tool: "php".to_string(), version: "8.3.38".to_string(), sha256: format!("sha256-{hex}") };
    plan.run.env.extend([("MAIL_ENCRYPTION", ""), ("TITLE", " Kestrel ")].map(|(name, value)| (name.to_string(), value.to_string())));
    let engine = Engine::Wasmer { program: PathBuf::from("/opt/wasmer"), tools: tools.clone(), compiler: "cranelift".to_string(), cache: scratch.path().join("cache"), kept: crate::words::Kept::FilesAndPorts };
    let command = vec!["php".to_string(), "-S".to_string(), "127.0.0.1:${PORT}".to_string(), "-t".to_string(), "/app".to_string()];
    let secrets_dir = scratch.path().join("secrets");
    let line = line(&engine, &plan, &mounts(&plan), &secrets_dir, &scratch.path().join("run"), Some(&at(20007)), &command).unwrap();
    let text = line.argv.join(" ");
    assert!(text.starts_with(&format!("/opt/wasmer run --cranelift --offline --net={} --volume ", ways::rules(Some(&at(20007)), &[]))), "{text}");
    assert!(text.contains(&format!("--volume {}:/app", plan.tree.display())) && text.contains("/data/db --volume"), "{text}");
    assert!(text.contains(&format!("--volume {}:/run/secrets", secrets_dir.display())), "{text}");
    assert!(text.contains("--cwd /app"), "{text}");
    assert!(text.contains(&format!("{} --entrypoint php -- -d opcache.memory_consumption=128 -d opcache.interned_strings_buffer=24 -d opcache.max_accelerated_files=20000 -S 127.0.0.1:20007 -t /app", tools.join(hex).display())), "{text}");
    assert!(!text.contains("the-secret-value") && !text.contains("AZRUN_TEST_SECRET"), "a secret is never a word of the command line: {text}");
    // The engine reads it from a file that nobody else reads, and gives it to the guest; its own environment has none.
    let file = scratch.path().join("run/env-server");
    assert!(text.contains(&format!("--env-file {}", file.display())), "{text}");
    let held = std::fs::read_to_string(&file).unwrap();
    assert!(held.lines().any(|line| line == "AZRUN_TEST_SECRET=\"the-secret-value\""));
    for (name, value) in [("AZRUN_FAKE_APP_PORT", "20007"), ("HOST_SEEN", "blog.test")] {
        let (on_line, in_file) = (text.contains(&format!("--env {name}={value}")), held.contains(&format!("{name}=\"{value}\"\n")));
        assert_eq!((on_line, in_file), (System::HERE.on_the_line(), !System::HERE.on_the_line()), "{name}: {text}");
    }
    // The engine refuses `--env NAME=` and would take the spaces away, so such a value is in the file too.
    assert!(held.contains("MAIL_ENCRYPTION=\"\"\n") && held.contains("TITLE=\" Kestrel \"\n") && !text.contains("MAIL_ENCRYPTION") && !text.contains("TITLE"), "{text}");
    assert_eq!(std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(&file).unwrap().permissions()) & 0o777, 0o400);
    assert!(line.env.iter().all(|(_, value)| !value.contains("the-secret-value")));
    assert!(line.env.iter().any(|(name, _)| name == "WASMER_CACHE_DIR"));
    assert!(line.env.iter().all(|(name, _)| !name.starts_with("AZPROXY")), "no variable of the runner's own environment is passed on");
}

/// An app cannot see which of its folders stay when a new version comes, so it is told.
#[test]
fn an_app_knows_the_folders_that_stay_between_its_versions() {
    let scratch = Scratch::new("engine-kept");
    let mut plan = plan_in(scratch.path(), "");
    let folders = |plan: &Plan| {
        let made = line(&Engine::Direct, plan, &mounts(plan), &scratch.path().join("secrets"), &scratch.path().join("run"), Some(&at(20001)), &["app".to_string()]).unwrap();
        made.env.into_iter().filter(|(name, _)| name == KEPT_FOLDERS_ENV).map(|(_, value)| value).collect::<Vec<_>>()
    };
    assert_eq!(folders(&plan), ["/data/db"], "the folder of the version is none");
    let mut more = plan.run.mounts.iter().find(|mount| mount.guest == "/data/db").unwrap().clone();
    more.guest = "/data/plugins".to_string();
    let mut own = more.clone();
    own.guest = "/data/build".to_string();
    if let MountSource::Persist { version_scope, .. } = &mut own.source {
        *version_scope = true;
    }
    plan.run.mounts.extend([more, own]);
    plan.run.env.extend(["/etc", "${secret:APP_SECRET}"].map(|value| (KEPT_FOLDERS_ENV.to_string(), value.to_string())));
    assert_eq!(folders(&plan), ["/data/db:/data/plugins"], "a folder of one version does not stay, and no version says it itself");
    plan.run.mounts.retain(|mount| mount.guest == "/app");
    assert!(folders(&plan).is_empty());
}

#[test]
fn each_wasmer_line_has_a_new_panic_tag_in_its_environment_and_not_on_its_line() {
    let scratch = Scratch::new("engine5");
    let mut plan = plan_in(scratch.path(), "");
    // a variable of the plan with the name of the tag, which is for the guest and not for the engine
    plan.run.env.push((crate::host_panic::TAG_ENV.to_string(), "${secret:APP_SECRET}".to_string()));
    let tools = scratch.path().join("tools");
    std::fs::create_dir_all(&tools).unwrap();
    let hex = "f201cfa808fb34f2aa284861ab11ea7c7186dde303024f945f13f0b137f9c407";
    std::fs::write(tools.join(hex), b"webc").unwrap();
    plan.run.program = Program::Package { tool: "php".to_string(), version: "8.3.38".to_string(), sha256: format!("sha256-{hex}") };
    let engine = Engine::Wasmer { program: PathBuf::from("/opt/wasmer"), tools, compiler: "cranelift".to_string(), cache: scratch.path().join("cache"), kept: crate::words::Kept::FilesAndPorts };
    let make = || line(&engine, &plan, &[], &scratch.path().join("s"), &scratch.path().join("r"), None, &["php".to_string()]).unwrap();
    let (one, two) = (make(), make());
    for made in [&one, &two] {
        let tag = made.panic_tag.clone().unwrap();
        assert!(crate::host_panic::is_tag(&tag), "{tag}");
        let tags: Vec<&str> = made.env.iter().filter(|(name, _)| name == crate::host_panic::TAG_ENV).map(|(_, value)| value.as_str()).collect();
        assert_eq!(tags, [tag.as_str()], "one tag in the environment of the engine, and not the plan's variable of the name");
        assert!(made.argv.iter().all(|word| !word.contains(&tag) && !word.contains(crate::host_panic::TAG_ENV)), "{:?}", made.argv);
    }
    assert_ne!(one.panic_tag, two.panic_tag);
    let direct = line(&Engine::Direct, &plan, &[], &scratch.path().join("s"), &scratch.path().join("r"), None, &["x".to_string()]).unwrap();
    assert_eq!(direct.panic_tag, None);
}

#[test]
fn a_package_that_is_not_in_the_tools_folder_is_named() {
    let scratch = Scratch::new("engine3");
    let mut plan = plan_in(scratch.path(), "");
    plan.run.program = Program::Package { tool: "php".to_string(), version: "8.3.38".to_string(), sha256: format!("sha256-{}", "ab".repeat(32)) };
    let engine = Engine::Wasmer { program: PathBuf::from("/opt/wasmer"), tools: scratch.path().join("tools"), compiler: "cranelift".to_string(), cache: scratch.path().join("cache"), kept: crate::words::Kept::FilesAndPorts };
    let error = line(&engine, &plan, &[], &scratch.path().join("s"), &scratch.path().join("r"), Some(&at(1)), &["php".to_string()]).unwrap_err().to_string();
    assert!(error.contains("not in the tools folder") && error.contains(&"ab".repeat(32)), "{error}");
}

#[test]
fn a_job_has_no_port_and_an_empty_command_is_refused() {
    let scratch = Scratch::new("engine4");
    let plan = plan_in(scratch.path(), "");
    let job = line(&Engine::Direct, &plan, &[], &scratch.path().join("s"), &scratch.path().join("r"), None, &["x".to_string()]).unwrap();
    assert!(job.env.iter().all(|(name, _)| name != "AZRUN_FAKE_APP_PORT"), "the variable that holds the port of the server is left out of a job");
    assert!(job.env.iter().any(|(name, _)| name == "HOST_SEEN"));
    let error = line(&Engine::Direct, &plan, &[], &scratch.path().join("s"), &scratch.path().join("r"), None, &["x".to_string(), "${PORT}".to_string()]).unwrap_err().to_string();
    assert!(error.contains("PORT"), "{error}");
    assert!(line(&Engine::Direct, &plan, &[], &scratch.path().join("s"), &scratch.path().join("r"), Some(&at(1)), &[]).is_err());
}

#[test]
fn the_walls_of_an_app_name_its_own_folders_and_ports_only() {
    let scratch = Scratch::new("engine-walls");
    let plan = plan_in(scratch.path(), "");
    let mut folders = mounts(&plan);
    folders[1].persist = Some(crate::mounts::Persist { name: "db".to_string(), quota_mb: 8, exclusive: true, everywhere: false, live: true, behind: Some("/live/of/the/site".into()) });
    let walls = crate::walls::of(Path::new("/opt/wasmer"), Path::new("/tools"), &plan, &folders, Path::new("/run/v1"), Some(18_000));
    assert_eq!((walls.run, walls.bind, walls.connect), (vec![PathBuf::from("/opt/wasmer")], vec![18_000], vec![]));
    assert_eq!(walls.write, [Path::new("/run/v1").to_path_buf(), plan.dir.join("db")]);
    assert!(walls.read.contains(&plan.tree) && walls.read.iter().chain(&walls.write).all(|path| path != Path::new("/live/of/the/site") && path != Path::new("/tools")), "{:?}", walls.read);
    // A job has no port of its own.
    let job = crate::walls::of(Path::new("/opt/wasmer"), Path::new("/tools"), &plan, &folders, Path::new("/run/v1"), None);
    assert!(job.bind.is_empty() && job.connect.is_empty());
}

/// The engine and the kernel let an app to the same doors. A flag without rules would open the ports of every other app.
#[test]
fn an_app_and_its_jobs_connect_to_the_doors_that_the_proxy_has_for_them() {
    let scratch = Scratch::new("engine-doors");
    let mut plan = plan_in(scratch.path(), "");
    let tools = scratch.path().join("tools");
    std::fs::create_dir_all(&tools).unwrap();
    std::fs::write(tools.join("ab".repeat(32)), b"webc").unwrap();
    plan.run.program = Program::Package { tool: "php".to_string(), version: "8.3.2102".to_string(), sha256: format!("sha256-{}", "ab".repeat(32)) };
    let door = |port: u16| crate::outside::DoorLink { socket: format!("/var/lib/azproxy/relay/{port}.sock").into(), user: "v1".to_string(), password: "pw".to_string(), port: Some(port) };
    plan.relay = Some(crate::plan::RelayLink { socket: "/var/lib/azproxy/relay/1.sock".into(), user: "azl".to_string(), password: "pw".to_string(), database: "db".to_string(), port: Some(18_001), client: None });
    plan.outside = Some(crate::outside::Outside { mail: door(18_002), hosts: Some(crate::outside::Hosts { door: door(18_003), names: vec!["api.example.net".to_string()] }) });
    let engine = Engine::Wasmer { program: PathBuf::from("/opt/wasmer"), tools, compiler: "cranelift".to_string(), cache: scratch.path().join("cache"), kept: crate::words::Kept::FilesAndPorts };
    for listens in [Some(at(18_000)), None] {
        let made = line(&engine, &plan, &[], &scratch.path().join("s"), &scratch.path().join("r"), listens.as_ref(), &["php".to_string()]).unwrap();
        let rules: Vec<&String> = made.argv.iter().filter(|word| word.starts_with("--net")).collect();
        assert_eq!(rules, [&format!("--net={}", ways::rules(listens.as_ref(), &[18_001, 18_002, 18_003]))]);
        let walls = made.walls.unwrap();
        assert_eq!((walls.bind, walls.connect), (listens.iter().map(|listens| listens.port).collect(), vec![18_001, 18_002, 18_003]));
    }
}

/// The file is read by the engine as a shell reads such a file: a sign that means something there stands behind a backslash.
#[test]
fn a_value_with_signs_of_a_shell_is_quoted() {
    assert_eq!(quoted("plain-1_2"), "plain-1_2");
    assert_eq!(quoted("a\"b\\c$d\ne"), "a\\\"b\\\\c\\$d\\ne");
}

#[test]
fn a_job_and_the_server_have_a_file_each() {
    let scratch = Scratch::new("engine-env");
    let run = scratch.path().join("run");
    let pair = [("A".to_string(), "1".to_string())];
    let (server, job) = (env_file(&run, &pair, Some(1)).unwrap(), env_file(&run, &pair, None).unwrap());
    assert_ne!(server, job);
    // A second start writes it again, over a file that cannot be written.
    assert_eq!(env_file(&run, &[("A".to_string(), "2".to_string())], None).unwrap(), job);
    assert_eq!((std::fs::read_to_string(&server).unwrap(), std::fs::read_to_string(&job).unwrap()), ("A=\"1\"\n".to_string(), "A=\"2\"\n".to_string()));
    assert_eq!(std::fs::read_dir(&run).unwrap().count(), 2, "nothing else is left");
    std::fs::create_dir_all(code_folder(&run).join("compiled")).unwrap();
    forget(&run);
    assert_eq!(std::fs::read_dir(&run).unwrap().count(), 0);
}

#[cfg(unix)]
#[test]
fn what_an_app_puts_in_the_place_of_its_compiled_code_goes_and_nothing_else() {
    let scratch = Scratch::new("engine-clear");
    let (run, other) = (scratch.path().join("run"), scratch.path().join("other"));
    let own = code_folder(&run);
    std::fs::create_dir_all(&run).unwrap();
    std::fs::create_dir_all(&other).unwrap();
    std::fs::write(other.join("AB.bin"), "of another site").unwrap();
    clear_code(&run).unwrap();
    std::fs::write(&own, "a file").unwrap();
    clear_code(&run).unwrap();
    std::os::unix::fs::symlink(&other, &own).unwrap();
    clear_code(&run).unwrap();
    std::fs::create_dir_all(own.join("compiled")).unwrap();
    std::os::unix::fs::symlink(&other, own.join("compiled/cranelift-v26")).unwrap();
    clear_code(&run).unwrap();
    assert!(std::fs::symlink_metadata(&own).is_err());
    assert_eq!(std::fs::read_to_string(other.join("AB.bin")).unwrap(), "of another site");
}

#[cfg(unix)]
#[test]
fn a_start_with_the_same_variables_writes_nothing_and_a_full_disk_is_no_wrong_version() {
    use std::os::unix::fs::MetadataExt;
    let scratch = Scratch::new("engine-full");
    let run = scratch.path().join("run");
    let pair = [("A".to_string(), "1".to_string())];
    let file = env_file(&run, &pair, Some(1)).unwrap();
    let before = std::fs::metadata(&file).unwrap().ino();
    assert_eq!(env_file(&run, &pair, Some(1)).unwrap(), file);
    assert_eq!(std::fs::metadata(&file).unwrap().ino(), before, "the same file, and not another one with its name");
    // A file stands where the folder is to be: nothing can be written there.
    let plan = plan_in(scratch.path(), "");
    let blocked = scratch.path().join("blocked");
    std::fs::write(&blocked, "").unwrap();
    let engine = Engine::Wasmer { program: PathBuf::from("/opt/wasmer"), tools: scratch.path().join("tools"), compiler: "cranelift".to_string(), cache: scratch.path().join("cache"), kept: crate::words::Kept::FilesAndPorts };
    let error = line(&engine, &plan, &[], &scratch.path().join("s"), &blocked, Some(&at(1)), &["php".to_string()]).unwrap_err();
    assert!(matches!(error, NoLine::Unwritten(_)), "{error:?}");
}

#[test]
fn an_app_needs_the_walls_of_the_kernel() {
    for kept in Kept::ALL {
        assert_eq!(may_start(kept).is_err(), matches!(kept, Kept::EngineOnly | Kept::Files), "{kept:?}");
    }
    // Each system names what it lacks, and no other one.
    for (system, names) in [(System::Linux, "Linux 5.13"), (System::Mac, "the sandbox of macOS"), (System::Windows, "the container of Windows"), (System::Other, "no walls yet")] {
        let why = system.refusal();
        assert!(why.contains(names) && why.contains("--without-walls") && why.contains("Linux") == (system == System::Linux), "{why}");
    }
    assert_eq!(may_start(Kept::EngineOnly).unwrap_err().to_string(), System::HERE.refusal());
    let why = may_start(Kept::Files).unwrap_err().to_string();
    assert!(["Linux 6.7", "Linux 6.12", "azrun serve --without-port-rules"].iter().all(|word| why.contains(word)), "{why}");
}

/// Debian 12 (Linux 6.1) has Landlock 2, Ubuntu 22.04 (5.15) has 1.
#[test]
fn an_older_kernel_starts_apps_after_its_owner_chose_it_by_name() {
    let kept = |version: u32, asked: Walled| agreed(Kept::of_landlock(version), asked);
    assert_eq!([1, 2, 3].map(|version| kept(version, Walled::Needed)), [Kept::Files; 3]);
    assert_eq!([1, 2, 3].map(|version| kept(version, Walled::WithoutPorts)), [Kept::FilesAgreed; 3]);
    assert_eq!((kept(2, Walled::GoWithout), kept(0, Walled::GoWithout)), (Kept::FilesAgreed, Kept::EngineAgreed));
    assert_eq!(kept(0, Walled::WithoutPorts), Kept::EngineOnly, "the choice for the ports is none for the files");
    for asked in [Walled::Needed, Walled::WithoutPorts, Walled::GoWithout] {
        assert_eq!(kept(4, asked), Kept::FilesAndPorts, "{asked:?}");
    }
}

/// The engine believes a package what hash its program has: only a process without anything of a site writes where all sites read.
#[test]
fn a_runtime_is_compiled_for_all_sites_by_a_process_that_has_nothing_of_one() {
    let scratch = Scratch::new("engine-compile");
    let mut plan = plan_in(scratch.path(), "");
    let engine = Engine::Wasmer { program: PathBuf::from("/opt/wasmer"), tools: PathBuf::from("/tools"), compiler: "cranelift".to_string(), cache: PathBuf::from("/cache"), kept: crate::words::Kept::FilesAndPorts };
    plan.run.program = Program::Package { tool: "php".to_string(), version: "8.3.2102".to_string(), sha256: format!("sha256-{}", "ab".repeat(32)) };
    plan.run.command = vec!["php".to_string(), "-S".to_string(), "127.0.0.1:${PORT}".to_string()];
    let (made, store) = compile_line(&engine, &plan).unwrap();
    assert_eq!(store, Path::new("/cache/tools"));
    assert_eq!(made.argv.join(" "), format!("/opt/wasmer run --cranelift --offline --net=dns:allow=localhost:0 /tools/{} --entrypoint php -- --version", "ab".repeat(32)));
    assert!(made.env.contains(&("WASMER_CACHE_DIR".to_string(), "/cache/tools".to_string())) && made.env.iter().all(|(_, value)| !value.contains(scratch.path().to_str().unwrap())), "{:?}", made.env);
    assert_eq!(made.walls.unwrap(), Walls { run: vec!["/opt/wasmer".into()], read: vec![package_file(Path::new("/tools"), &"ab".repeat(32))], write: vec![store], bind: vec![], connect: vec![] });
    // A name that the engine could take for a flag, a program that the site brings, and no engine: nothing is compiled for all.
    plan.run.command[0] = "--volume=/:/x".to_string();
    assert!(compile_line(&engine, &plan).is_none());
    plan.run.command[0] = "php".to_string();
    assert!(compile_line(&Engine::Direct, &plan).is_none());
    plan.run.program = Program::Module("files/app.wasm".to_string());
    assert!(compile_line(&engine, &plan).is_none());
}

#[test]
fn node_gets_the_n_api_of_the_engine_and_no_other_tool_does() {
    let scratch = Scratch::new("engine-node");
    let mut plan = plan_in(scratch.path(), "");
    let tools = scratch.path().join("tools");
    std::fs::create_dir_all(&tools).unwrap();
    let hex = "7f956b2311ed904daa2c404b85469aa86cdc4c86e772f57432820ef905ded351";
    std::fs::write(tools.join(hex), b"webc").unwrap();
    let engine = Engine::Wasmer { program: PathBuf::from("/opt/wasmer"), tools, compiler: "cranelift".to_string(), cache: scratch.path().join("cache"), kept: crate::words::Kept::FilesAndPorts };
    let mut made = |tool: &str| {
        plan.run.program = Program::Package { tool: tool.to_string(), version: "0.2.5".to_string(), sha256: format!("sha256-{hex}") };
        line(&engine, &plan, &[], &scratch.path().join("s"), &scratch.path().join("r"), Some(&at(20007)), &["node".to_string(), "/app/server.mjs".to_string()])
    };
    for tool in ["node-quickjs", "php"] {
        assert!(!made(tool).unwrap().argv.iter().any(|word| word.contains("napi")), "{tool}");
    }
    if NO_NAPI {
        assert!(made("node").unwrap_err().to_string().contains("node-quickjs"));
    } else {
        let started = made("node").unwrap();
        let (shared, own) = (scratch.path().join("cache/tools"), scratch.path().join("r/code"));
        let walls = started.walls.unwrap();
        assert!(!walls.write.contains(&own) && !walls.write.iter().any(|one| shared.starts_with(one)) && walls.read.contains(&shared) && own.is_dir(), "{walls:?}: no app writes the code of others");
        assert!(started.env.contains(&("WASMER_CACHE_DIR".to_string(), own.display().to_string())));
        let argv = started.argv;
        // A flag of the engine stands before the package; behind it, it would be a word of the app.
        let at = |word: &str| argv.iter().position(|one| one.contains(word)).unwrap();
        assert!(at("--experimental-napi") < at(hex) && at(hex) < at("/app/server.mjs"), "{argv:?}");
    }
}

/// On a Mac an app that got out of its engine reads the lines of the others.
#[test]
fn a_variable_stands_on_the_line_only_where_no_other_app_reads_it() {
    assert_eq!([System::Linux, System::Windows, System::Mac, System::Other].map(System::on_the_line), [true, true, false, false]);
}

/// Two websites side by side, as the runner lays them out: the first one has its variables in its file, and what gets out of the engine of the second one
/// reads its own file and not that one.
#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn the_variables_of_one_website_are_closed_to_another_one() {
    if System::HERE == System::Linux && crate::sys::landlock_version() == 0 {
        leave_out::leave_out(leave_out::Needs::Landlock, "the kernel has none: what the walls keep is not looked at");
        return;
    }
    let scratch = Scratch::new("engine-two-sites");
    let shell = std::fs::canonicalize("/bin/bash").unwrap();
    let engine = Engine::Wasmer { program: shell.clone(), tools: scratch.path().join("tools"), compiler: "cranelift".to_string(), cache: scratch.path().join("cache"), kept: kept_here(Walled::Needed, scratch.path()).0 };
    let made = ["one", "two"].map(|site| {
        let dir = scratch.path().join(site);
        let mut plan = plan_in(&dir, "");
        std::fs::create_dir_all(plan.dir.join("db")).unwrap();
        std::fs::write(plan.tree.join("app.wasm"), b"wasm").unwrap();
        plan.run.program = Program::Module("files/app.wasm".to_string());
        let secrets = crate::mounts::write_secrets(&dir.join("run"), &plan).unwrap();
        let line = line(&engine, &plan, &mounts(&plan), &secrets, &dir.join("run"), Some(&at(20001)), &["app".to_string()]).unwrap();
        (dir, line)
    });
    let [(first, _), (second, mut line)] = made;
    let file = |site: &Path| site.join("run/env-server").display().to_string();
    let script = r#"read -r a < "$1" && echo "own $a"; { read -r b < "$2"; } 2>/dev/null && echo "of the other $b"; { read -r c < "$3"; } 2>/dev/null && echo "secret of the other $c"; echo end"#;
    let secret = std::fs::read_dir(first.join("run/secrets")).unwrap().next().unwrap().unwrap().path();
    line.argv = [shell.display().to_string(), "-c".to_string(), script.to_string(), "try".to_string(), file(&second), file(&first), secret.display().to_string()].to_vec();
    assert!(line.walls.is_some());
    let logs = crate::logs::Logs::open(None, &crate::limits::Limits::default());
    let mut child = crate::child::spawn(&line, &logs, &[], 4096, crate::cap::Place::NoCaps, &crate::cap::Caps::default()).unwrap();
    let _ = child.wait_for(std::time::Duration::from_secs(20), std::time::Duration::from_secs(1));
    let said = logs.tail(100).join("\n");
    assert!(said.contains("own ") && said.contains("end") && !said.contains("of the other"), "{said}");
    // The files are there for whoever has no walls.
    assert!(std::fs::read_to_string(file(&first)).unwrap().contains("the-secret-value"));
}
