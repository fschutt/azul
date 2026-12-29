use super::*;

fn applied(rule: Rule) -> Applied {
    Applied { rule, native: false, version: 7, me: "me".to_string(), keeper: "keeper".to_string(), agent: false }
}

fn names(list: &[&str]) -> Option<BTreeSet<String>> {
    Some(list.iter().map(|name| name.to_string()).collect())
}

fn folder(name: &str) -> crate::scratch::Scratch {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target").join(format!("azci-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&path);
    std::fs::create_dir_all(&path).unwrap();
    crate::scratch::Scratch::new(path)
}

static LARGE: Size = Size { cores: 8, memory_mb: 32 << 10 };
static SMALL: Size = Size { cores: 2, memory_mb: 4 << 10 };

#[test]
fn the_kinds_of_a_command_are_read_from_its_programs() {
    for (command, builds, tests) in [
        ("echo hello", false, false),
        ("cp a b && tar cf x.tar b", false, false),
        ("cargo build", true, false),
        ("cargo test", false, true),
        ("cargo build && cargo test", true, true),
        ("gh release create v1 x.tar", true, false),
        // ways around the word at the front
        ("env A=1 cargo test", false, true),
        ("command cargo test", false, true),
        ("echo x | xargs cargo test", false, true),
        ("(cd a; timeout 60 cargo test)", false, true),
        ("x=$(cargo test)", false, true),
        // what nobody can read counts as both
        ("./run.sh", true, true),
        ("bash run.sh", true, true),
        ("bash -c 'cargo test'", true, true),
        (". ./env.sh", true, true),
        ("eval \"$X\"", true, true),
        ("$TOOL test", true, true),
        ("trap 'cargo test' EXIT", true, true),
        ("an-unknown-program", true, true),
        ("t() { cargo test; }; t", false, true),
        ("cargo package", true, false),
        // the judge calls them harmless and did not read what they start
        ("uv run pytest", true, true),
        ("python3 -m tox", true, true),
        ("python3 -m coverage run -m pytest", true, true),
        ("npm run build", true, true),
        ("rake package", true, true),
        // putting packages in place is neither
        ("npm ci", false, false),
        ("pip install x", false, false),
        ("python3 -m pip install x", false, false),
        ("uv sync", false, false),
        ("apt-get install -y x", false, false),
    ] {
        let kinds = kinds_of(command);
        assert_eq!((kinds.builds.is_some(), kinds.tests.is_some()), (builds, tests), "{command}: {kinds:?}");
    }
}

/// `light`, `unclear` or `heavy`.
fn word(weight: &Weight) -> &'static str {
    match weight {
        Weight::Light => "light",
        Weight::Unclear(_) => "unclear",
        Weight::Heavy(_) => "heavy",
    }
}

