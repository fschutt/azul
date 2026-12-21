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
    assert_eq!(base_besides(&[]), ["bash", "coreutils"]);
    assert_eq!(base_besides(&names(&["grep"])), ["bash", "coreutils"]);
    assert_eq!(base_besides(&names(&["coreutils", "grep"])), ["bash"]);
    assert_eq!(base_besides(&names(&["bash", "coreutils"])), Vec::<String>::new());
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

#[test]
fn the_pinned_base_of_a_handed_job_stands_on_its_pins() {
    let store = store("handed-base");
    let base: Vec<Used> = BASE.iter().map(|b| Used { name: b.tool.to_string(), digest: b.digest.to_string(), package: true }).collect();
    assert!(judge_handed(&store, &base).is_ok(), "no list and no network is asked for the base");
}
