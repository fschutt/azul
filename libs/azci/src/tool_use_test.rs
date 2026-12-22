use super::*;
use crate::scratch::{Held, Scratch};

/// The SHA-384 of "hello world".
const DIGEST: &str = "sha384:fdbd8e75a67f29f701a4e040385e2e23986303ea10239211af907fcbb83578b3\
                      e417cb71ce646efd0819dd8c088de1bd";

fn store(name: &str) -> Held<Store> {
    let root = Scratch::new(PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target")
        .join(format!("azci-tool-use-{name}-{}", std::process::id())));
    Held::new(Store { root: root.to_path_buf() }, root)
}

#[test]
fn a_tool_is_written_down_and_read_back() {
    let used = Used { name: "g++".to_string(), digest: DIGEST.to_string(), package: false };
    assert_eq!(Used::parse(&used.to_text()), Some(used));
    for bad in [
        format!("webc:../x:{DIGEST}"),
        format!("webc:.hidden:{DIGEST}"),
        format!("webc:a\"b:{DIGEST}"),
        format!("exe:grep:{DIGEST}"),
        "webc:grep:sha384:abc".to_string(),
        "webc:grep".to_string(),
    ] {
        assert_eq!(Used::parse(&bad), None, "{bad}");
    }
}

#[test]
fn a_file_is_kept_only_with_its_digest() {
    let store = store("take");
    let used = Used { name: "grep".to_string(), digest: DIGEST.to_string(), package: true };
    assert!(!has(&store, &used));
    let why = take(&store, &used, &b"hello wOrld"[..]).unwrap_err();
    assert!(why.contains("does not have its digest"), "{why}");
    assert!(!has(&store, &used));
    take(&store, &used, &b"hello world"[..]).unwrap();
    assert!(has(&store, &used));
}

#[test]
fn a_job_is_given_the_base_besides_what_it_names() {
    let names = |list: &[&str]| list.iter().map(|n| n.to_string()).collect::<Vec<_>>();
    let besides = |list: &[&str]| base_besides(&names(list)).iter().map(|base| base.tool).collect::<Vec<_>>();
    assert_eq!(besides(&[]), ["azci-bash", "coreutils", "wasix-coreutils", "wasix-dash"]);
    assert_eq!(besides(&["grep"]), ["azci-bash", "coreutils", "wasix-coreutils", "wasix-dash"]);
    assert_eq!(besides(&["coreutils", "grep"]), ["azci-bash", "wasix-coreutils", "wasix-dash"]);
    assert_eq!(besides(&["azci-bash", "coreutils", "wasix-coreutils", "wasix-dash"]), Vec::<&str>::new());
}

fn used(name: &str) -> Used {
    Used { package: true, name: name.to_string(), digest: "sha384:aa".to_string() }
}

#[test]
fn a_base_that_the_store_lacks_ends_the_job_with_a_blocker() {
    let mut tools = vec![used("grep")];
    let ended = settle_base(Err("the tool store lacks bash".to_string()), false, false, &mut tools).expect_err("the job ends");
    assert!(ended.starts_with("the tool store lacks bash\n"), "{ended}");
    assert!(ended.contains("blocker base-pin-unavailable"), "{ended}");
    assert!(ended.contains("AZCI_BASE_REGISTRY=1"), "{ended}");
    assert_eq!(tools.len(), 1);
}

#[test]
fn a_user_store_that_lacks_the_base_ends_the_job_and_the_registry_is_the_one_way_on() {
    let mut tools = Vec::new();
    let ended = settle_base(Err("x".to_string()), true, true, &mut tools).expect_err("an own store ends the job");
    assert!(ended.contains("only your tool store is asked"), "{ended}");
    assert!(settle_base(Err("x".to_string()), false, true, &mut tools).is_ok());
    assert!(tools.is_empty());
}

#[test]
fn a_base_that_came_joins_the_tools_of_the_job() {
    let mut tools = vec![used("grep")];
    settle_base(Ok(vec![used("bash"), used("coreutils")]), false, false, &mut tools).expect("joins");
    assert_eq!(tools.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), ["grep", "bash", "coreutils"]);
}

/// The digests of the shells that lose the failures of a pipeline: none of them may be the base again.
const FAULTY: [&str; 2] = [
    "sha384:c25464c931e6557a1ecbcdb755076eb230029260a0c19faf6933b39036ffdce16ce02f6bdf2d427b2676651f1237b55a",
    "sha384:99f5314da4ec8bdb988aed2cf99ac61de284122e420ed41e6a8b439c6fb68bf5efe99b7e32858a4fea32775f4949a1a0",
];

#[test]
fn the_base_is_no_shell_that_loses_a_failure_and_has_a_name_of_its_own() {
    assert!(BASE.iter().all(|base| !FAULTY.contains(&base.digest)));
    // an azci from before takes the highest version of the name `bash` in the store and refuses any file but its own pin
    assert!(BASE.iter().all(|base| base.tool != "bash"));
}

#[cfg(unix)]
#[test]
fn the_shell_check_ends_a_job_on_a_faulty_shell_only() {
    let run = |script: &str| std::process::Command::new("bash").args(["-c", script]).output().unwrap();
    let good = run(&handed_command("exit 7"));
    assert_eq!(good.status.code(), Some(7), "{good:?}");
    assert!(good.stderr.is_empty(), "{good:?}");
    // a shell without pipefail stands for the faulty one
    let bad = run(&handed_command("echo ran; exit 0").replace("set -o pipefail; ", ""));
    assert_eq!(bad.status.code(), Some(125), "{bad:?}");
    assert!(bad.stdout.is_empty() && String::from_utf8_lossy(&bad.stderr).contains("Update azci on this machine"), "{bad:?}");
    // the check leaves the options of the shell as they were
    assert_eq!(run(&handed_command("false | true")).status.code(), Some(0));
    assert_eq!(handed_command("@linux make"), "@linux make");
    assert_eq!((received_command(&handed_command("make test")).as_str(), received_command("make test").as_str()), ("make test", "make test"));
}

#[test]
fn the_pinned_base_of_a_handed_job_stands_on_its_pins() {
    let store = store("handed-base");
    let base: Vec<Used> = BASE.iter().map(|b| Used { name: b.tool.to_string(), digest: b.digest.to_string(), package: true }).collect();
    assert!(judge_handed(&store, &base).is_ok(), "no list and no network is asked for the base");
}

#[test]
fn a_single_program_has_a_command_for_each_program_that_the_tool_installs() {
    let commands = |tool: &str| manifest(tool).split("[[command]]").skip(1).map(|part| part.split('"').nth(1).unwrap().to_string()).collect::<Vec<_>>();
    assert_eq!(commands("gpg-sign"), ["gpg-sign", "gpg", "gpg2"]);
    assert_eq!(commands("wasix-ruff"), ["wasix-ruff", "ruff"]);
    assert_eq!(commands("jq"), ["jq"]);
    assert_eq!(commands("a-tool-of-the-user"), ["a-tool-of-the-user"]);
}