#[test]
fn heavy_runs_are_told_by_their_words_and_labels() {
    for (command, weight) in [
        ("cargo build", "light"),
        ("cargo test --lib", "light"),
        ("echo --release", "light"),
        ("git status && cp a b", "light"),
        ("t() { cargo test; }; t", "light"),
        ("cargo build --release", "heavy"),
        ("command cargo build --release", "heavy"),
        ("env A=1 cargo b -r", "heavy"),
        ("cargo test --workspace", "heavy"),
        ("cargo build --profile=dist", "heavy"),
        ("t() { cargo test --release; }; t", "heavy"),
        ("./x.sh; cargo build --release", "heavy"),
        ("docker build .", "heavy"),
        ("docker run image", "unclear"),
        ("qemu-system-x86_64 -m 512", "heavy"),
        ("qemu-kvm -m 512", "heavy"),
        ("cargo build \"--release\"", "heavy"),
        ("cargo install --path .", "heavy"),
        ("cargo bench", "heavy"),
        ("go build ./...", "heavy"),
        ("swift build -c release", "heavy"),
        ("dotnet publish -c Release", "heavy"),
        ("xvfb-run -a cargo test --workspace --release", "unclear"),
        ("cmake --build b --config Release", "unclear"),
        ("mvn package", "unclear"),
        ("cd web && ./build.sh", "unclear"),
        ("npm ci", "unclear"),
        ("pip install x", "light"),
        // what a heavy run hides in
        ("./ci/build.sh", "unclear"),
        ("bash ci/build.sh", "unclear"),
        ("bash -c 'cargo build --release'", "unclear"),
        (". ./env.sh", "unclear"),
        ("make release", "unclear"),
        ("npm run build", "unclear"),
        ("cargo build $FLAGS", "unclear"),
        ("cargo run -- --all", "heavy"),
        ("cargo run", "unclear"),
        ("eval \"$X\"", "unclear"),
        ("$TOOL build", "unclear"),
        ("an-unknown-program", "unclear"),
        ("/opt/tools/build", "unclear"),
    ] {
        assert_eq!(word(&kinds_of(command).weight), weight, "{command}");
    }
    for (label, heavy, compute) in [
        ("ubuntu-latest", false, false),
        ("ubuntu-24.04-arm", false, false),
        ("ubuntu-latest-4-cores", false, false),
        ("ubuntu-latest-8-cores", true, false),
        ("ubuntu-24.04-16core", true, false),
        ("macos-14-xlarge", true, false),
        ("[self-hosted, heavy]", true, false),
        ("[self-hosted, confidential]", false, true),
    ] {
        let mut kinds = Kinds::default();
        labels(label, &mut kinds);
        assert_eq!((word(&kinds.weight) == "heavy", kinds.compute.is_some()), (heavy, compute), "{label}");
    }
}

/// Read once for each call, the scripts would never be weighed to their end, and the job of a stranger would hold the machine.
#[test]
fn a_script_that_starts_itself_in_each_line_is_read_once_for_each_depth() {
    let asked = std::cell::Cell::new(0);
    let read = |_: &str| {
        asked.set(asked.get() + 1);
        Some(format!("{}cargo test\n", "bash a.sh\n".repeat(5_000)))
    };
    let mut kinds = Kinds::default();
    weigh_script("bash a.sh\nbash a.sh\n", Shell::Bash, Place { read: &read, depth: 0, moved: false }, &mut Seen::new(), &mut kinds);
    assert_eq!((asked.get(), word(&kinds.weight)), (MOST_DEPTH, "unclear"));
    // a heavy command of it is still seen
    let read = |path: &str| (path == "b.sh").then(|| "cargo build --release\n".to_string());
    weigh_script("bash gone.sh\nbash gone.sh\nbash b.sh\n", Shell::Bash, Place { read: &read, depth: 0, moved: false }, &mut Seen::new(), &mut kinds);
    assert_eq!(word(&kinds.weight), "heavy");
}

