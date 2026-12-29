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
fn no_command_puts_a_repository_on_a_list_of_this_machine() {
    let root = Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-native-repo-{}", std::process::id())));
    let store = Store { root: root.to_path_buf() };
    for words in [&["allow", "repo", "alice/shop"][..], &["allow", "repo", "alice/shop", "--yes"], &["forbid", "repo", "alice/shop"]] {
        assert!(command(&store, &words.iter().map(|word| (*word).to_string()).collect::<Vec<_>>()).is_err(), "{words:?}");
    }
    assert!(!native_linux::list_path(&store.root).exists());
}

#[test]
fn a_yes_holds_for_the_repository_that_it_names() {
    let mut list = native_linux::List::default();
    assert_eq!(said_for(&list, Some("alice/shop")), Yes::NotSaid);
    list.run_as_me.insert(native_linux::repo_name("Alice/Shop").unwrap());
    let list = native_linux::List::parse(&native_linux::List { macos: Some(Allowed { busy_load: 1.0, free_memory: 5 }), ..list }.to_text());
    assert_eq!((said_for(&list, Some("alice/shop")), said_for(&list, Some("ALICE/shop"))), (Yes::Said, Yes::Said));
    for other in [Some("alice/shop2"), Some("bob/shop"), Some("alice"), None] {
        assert_eq!(said_for(&list, other), Yes::NotSaid, "{other:?}");
    }
    for no_name in ["", "/", "a/", "/b", "a/b/c", "a b/c", "a/b\nmacos"] {
        assert_eq!(native_linux::repo_name(no_name), None, "{no_name:?}");
    }
}
