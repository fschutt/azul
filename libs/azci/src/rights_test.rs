use super::*;

fn applied(rule: Rule) -> Applied {
    Applied { rule, version: 7, me: "me".to_string(), keeper: "keeper".to_string(), agent: false }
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
    ] {
        let kinds = kinds_of(command);
        assert_eq!((kinds.builds, kinds.tests), (builds, tests), "{command}: {}", kinds.why);
    }
}

#[test]
fn heavy_runs_are_told_by_their_words_and_labels() {
    for (command, heavy) in [
        ("cargo build", false),
        ("cargo build --release", true),
        ("cargo test --workspace", true),
        ("cargo build --profile=dist", true),
        ("docker build .", true),
        ("docker ps", false),
        ("qemu-system-x86_64 -m 512", true),
        ("echo --release", false),
    ] {
        assert_eq!(kinds_of(command).heavy, heavy, "{command}");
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
        assert_eq!((kinds.heavy, kinds.compute), (heavy, compute), "{label}");
    }
}

#[test]
fn every_step_of_a_workflow_job_counts() {
    let text = "on: push\njobs:\n  one:\n    runs-on: ubuntu-latest\n    steps:\n      - run: cargo build && cargo test\n      - run: ./s.sh\n  two:\n    runs-on: [self-hosted, heavy]\n    steps:\n      - run: cargo build\n";
    let keep = folder("rights-kinds");
    let workflow = crate::workflow::read(text, "ci.yml", &crate::workflow::Options::default()).unwrap();
    std::fs::write(keep.join("s.sh"), "echo a\n").unwrap();
    let one = kinds_of_job(&workflow, "one", &keep).unwrap();
    assert!(one.builds && one.tests && !one.heavy, "{one:?}");
    let two = kinds_of_job(&workflow, "two", &keep).unwrap();
    assert!(two.builds && !two.tests && two.heavy, "{two:?}");
    // the script of the checkout is read, and what it starts counts
    std::fs::write(keep.join("s.sh"), "cargo test\n").unwrap();
    let text = "on: push\njobs:\n  one:\n    runs-on: ubuntu-latest\n    steps:\n      - run: ./s.sh\n";
    let workflow = crate::workflow::read(text, "ci.yml", &crate::workflow::Options::default()).unwrap();
    assert!(kinds_of_job(&workflow, "one", &keep).unwrap().tests);
    assert!(kinds_of_job(&workflow, "none", &keep).is_err());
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
    assert!(takes("all / check").unwrap_err().contains("no tests"), "a job is what the workflow that it calls is");
}

#[test]
fn a_kind_that_is_off_is_refused_from_everybody() {
    let (build, test) = (kinds_of("cargo build"), kinds_of("cargo test"));
    let no_tests = applied(Rule { tests: false, ..Rule::default() });
    for origin in [Origin::Here, Origin::Ssh, Origin::Member("a")] {
        assert_eq!(no_tests.takes(&build, origin, LARGE), Ok(()));
        let why = no_tests.takes(&test, origin, LARGE).unwrap_err();
        assert!(why.contains("no tests") && why.contains("version 7") && why.contains("cargo test"), "{why}");
        assert!(no_tests.takes(&kinds_of("./x.sh"), origin, LARGE).is_err(), "what cannot be read counts as a test too");
    }
    let nothing = applied(Rule { builds: false, tests: false, ..Rule::default() });
    assert!(nothing.takes(&kinds_of("echo hello"), Origin::Here, LARGE).is_err());
    assert!(applied(Rule::default()).takes(&Kinds { compute: true, ..Kinds::default() }, Origin::Here, LARGE).unwrap_err().contains("confidential"));
}

#[test]
fn heavy_runs_of_others_need_a_large_machine_until_the_owner_decides() {
    let heavy = kinds_of("cargo build --release");
    let by_size = applied(Rule::default());
    assert_eq!(by_size.takes(&heavy, Origin::Member("a"), LARGE), Ok(()));
    assert!(by_size.takes(&heavy, Origin::Member("a"), SMALL).is_err());
    assert!(by_size.takes(&heavy, Origin::Ssh, SMALL).is_err());
    assert_eq!(by_size.takes(&heavy, Origin::Here, SMALL), Ok(()), "the person at a small machine builds what they want");
    assert_eq!(applied(Rule { heavy: Some(true), ..Rule::default() }).takes(&heavy, Origin::Member("a"), SMALL), Ok(()));
    assert!(applied(Rule { heavy: Some(false), ..Rule::default() }).takes(&heavy, Origin::Here, LARGE).is_err());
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
    assert!(some.may_see_all(["DEPLOY", "TOKEN"]).unwrap_err().contains("TOKEN"));
    assert_eq!(some.denied(["A", "DEPLOY", "B"]).iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>(), ["A", "B"]);
    assert!(applied(Rule { secrets: names(&[]), ..Rule::default() }).may_see("DEPLOY").is_err());
    assert_eq!(applied(Rule::default()).may_see("DEPLOY"), Ok(()));
}

#[test]
fn a_secret_is_open_only_when_the_file_the_approval_and_the_settings_all_open_it() {
    let text = r#"{"version": 1, "secrets": {"from": {"KEY": {"vault": "store", "path": "KEY"}}}}"#;
    let lines: BTreeSet<String> = crate::azci_json::read(text).unwrap().asks.iter().map(ToString::to_string).collect();
    for (file, approval, settings) in (0..8).map(|n| (n & 1 != 0, n & 2 != 0, n & 4 != 0)) {
        let asked = crate::azci_json::read(if file { text } else { r#"{"version": 1}"# }).unwrap();
        let approved = if approval { lines.clone() } else { BTreeSet::new() };
        let rules = crate::azci_json::Rules::of(Some(&asked), &approved);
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
        assert_eq!(compute_possible_in(&root).is_ok(), can, "{files:?}");
    }
}

#[test]
fn a_run_asks_a_machine_only_for_what_it_said_it_takes() {
    let part = |tests: bool, heavy: bool| serde_json::json!({"builds": true, "tests": tests, "heavy": heavy, "why": null, "refuses": null});
    let builds = Takes::of(&part(false, false));
    assert_eq!(builds.takes(&kinds_of("cargo build")), Ok(()));
    assert!(builds.takes(&kinds_of("cargo test")).unwrap_err().contains("no tests"));
    assert!(builds.takes(&kinds_of("cargo build --release")).unwrap_err().contains("heavy"));
    assert_eq!(Takes::of(&part(true, true)).takes(&kinds_of("cargo test --release")), Ok(()));
    // a machine whose settings cannot be read, and an answer without the part, take nothing
    let broken = Takes::of(&serde_json::json!({"epoch": 0, "why": "the settings are gone"}));
    assert_eq!(broken.takes(&Kinds::default()), Err("the settings are gone".to_string()));
    assert!(Takes::of(&serde_json::Value::Null).takes(&Kinds::default()).is_err());
    assert_eq!(Takes::default().takes(&kinds_of("cargo test")), Ok(()), "a machine that has not answered yet is asked");
}

#[test]
fn an_agent_sends_runs_and_takes_none() {
    let agent = Applied { agent: true, ..applied(Rule::default()) };
    assert!(agent.takes_from(Origin::Member("a")).unwrap_err().contains("agent"));
    assert!(agent.takes_from(Origin::Member("keeper")).is_err());
    assert_eq!(agent.takes_from(Origin::Here), Ok(()));
}