#[test]
fn every_step_of_a_workflow_job_counts() {
    let text = "on: push\njobs:\n  one:\n    runs-on: ubuntu-latest\n    steps:\n      - run: cargo build && cargo test\n      - run: ./s.sh\n  two:\n    runs-on: [self-hosted, heavy]\n    steps:\n      - run: cargo build\n";
    let keep = folder("rights-kinds");
    let workflow = crate::workflow::read(text, "ci.yml", &crate::workflow::Options::default()).unwrap();
    std::fs::write(keep.join("s.sh"), "echo a\n").unwrap();
    let one = kinds_of_job(&workflow, "one", &keep).unwrap();
    assert!(one.builds.is_some() && one.tests.is_some() && one.weight == Weight::Light, "{one:?}");
    let two = kinds_of_job(&workflow, "two", &keep).unwrap();
    assert!(two.builds.is_some() && two.tests.is_none() && word(&two.weight) == "heavy", "{two:?}");
    // the script of the checkout is read, and what it starts counts
    std::fs::write(keep.join("s.sh"), "cargo test\n").unwrap();
    let text = "on: push\njobs:\n  one:\n    runs-on: ubuntu-latest\n    steps:\n      - run: ./s.sh\n";
    let workflow = crate::workflow::read(text, "ci.yml", &crate::workflow::Options::default()).unwrap();
    assert!(kinds_of_job(&workflow, "one", &keep).unwrap().tests.is_some());
    for (script, weight) in [
        ("cargo test\n", "light"),
        ("#!/bin/sh\ncargo build --release\n", "heavy"),
        ("./again.sh\n", "heavy"),
        ("./gone.sh\n", "unclear"),
        ("./s.sh\n", "unclear"),
        ("#!/usr/bin/env python3\nimport os\n", "unclear"),
        ("../outside.sh\n", "unclear"),
    ] {
        std::fs::write(keep.join("s.sh"), script).unwrap();
        std::fs::write(keep.join("again.sh"), "docker build .\n").unwrap();
        assert_eq!(word(&kinds_of_job(&workflow, "one", &keep).unwrap().weight), weight, "{script}");
    }
    assert!(kinds_of_job(&workflow, "none", &keep).is_err());
    // a script of another folder is not the one of the same name at the top
    std::fs::write(keep.join("s.sh"), "echo a\n").unwrap();
    let step = |lines: &str| {
        let text = format!("on: push\njobs:\n  one:\n    runs-on: ubuntu-latest\n    steps:\n{lines}");
        kinds_of_job(&crate::workflow::read(&text, "ci.yml", &crate::workflow::Options::default()).unwrap(), "one", &keep).unwrap()
    };
    assert_eq!(step("      - run: ./s.sh\n"), Kinds::default());
    for lines in ["      - run: ./s.sh\n        working-directory: web\n", "      - run: cd web && ./s.sh\n", "      - run: |\n          pushd web\n          bash s.sh\n"] {
        let kinds = step(lines);
        assert!(kinds.builds.is_some() && kinds.tests.is_some() && word(&kinds.weight) == "unclear", "{lines}: {kinds:?}");
    }
    let image = step("      - uses: docker/build-push-action@v6\n");
    assert!(image.builds.is_some() && word(&image.weight) == "heavy", "{image:?}");
}

#[test]
fn a_job_of_a_file_is_judged_with_what_it_calls() {
    let keep = folder("rights-file");
    let flows = keep.join(".github/workflows");
    std::fs::create_dir_all(&flows).unwrap();
    std::fs::write(flows.join("ci.yml"), "on: push\njobs:\n  build:\n    runs-on: ubuntu-latest\n    steps:\n      - run: cargo build\n  all:\n    uses: ./.github/workflows/more.yml\n").unwrap();
    std::fs::write(flows.join("more.yml"), "on: workflow_call\njobs:\n  check:\n    runs-on: ubuntu-latest\n    steps:\n      - if: github.ref == 'x'\n        run: cargo test\n").unwrap();
    let builds_only = applied(Rule { tests: false, ..Rule::default() });
    let takes = |name: &str| builds_only.takes_job(Origin::Here, &flows.join("ci.yml"), name, &keep);
    assert_eq!(takes("build"), Ok(()));
    assert!(matches!(takes("all / check"), Err(Refusal::Kind { work: Work::Tests, settings: 7, .. })), "a job is what the workflow that it calls is");
}

#[test]
fn a_kind_that_is_off_is_refused_from_everybody() {
    let (build, test) = (kinds_of("cargo build"), kinds_of("cargo test"));
    let no_tests = applied(Rule { tests: false, ..Rule::default() });
    for origin in [Origin::Here, Origin::Ssh, Origin::Member("a")] {
        assert_eq!(no_tests.takes(&build, origin, LARGE), Ok(()));
        assert_eq!(no_tests.takes(&test, origin, LARGE), Err(Refusal::Kind { work: Work::Tests, command: "cargo test".to_string(), settings: 7 }));
        assert!(no_tests.takes(&kinds_of("./x.sh"), origin, LARGE).is_err(), "what cannot be read counts as a test too");
    }
    let nothing = applied(Rule { builds: false, tests: false, ..Rule::default() });
    assert_eq!(nothing.takes(&kinds_of("echo hello"), Origin::Here, LARGE), Err(Refusal::Closed { settings: 7 }));
    let sealed = Kinds { compute: Some("runs-on confidential".to_string()), ..Kinds::default() };
    assert!(matches!(applied(Rule::default()).takes(&sealed, Origin::Here, LARGE), Err(Refusal::Kind { work: Work::Compute, .. })));
    let on = applied(Rule { compute: true, ..Rule::default() }).takes(&sealed, Origin::Here, LARGE);
    assert!(matches!(on, Err(Refusal::NoHardware | Refusal::NoConfidential)), "{on:?}");
}

