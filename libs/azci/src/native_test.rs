use super::*;
use crate::scratch::Scratch;

#[test]
fn only_a_step_that_names_a_runner_type_is_native() {
    assert_eq!(parse_step("cargo build"), None);
    assert_eq!(parse_step("echo @macos"), None);
    assert_eq!(parse_step("@macos  target/t --quiet"), Some(("macos", "target/t --quiet")));
    assert_eq!(parse_step("@windows"), Some(("windows", "")));
}

#[test]
fn what_is_allowed_is_read_back_and_an_empty_file_allows_nothing() {
    let allowed = Allowed { busy_load: 1.5, free_memory: 5 };
    assert_eq!(Allowed::parse(&allowed.to_text()), Some(allowed));
    assert_eq!(Allowed::parse(""), None);
    assert_eq!(Allowed::parse("linux\n"), None);
}

#[test]
fn the_free_memory_is_read_from_what_the_mac_says() {
    let pressure = "The system has 8589934592 (524288 pages).\n\
                    System-wide memory free percentage: 63%\n";
    assert_eq!(parse_free_memory(pressure), Some(63));
    assert_eq!(parse_free_memory("nothing"), None);
}

#[cfg(unix)]
#[test]
fn a_native_step_runs_only_files_of_its_folder() {
    let base = Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/azci-native-test")
        .join(std::process::id().to_string()));
    let folder = base.join("work");
    fs::create_dir_all(folder.join("sub")).expect("folder");
    fs::write(folder.join("sub/test"), "x").expect("file");
    fs::write(base.join("outside"), "x").expect("file");
    std::os::unix::fs::symlink(base.join("outside"), folder.join("link")).expect("link");
    assert!(program_in(&folder, "sub/test").is_ok());
    for refused in ["../outside", "link", "/bin/sh", "sub", "missing"] {
        assert!(program_in(&folder, refused).is_err(), "{refused}");
    }
}

#[test]
fn a_repository_goes_on_the_list_only_after_a_yes_to_the_sentence_that_says_what_it_opens() {
    let mut asked = Vec::new();
    assert!(allow_repo("alice/shop", true, &mut |text| {
        asked.push(text.to_string());
        true
    })
    .is_ok());
    assert_eq!(asked, ["Who can push to alice/shop can run any program on this machine as this user. Allow it? [y/N] "]);
    assert!(allow_repo("alice/shop", true, &mut |_| false).is_err());
    let why = allow_repo("alice/shop", false, &mut |_| panic!("nobody is there to ask")).unwrap_err();
    assert!(why.contains("can run any program") && why.contains("--yes"), "{why}");
    assert!(is_yes("Y\n") && is_yes(" yes ") && !is_yes("\n") && !is_yes("") && !is_yes("no") && !is_yes("yo"));
}

#[test]
fn a_script_allows_and_forbids_a_repository_with_its_words() {
    let root = Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-native-repo-{}", std::process::id())));
    let store = Store { root: root.to_path_buf() };
    let run = |words: &[&str]| command(&store, &words.iter().map(|word| (*word).to_string()).collect::<Vec<_>>());
    run(&["allow", "repo", "Alice/Shop", "--yes"]).unwrap();
    run(&["allow", "repo", "alice/shop", "--yes"]).unwrap();
    assert_eq!(native_linux::read(&store.root).0.repos, ["alice/shop"]);
    assert!(run(&["allow", "repo", "alice", "--yes"]).is_err());
    assert!(run(&["allow", "repo", "alice/shop", "--force"]).is_err());
    assert!(run(&["forbid", "repo", "alice/shop", "--yes"]).is_err());
    run(&["forbid", "repo", "alice/shop"]).unwrap();
    assert!(native_linux::read(&store.root).0.repos.is_empty());
}
