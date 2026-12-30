use super::*;
use std::fs;

fn set(list: &[&str]) -> BTreeSet<String> {
    list.iter().map(|s| s.to_string()).collect()
}

fn root(name: &str, files: &[(&str, &str)]) -> std::path::PathBuf {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target").join(format!("azci-static-{name}"));
    for (file, text) in files {
        let path = root.join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    root
}

fn of(script: &str) -> Effects {
    reading(script, Shell::Bash, Path::new("/there-is-no-such-folder"))
}

#[test]
fn files_made_copied_and_read_by_the_usual_programs() {
    let fx = of("mkdir -p out/a\ncp in.txt out/a/x.txt\necho hi > log.txt\ncat data/in.csv | sort >> sorted.txt\nchmod +x tool");
    assert_eq!(fx.writes, set(&["out/a", "out/a/x.txt", "log.txt", "sorted.txt", "tool"]));
    assert_eq!(fx.reads, set(&["in.txt", "data/in.csv"]));
    assert!(fx.opaque.is_empty());
}

#[test]
fn python_reads_and_writes_the_cache_of_the_folder_of_its_script() {
    let fx = of("python3 scripts/check.py --all\npython scripts/ci/other.py");
    assert_eq!(fx.reads, set(&["scripts/check.py", "scripts/__pycache__", "scripts/ci/other.py", "scripts/ci/__pycache__"]));
    assert_eq!(fx.writes, set(&["scripts/__pycache__", "scripts/ci/__pycache__"]));
}

#[test]
fn cargo_writes_the_target_folder_and_a_program_that_is_not_known_is_opaque() {
    let fx = of("cargo test -p azul-layout && cargo fmt --check\nmytool in.txt out.txt");
    assert!(fx.writes.contains("target") && fx.reads.contains("Cargo.lock"));
    assert_eq!(fx.opaque, set(&["mytool"]));
    assert!(fx.reads.contains("in.txt") && fx.reads.contains("out.txt"));
    // a variable or an option is no path
    assert!(of("cat $FILE -n").reads.is_empty());
}

#[test]
fn a_script_of_the_checkout_that_a_script_starts_is_read_in_turn() {
    let folder = root("nested", &[("outer.sh", "bash inner.sh\nmkdir made\n"), ("inner.sh", "echo x > from_inner.txt\n")]);
    let fx = reading("bash outer.sh", Shell::Bash, &folder);
    assert_eq!(fx.writes, set(&["from_inner.txt", "made"]));
    assert_eq!(fx.reads, set(&["outer.sh", "inner.sh"]));
    // a script that is not there is opaque
    assert_eq!(reading("bash nothing.sh", Shell::Bash, &folder).opaque, set(&["nothing.sh"]));
    // started by its path
    assert!(reading("./outer.sh", Shell::Bash, &folder).writes.contains("made"));
    for line in ["bash -euo pipefail outer.sh", "source ./outer.sh", "bash -c 'mkdir made'", "bash -o pipefail -c \"bash outer.sh\""] {
        let fx = reading(line, Shell::Bash, &folder);
        assert!(fx.writes.contains("made") && fx.opaque.is_empty(), "{line}: {fx:?}");
    }
    // nobody knows what comes in
    assert!(of("cat x.txt | sh").opaque.contains("sh"));
}

#[test]
fn git_reads_the_repository_and_a_command_that_changes_it_writes_it() {
    assert_eq!(of("git status").writes, BTreeSet::new());
    assert!(of("git checkout main").writes.contains(".git"));
}