#[test]
fn heavy_runs_of_others_need_a_large_machine_until_the_owner_decides() {
    let heavy = kinds_of("cargo build --release");
    let by_size = applied(Rule::default());
    assert_eq!(by_size.takes(&heavy, Origin::Member("a"), LARGE), Ok(()));
    assert!(matches!(by_size.takes(&heavy, Origin::Member("a"), SMALL), Err(Refusal::TooHeavy { .. })));
    assert!(by_size.takes(&heavy, Origin::Ssh, SMALL).is_err());
    assert_eq!(by_size.takes(&heavy, Origin::Here, SMALL), Ok(()), "the person at a small machine builds what they want");
    assert_eq!(applied(Rule { heavy: Some(true), ..Rule::default() }).takes(&heavy, Origin::Member("a"), SMALL), Ok(()));
    let off = applied(Rule { heavy: Some(false), ..Rule::default() });
    assert!(matches!(off.takes(&heavy, Origin::Here, LARGE), Err(Refusal::Kind { work: Work::Heavy, .. })));
    // where they are off, a script that nobody read does not run; where only the size decides, it does
    let script = kinds_of("./ci/build.sh");
    assert!(matches!(off.takes(&script, Origin::Member("a"), LARGE), Err(Refusal::Unclear { .. })));
    assert_eq!(by_size.takes(&script, Origin::Member("a"), SMALL), Ok(()));
    assert!(Size { cores: 4, memory_mb: 7_700 }.takes_heavy(), "a machine that is sold with 8 GB");
    assert!(!Size { cores: 4, memory_mb: 4_000 }.takes_heavy());
}

#[test]
fn who_may_send_is_told_by_the_key() {
    let all = applied(Rule::default());
    assert_eq!(all.takes_from(Origin::Member("a")), Ok(()));
    assert_eq!(all.takes_from(Origin::Ssh), Ok(()));
    let some = applied(Rule { senders: names(&["a"]), ..Rule::default() });
    for (origin, may) in [(Origin::Here, true), (Origin::Member("a"), true), (Origin::Member("me"), true), (Origin::Member("keeper"), true), (Origin::Member("b"), false), (Origin::Member("A"), false), (Origin::Ssh, false)] {
        assert_eq!(some.takes_from(origin).is_ok(), may, "{origin:?}");
    }
}

#[test]
fn a_secret_under_another_spelling_is_another_secret() {
    let some = applied(Rule { secrets: names(&["DEPLOY"]), ..Rule::default() });
    assert_eq!(some.may_see("DEPLOY"), Ok(()));
    for name in ["deploy", "DEPLOY ", "DEPLOY_", "Deploy", ""] {
        assert!(some.may_see(name).is_err(), "{name:?}");
    }
    assert_eq!(some.may_see_all(["DEPLOY", "TOKEN"]), Err(Refusal::Secret { name: "TOKEN".to_string(), settings: 7 }));
    assert_eq!(Standing::Member(some.clone()).denied(["A", "DEPLOY", "B"]).iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>(), ["A", "B"]);
    assert!(applied(Rule { secrets: names(&[]), ..Rule::default() }).may_see("DEPLOY").is_err());
    assert_eq!(applied(Rule::default()).may_see("DEPLOY"), Ok(()));
}

