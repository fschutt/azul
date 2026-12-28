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
    assert_eq!(of_lock(LOCK), office());
    assert_eq!(of_lock("not a lock file ["), []);
}

#[test]
fn a_command_needs_the_repositories_of_the_lock_file_above_its_package() {
    let root = crate::scratch::Scratch::new(std::env::temp_dir().join(format!("azci-cargo-git-{}", std::process::id())));
    std::fs::create_dir_all(root.join("tools/one")).unwrap();
    std::fs::create_dir_all(root.join("alone")).unwrap();
    std::fs::write(root.join("Cargo.lock"), LOCK).unwrap();
    std::fs::write(root.join("alone/Cargo.lock"), "version = 4\n").unwrap();
    let of = |folder: &Folder, line: &str| needed(&root, folder, &cargo(line), crate::inventory::cargo_subcommand(&cargo(line)).unwrap());
    let top = Folder::default();
    assert_eq!(of(&top, "cargo check -p own"), office());
    assert_eq!(of(&top.enter("tools/one"), "cargo test"), office());
    assert_eq!(of(&top, "cargo build --manifest-path tools/one/Cargo.toml"), office());
    // a package with a lock file of its own, a command that reads no package, and a folder that only the run knows
    assert_eq!(of(&top.enter("alone"), "cargo build"), []);
    assert_eq!(of(&top, "cargo build --manifest-path=alone/Cargo.toml"), []);
    assert_eq!(of(&top, "cargo fmt --check"), []);
    assert_eq!(of(&top.enter("$DIR"), "cargo build"), []);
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
