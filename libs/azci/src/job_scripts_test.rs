use std::fs;

use super::*;
use crate::scratch::Scratch;

fn checkout(name: &str, files: &[(&str, &str)]) -> Scratch {
    let root = Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-scripts-{name}-{}", std::process::id())));
    fs::create_dir_all(&*root).unwrap();
    for (file, text) in files {
        fs::write(root.join(file), text).unwrap();
    }
    root
}

fn git(at: &Path, words: &[&str]) {
    let out = std::process::Command::new("git").arg("-C").arg(at).args(words).output().unwrap();
    assert!(out.status.success(), "{words:?}: {}", String::from_utf8_lossy(&out.stderr));
}

/// Asked for each line, 20,000 pushes to an address started git 20,000 times before the job did.
#[test]
fn git_is_asked_once_for_the_address_of_the_repository() {
    let root = checkout("address", &[]);
    git(&root, &["init", "-q", "-b", "main"]);
    git(&root, &["remote", "add", "origin", "https://github.com/acme/site.git"]);
    let line = "git push https://github.com/acme/site.git main\n";
    let of = |scripts: &Scripts| (scripts.sends(line, Shell::Bash).map(|sends| sends.github), scripts.calls_github(line, Shell::Bash));
    let scripts = Scripts::of(&root);
    assert_eq!(of(&scripts), (Some(true), true));
    // whoever asks git again hears of another repository
    git(&root, &["remote", "set-url", "origin", "https://github.com/acme/other.git"]);
    assert_eq!(of(&scripts), (Some(true), true));
    assert_eq!(of(&Scripts::of(&root)), (Some(false), false));
}

#[test]
fn a_file_is_read_once_for_all_steps_of_a_job() {
    let root = checkout("once", &[("a.sh", "cargo publish\n"), ("big.py", "import json\n")]);
    let of = |scripts: &Scripts| (scripts.sends("bash a.sh\n", Shell::Bash).is_some(), scripts.calls_docker("./a.sh\n", Shell::Bash), scripts.programs_in("python", "./big.py"), scripts.state("big.py"));
    let scripts = Scripts::of(&root);
    assert_eq!(of(&scripts), (true, false, InScript::NoProgram, PathState::Script));
    // whoever reads a file again sees another text
    fs::write(root.join("a.sh"), "docker ps\n").unwrap();
    fs::write(root.join("big.py"), "import subprocess\n").unwrap();
    assert_eq!(of(&scripts), (true, false, InScript::NoProgram, PathState::Script));
    assert_eq!(of(&Scripts::of(&root)), (false, true, InScript::Programs, PathState::Script));
    assert_eq!(scripts.cut(), None);
}

#[test]
fn a_file_has_one_name_however_it_is_written_and_no_name_leads_out_of_the_checkout() {
    let root = checkout("names", &[("a.sh", "cargo publish\n"), ("bin", "")]);
    fs::write(root.join("bin"), [0xff, 0xfe, 0]).unwrap();
    let scripts = Scripts::of(&root);
    for path in ["a.sh", "./a.sh", ".//a.sh", "././a.sh"] {
        assert_eq!(scripts.text(path).as_deref(), Some("cargo publish\n"), "{path}");
    }
    assert_eq!(scripts.held.borrow().len(), 1);
    for path in ["", ".", "..", "/etc/hosts", "../a.sh", "x/../a.sh", "gone.sh"] {
        assert_eq!((scripts.text(path), scripts.state(path), scripts.programs_in("python", path)), (None, PathState::Missing, InScript::NotThere), "{path}");
    }
    assert_eq!((scripts.text("bin"), scripts.state("bin")), (None, PathState::Binary));
}

#[test]
fn the_first_script_that_finds_no_room_is_named_and_none_after_it_is_read() {
    let two = format!("# {}\n", "a".repeat(2_000));
    let root = checkout("room", &[("a.sh", format!("{two}npm publish\n").as_str()), ("b.sh", format!("{two}cargo publish\n").as_str()), ("c.sh", "cargo publish\n"), ("d.py", "import json\n")]);
    let scripts = Scripts::with_room(&root, 3 << 10);
    assert!(scripts.sends("bash a.sh\n", Shell::Bash).is_some() && scripts.cut().is_none());
    assert_eq!(scripts.sends("bash b.sh\nbash c.sh\n", Shell::Bash), None);
    assert_eq!((scripts.state("c.sh"), scripts.programs_in("python", "d.py")), (PathState::Missing, InScript::NotRead));
    let cut = scripts.cut().unwrap();
    assert!(cut.contains(" b.sh and the ones after it are not read") && !cut.contains("c.sh"), "{cut}");
    // what was read before still counts
    assert!(scripts.sends("bash a.sh\n", Shell::Bash).is_some());
}

/// To look for a file takes time as well, and a script can name a hundred thousand that are not there.
#[test]
fn a_name_without_a_file_takes_room_and_a_file_that_is_too_long_takes_no_more_than_that() {
    let root = checkout("missing", &[("long.sh", "a\n".repeat(shell::LARGEST_SCRIPT / 2 + 1).as_str()), ("a.sh", "cargo publish\n")]);
    let scripts = Scripts::with_room(&root, 3 << 10);
    assert_eq!(scripts.state("long.sh"), PathState::Binary);
    assert!(scripts.text("x1.sh").is_none() && scripts.text("a.sh").is_some() && scripts.cut().is_none());
    assert!(scripts.text("x2\u{1b}[2J.sh").is_none());
    let cut = scripts.cut().unwrap();
    assert!(cut.contains(" x2[2J.sh ") && !cut.contains(char::is_control), "{cut:?}");
}
