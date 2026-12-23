use azlin_sdt::sitemeta::{self, Mode as SdtMode, Options};

use super::*;
use crate::{
    mounts::MountPath,
    plan::{Announce, Mode},
    testkit::{author_toml, Scratch},
};

fn plan_in(dir: &Path, toml_extra: &str) -> Plan {
    std::fs::create_dir_all(dir.join("tree")).unwrap();
    let text = author_toml("blog.test", "memory_mb = 64", toml_extra);
    let meta = sitemeta::parse(&text, &Options { mode: SdtMode::Author, program_version: "0.2.0".to_string() }, &azlin_sdt::limits::Limits::default()).unwrap();
    let announce = Announce { site: "blog.test".to_string(), version: 1, dir: dir.to_path_buf(), mode: Mode::Live, secrets: vec![("APP_SECRET".to_string(), "the-secret-value".to_string())], relay: None, outside: None };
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
    let line = line(&Engine::Direct, &plan, &mounts(&plan), &scratch.path().join("secrets"), &scratch.path().join("run"), Some(20001), &command).unwrap();
    assert_eq!(line.argv, ["app", "--port=20001"]);
    let get = |name: &str| line.env.iter().find(|(have, _)| have == name).map(|(_, value)| value.as_str());
    assert_eq!(get("AZRUN_FAKE_APP_PORT"), Some("20001"));
    assert_eq!(get("AZRUN_TEST_SECRET"), Some("the-secret-value"));
    assert_eq!(get("HOST_SEEN"), Some("blog.test"));
    assert_eq!(line.cwd.as_deref(), Some(plan.tree.as_path()));
}

#[test]
fn the_wasmer_line_has_the_volumes_the_env_and_the_package_and_no_secret() {
    let scratch = Scratch::new("engine2");
    let mut plan = plan_in(scratch.path(), "");
    let tools = scratch.path().join("tools");
    std::fs::create_dir_all(&tools).unwrap();
    let hex = "f201cfa808fb34f2aa284861ab11ea7c7186dde303024f945f13f0b137f9c407";
    std::fs::write(tools.join(hex), b"webc").unwrap();
    plan.run.program = Program::Package { tool: "php".to_string(), version: "8.3.2102".to_string(), sha256: format!("sha256-{hex}") };
    let engine = Engine::Wasmer { program: PathBuf::from("/opt/wasmer"), tools: tools.clone(), compiler: "cranelift".to_string(), cache: scratch.path().join("cache") };
    let command = vec!["php".to_string(), "-S".to_string(), "127.0.0.1:${PORT}".to_string(), "-t".to_string(), "/app".to_string()];
    let secrets_dir = scratch.path().join("secrets");
    let line = line(&engine, &plan, &mounts(&plan), &secrets_dir, &scratch.path().join("run"), Some(20007), &command).unwrap();
    let text = line.argv.join(" ");
    assert!(text.starts_with("/opt/wasmer run --cranelift --net --volume "), "{text}");
    assert!(text.contains(&format!("--volume {}:/app", plan.tree.display())) && text.contains("/data/db --volume"), "{text}");
    assert!(text.contains(&format!("--volume {}:/run/secrets", secrets_dir.display())), "{text}");
    assert!(text.contains("--cwd /app") && text.contains("--env AZRUN_FAKE_APP_PORT=20007") && text.contains("--env HOST_SEEN=blog.test"), "{text}");
    assert!(text.contains(&format!("{} --entrypoint php -- -d opcache.memory_consumption=128 -d opcache.interned_strings_buffer=24 -d opcache.max_accelerated_files=20000 -S 127.0.0.1:20007 -t /app", tools.join(hex).display())), "{text}");
    assert!(!text.contains("the-secret-value") && !text.contains("AZRUN_TEST_SECRET"), "a secret is never a word of the command line: {text}");
    assert!(line.env.iter().any(|(name, value)| name == "AZRUN_TEST_SECRET" && value == "the-secret-value"));
    assert!(line.env.iter().any(|(name, _)| name == "WASMER_CACHE_DIR"));
    assert!(line.env.iter().all(|(name, _)| !name.starts_with("AZPROXY")), "no variable of the runner's own environment is passed on");
}

