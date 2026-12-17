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