#[test]
fn a_secret_is_open_only_when_the_file_the_approval_and_the_settings_all_open_it() {
    let text = r#"{"version": 1, "secrets": {"from": {"KEY": {"vault": "store", "path": "KEY"}}}}"#;
    for (file, approval, settings) in (0..8).map(|n| (n & 1 != 0, n & 2 != 0, n & 4 != 0)) {
        let read = |has: bool| crate::azci_json::read(if has { text } else { r#"{"version": 1}"# }).unwrap();
        let rules = crate::azci_json::tests::rules(&read(approval), Some(&read(file)));
        let applied = applied(Rule { secrets: if settings { names(&["KEY"]) } else { names(&[]) }, ..Rule::default() });
        let open = rules.from_stores().iter().any(|(name, ..)| name == "KEY" && applied.may_see(name).is_ok());
        assert_eq!(open, file && approval && settings, "file {file}, approval {approval}, settings {settings}");
    }
}

#[test]
fn only_hardware_that_can_do_it_is_told_so() {
    for (files, can) in [
        (Vec::<(&str, &str)>::new(), false),
        (vec![("dev/kvm", ""), ("sys/module/kvm_amd/parameters/sev_snp", "Y\n")], true),
        (vec![("sys/module/kvm_amd/parameters/sev_snp", "Y\n")], false),
        (vec![("dev/kvm", ""), ("sys/module/kvm_amd/parameters/sev_snp", "N\n")], false),
        (vec![("dev/kvm", ""), ("sys/module/kvm_intel/parameters/tdx", "1\n")], true),
        (vec![("dev/tdx_guest", "")], true),
    ] {
        let root = folder("rights-compute");
        for (file, text) in &files {
            let path = root.join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        assert_eq!(compute_hardware_in(&root) == Compute::Possible, can, "{files:?}");
    }
}

#[test]
fn a_run_asks_a_machine_only_for_what_it_said_it_takes() {
    let part = |builds: bool, tests: bool, heavy: &str| serde_json::json!({"epoch": 3, "builds": builds, "tests": tests, "heavy": heavy, "fault": null, "refuses": null});
    let builds = Takes::of(&part(true, false, "off"));
    assert_eq!(builds.takes(&kinds_of("cargo build")), Ok(()));
    assert!(matches!(builds.takes(&kinds_of("cargo test")), Err(Refusal::Kind { work: Work::Tests, settings: 3, .. })));
    assert!(matches!(builds.takes(&kinds_of("cargo build --release")), Err(Refusal::Kind { work: Work::Heavy, .. })));
    assert!(matches!(Takes::of(&part(true, true, "small")).takes(&kinds_of("cargo build --release")), Err(Refusal::TooHeavy { .. })));
    assert_eq!(Takes::of(&part(true, true, "taken")).takes(&kinds_of("cargo test --release")), Ok(()));
    assert_eq!(Takes::of(&part(false, false, "taken")).any(), Err(Refusal::Closed { settings: 3 }));
    // a machine whose settings cannot be read, one that says something new, and an answer without the part take nothing
    let broken = Takes::of(&serde_json::json!({"epoch": 0, "fault": Fault::Gone { seen: 3 }.to_json()}));
    assert_eq!(broken.takes(&Kinds::default()), Err(Refusal::Unreadable(Fault::Gone { seen: 3 })));
    for part in [serde_json::Value::Null, part(true, true, "sometimes"), serde_json::json!({"builds": true, "tests": true, "heavy": true})] {
        assert_eq!(Takes::of(&part).takes(&Kinds::default()), Err(Refusal::Unknown), "{part}");
    }
    assert_eq!(Takes::of(&serde_json::json!({"builds": true, "tests": true, "heavy": "taken", "refuses": Refusal::Agent.to_json()})), Takes::None(Refusal::Agent));
    assert_eq!(Takes::default().takes(&kinds_of("cargo test")), Ok(()), "a machine that has not answered yet is asked");
}

#[test]
fn an_agent_sends_runs_and_takes_none() {
    let agent = Applied { agent: true, ..applied(Rule::default()) };
    for origin in [Origin::Member("a"), Origin::Member("keeper"), Origin::Ssh] {
        assert_eq!(agent.takes_from(origin), Err(Refusal::Agent));
    }
    assert_eq!(agent.takes_from(Origin::Here), Ok(()));
}
