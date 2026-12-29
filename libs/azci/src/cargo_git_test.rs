use super::*;

static LOCK: &str = r#"version = 4

[[package]]
name = "itoa"
version = "1.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "00"

[[package]]
name = "slides"
version = "0.1.0"
source = "git+https://someone:word@example.org/team/office?rev=0a1b#0a1b2c3d"

[[package]]
name = "sheets"
version = "0.1.0"
source = "git+https://someone:word@example.org/team/office?rev=0a1b#0a1b2c3d"

[[package]]
name = "own"
version = "0.1.0"
"#;

fn cargo(line: &str) -> Command {
    crate::shell::commands(line, crate::shell::Shell::of(None, false)).into_iter().next().unwrap()
}

fn office() -> Vec<Repository> {
    vec![Repository { address: "https://example.org/team/office".to_string(), package: "sheets".to_string(), packages: 2 }]
}

#[test]
fn a_lock_file_names_its_git_repositories_without_a_login() {
    assert_eq!(of_lock(LOCK), Ok(office()));
    assert!(matches!(of_lock("not a lock file ["), Err(NoLock::NotToml(_))));
}

#[test]
fn a_fetch_gets_every_commit_with_the_address_as_it_stands() {
    let (old, new) = ("0a".repeat(20), "0b".repeat(20));
    let package = |name: &str, source: &str| format!("[[package]]\nname = \"{name}\"\nversion = \"1.0.0\"\nsource = \"{source}\"\n\n");
    let office = "git+https://someone:word@example.org/team/office";
    let lock = [
        package("slides", &format!("{office}?branch=main#{new}")),
        package("sheets", &format!("{office}?rev=0B0B#{}", new.to_uppercase())),
        package("letters", &format!("{office}#{old}")),
        package("itoa", "registry+https://github.com/rust-lang/crates.io-index"),
    ];
    let address = "https://someone:word@example.org/team/office".to_string();
    let source = |commit: &str, package: &str| Source { address: address.clone(), commit: commit.to_string(), package: package.to_string() };
    assert_eq!(sources(&lock.concat()), Ok(vec![source(&old, "letters"), source(&new, "sheets")]));
    // a sentence stops after a few repositories, a fetch does not
    let many: String = (0..30).map(|at| package(&format!("p{at}"), &format!("git+https://example.org/r{at}#{old}"))).collect();
    assert_eq!((sources(&many).unwrap().len(), of_lock(&many).unwrap().len()), (30, MOST_REPOSITORIES));
}

#[test]
fn a_lock_file_that_does_not_name_its_commits_is_an_error() {
    assert_eq!(sources("version = 4\n"), Ok(vec![]));
    assert!(matches!(sources("not a lock file ["), Err(NoLock::NotToml(_))));
    // LOCK has a short id, and here the id is missing, or is no id
    assert_eq!(sources(LOCK), Err(NoLock::NoCommit { package: "slides".to_string() }));
    for end in [String::new(), "#".to_string(), format!("#{}", "zz".repeat(20))] {
        let lock = format!("[[package]]\nname = \"b\"\nversion = \"1.0.0\"\nsource = \"git+https://example.org/b?branch=main{end}\"\n");
        assert_eq!(sources(&lock), Err(NoLock::NoCommit { package: "b".to_string() }), "{end}");
    }
}

#[test]
fn a_command_needs_the_repositories_of_the_lock_file_above_its_package() {
    let root = crate::scratch::Scratch::new(std::env::temp_dir().join(format!("azci-cargo-git-{}", std::process::id())));
    std::fs::create_dir_all(root.join("tools/one")).unwrap();
    std::fs::create_dir_all(root.join("alone")).unwrap();
    std::fs::write(root.join("Cargo.lock"), LOCK).unwrap();
    std::fs::write(root.join("alone/Cargo.lock"), "version = 4\n").unwrap();
    let of = |folder: &Folder, line: &str| Locks::default().needed(&root, folder, &cargo(line), crate::inventory::cargo_subcommand(&cargo(line)).unwrap());
    let top = Folder::default();
    assert_eq!(of(&top, "cargo check -p own"), Ok(office()));
    assert_eq!(of(&top.enter("tools/one"), "cargo test"), Ok(office()));
    assert_eq!(of(&top, "cargo build --manifest-path tools/one/Cargo.toml"), Ok(office()));
    // a package with a lock file of its own, a command that reads no package, and a folder that only the run knows
    assert_eq!(of(&top.enter("alone"), "cargo build"), Ok(vec![]));
    assert_eq!(of(&top, "cargo build --manifest-path=alone/Cargo.toml"), Ok(vec![]));
    assert_eq!(of(&top, "cargo fmt --check"), Ok(vec![]));
    assert_eq!(of(&top.enter("$DIR"), "cargo build"), Ok(vec![]));
    // a lock file that says nothing is an error with its name, and the one above does not take its place
    std::fs::create_dir_all(root.join("folder/Cargo.lock")).unwrap();
    std::fs::create_dir_all(root.join("broken")).unwrap();
    std::fs::write(root.join("broken/Cargo.lock"), "not a lock file [").unwrap();
    for at in ["folder", "broken"] {
        let why = of(&top.enter(at), "cargo build").unwrap_err();
        assert!(why.starts_with(at) && why.contains("Cargo.lock: it cannot be read"), "{why}");
    }
    assert_eq!(of(&top.enter("broken"), "cargo fmt --check"), Ok(vec![]));
}

#[test]
fn a_lock_file_is_read_once_for_all_commands_and_there_is_an_end_of_the_folders() {
    let root = crate::scratch::Scratch::new(std::env::temp_dir().join(format!("azci-cargo-git-once-{}", std::process::id())));
    std::fs::create_dir_all(root.join("tools/one")).unwrap();
    std::fs::write(root.join("Cargo.lock"), LOCK).unwrap();
    let mut locks = Locks::default();
    let mut of = |folder: &str| locks.needed(&root, &Folder::default().enter(folder), &cargo("cargo build"), "build");
    assert_eq!((of("tools/one"), of("gone/two")), (Ok(office()), Ok(office())));
    // whoever reads it again finds no repository in it
    std::fs::write(root.join("Cargo.lock"), "version = 4\n").unwrap();
    assert_eq!((of("tools/one"), of("tools"), of("tools/three")), (Ok(office()), Ok(office()), Ok(office())));
    for number in 0..MOST_FOLDERS {
        let _ = of(&format!("f{number}"));
    }
    assert!(of("one/more").unwrap_err().contains("more than 5000 folders"));
    assert_eq!(of("tools"), Ok(office()), "what is known still counts");
    assert_eq!(Folder::default().enter(&"a/".repeat(LONGEST_PATH)), Folder::NotKnown);
}

#[test]
fn a_folder_is_followed_inside_of_the_checkout_only() {
    let at = |path: &str| Folder::At(PathBuf::from(path));
    assert_eq!(Folder::default().enter("a/b").enter("../c"), at("a/c"));
    assert_eq!(Folder::default().enter("."), at(""));
    for outside in ["/tmp", "..", "~/x", "-", "$HOME"] {
        assert_eq!(Folder::default().enter(outside), Folder::NotKnown, "{outside}");
    }
}
