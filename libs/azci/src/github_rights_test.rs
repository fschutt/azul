use super::*;

#[test]
fn the_rights_of_a_job_are_its_own_or_those_of_the_file() {
    let root = crate::scratch::Scratch::new(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-rights-{}", std::process::id())));
    std::fs::create_dir_all(&*root).unwrap();
    let file = root.join("ci.yml");
    let of = |text: &str, job: &str| {
        std::fs::write(&file, text).unwrap();
        Rights::of(file.to_str().unwrap(), job)
    };
    let text = "on: push\npermissions:\n  contents: read\njobs:\n  a:\n    permissions:\n      contents: write\n      issues: write\n  b: {}\n  c:\n    permissions: write-all\n  d:\n    permissions: {}\n  e:\n    permissions: read-all\n";
    assert_eq!(of(text, "a"), Rights::Writes(vec!["contents".to_string(), "issues".to_string()]));
    assert_eq!(of(text, "b"), Rights::Writes(Vec::new()));
    assert_eq!(of(text, "c"), Rights::All);
    assert_eq!((of(text, "d"), of(text, "e")), (Rights::Writes(Vec::new()), Rights::Writes(Vec::new())));
    assert_eq!(of("on: push\njobs: { a: {} }\n", "a"), Rights::Unsaid);
    assert_eq!(Rights::of("/there/is/no/file.yml", "a"), Rights::Unsaid);
}

#[test]
fn a_call_that_writes_needs_the_right_of_its_kind() {
    let rights = Rights::Writes(vec!["issues".to_string()]);
    assert_eq!(rights.may_write(scopes(&["issues", "1", "comments"])), Some(true));
    assert_eq!(rights.may_write(scopes(&["releases"])), Some(false));
    assert_eq!(rights.may_write(scopes(&["actions", "workflows", "x", "dispatches"])), Some(false));
    assert_eq!(Rights::All.may_write(scopes(&["what", "ever"])), Some(true));
    assert_eq!(Rights::Unsaid.may_write(scopes(&["releases"])), None);
}

#[test]
fn a_checkout_says_whether_it_keeps_the_login() {
    let folder = crate::scratch::Scratch::new(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-login-{}", std::process::id())));
    std::fs::create_dir_all(&*folder).unwrap();
    let of = |steps: &str| {
        let file = folder.join("ci.yml");
        std::fs::write(&file, format!("on: push\njobs:\n  a:\n    steps:\n{steps}")).unwrap();
        keeps_no_login(file.to_str().unwrap(), "a")
    };
    let (kept, not) = ("      - uses: actions/checkout@v4\n", "      - uses: actions/checkout@v4\n        with: { persist-credentials: false }\n");
    assert!(of(not) && of(&not.replace("false", "'false'")));
    assert!(!of(kept) && !of(&format!("{kept}{not}")) && !of("      - run: git push\n"));
    assert!(!keeps_no_login("/there/is/no/file.yml", "a"));
}