#[test]
fn each_wasmer_line_has_a_new_panic_tag_in_its_environment_and_not_on_its_line() {
    let scratch = Scratch::new("engine5");
    let mut plan = plan_in(scratch.path(), "");
    // a variable of the plan with the name of the tag, which goes into the environment of the engine as a secret does
    plan.run.env.push((crate::host_panic::TAG_ENV.to_string(), "${secret:APP_SECRET}".to_string()));
    let tools = scratch.path().join("tools");
    std::fs::create_dir_all(&tools).unwrap();
    let hex = "f201cfa808fb34f2aa284861ab11ea7c7186dde303024f945f13f0b137f9c407";
    std::fs::write(tools.join(hex), b"webc").unwrap();
    plan.run.program = Program::Package { tool: "php".to_string(), version: "8.3.2102".to_string(), sha256: format!("sha256-{hex}") };
    let engine = Engine::Wasmer { program: PathBuf::from("/opt/wasmer"), tools, compiler: "cranelift".to_string(), cache: scratch.path().join("cache") };
    let make = || line(&engine, &plan, &[], &scratch.path().join("s"), &scratch.path().join("r"), None, &["php".to_string()]).unwrap();
    let (one, two) = (make(), make());
    for made in [&one, &two] {
        let tag = made.panic_tag.clone().unwrap();
        assert!(crate::host_panic::is_tag(&tag), "{tag}");
        let tags: Vec<&str> = made.env.iter().filter(|(name, _)| name == crate::host_panic::TAG_ENV).map(|(_, value)| value.as_str()).collect();
        assert_eq!(tags, [tag.as_str()], "one tag in the environment of the engine, the plan's variable of the name replaced");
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
    plan.run.program = Program::Package { tool: "php".to_string(), version: "8.3.2102".to_string(), sha256: format!("sha256-{}", "ab".repeat(32)) };
    let engine = Engine::Wasmer { program: PathBuf::from("/opt/wasmer"), tools: scratch.path().join("tools"), compiler: "cranelift".to_string(), cache: scratch.path().join("cache") };
    let error = line(&engine, &plan, &[], &scratch.path().join("s"), &scratch.path().join("r"), Some(1), &["php".to_string()]).unwrap_err();
    assert!(error.contains("not in the tools folder") && error.contains(&"ab".repeat(32)), "{error}");
}

#[test]
fn a_job_has_no_port_and_an_empty_command_is_refused() {
    let scratch = Scratch::new("engine4");
    let plan = plan_in(scratch.path(), "");
    let job = line(&Engine::Direct, &plan, &[], &scratch.path().join("s"), &scratch.path().join("r"), None, &["x".to_string()]).unwrap();
    assert!(job.env.iter().all(|(name, _)| name != "AZRUN_FAKE_APP_PORT"), "the variable that holds the port of the server is left out of a job");
    assert!(job.env.iter().any(|(name, _)| name == "HOST_SEEN"));
    let error = line(&Engine::Direct, &plan, &[], &scratch.path().join("s"), &scratch.path().join("r"), None, &["x".to_string(), "${PORT}".to_string()]).unwrap_err();
    assert!(error.contains("PORT"), "{error}");
    assert!(line(&Engine::Direct, &plan, &[], &scratch.path().join("s"), &scratch.path().join("r"), Some(1), &[]).is_err());
}

#[test]
fn the_walls_of_an_app_name_its_own_folders_and_ports_only() {
    let scratch = Scratch::new("engine-walls");
    let plan = plan_in(scratch.path(), "");
    let mut folders = mounts(&plan);
    folders[1].persist = Some(crate::mounts::Persist { name: "db".to_string(), quota_mb: 8, exclusive: true, everywhere: false, live: true, behind: Some("/live/of/the/site".into()) });
    let walls = crate::walls::of(Path::new("/opt/wasmer"), Path::new("/tools"), Path::new("/cache"), &plan, &folders, Path::new("/run/v1"), Some(18_000));
    assert_eq!((walls.run, walls.bind, walls.connect), (vec![PathBuf::from("/opt/wasmer")], vec![18_000], vec![18_000]));
    assert_eq!(walls.write, [Path::new("/run/v1").to_path_buf(), "/cache".into(), plan.dir.join("db")]);
    assert!(walls.read.contains(&plan.tree) && walls.read.iter().chain(&walls.write).all(|path| path != Path::new("/live/of/the/site") && path != Path::new("/tools")), "{:?}", walls.read);
    // A job has no port of its own.
    let job = crate::walls::of(Path::new("/opt/wasmer"), Path::new("/tools"), Path::new("/cache"), &plan, &folders, Path::new("/run/v1"), None);
    assert!(job.bind.is_empty() && job.connect.is_empty());
}
