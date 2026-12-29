use std::fs;

use super::*;

fn programs_of(root: &Path, path: &str) -> BTreeSet<String> {
    match Python::default().programs(&Scripts::of(root), path) {
        Programs::Known(found) => found.as_ref().clone(),
        Programs::TooMany => panic!("{path}: too many"),
    }
}

fn list(text: &str) -> Vec<String> {
    named(text).programs.into_iter().collect()
}

#[test]
fn a_list_and_a_call_that_start_a_program_name_it() {
    assert_eq!(list("out = subprocess.run([\"git\", \"ls-files\", \"-z\"], check=True)"), ["git"]);
    assert_eq!(list("cmd = [\n    'tar', '-xf', name]\nsubprocess.check_call(cmd)"), ["tar"]);
    assert_eq!(list("if shutil.which(\"curl\"): pass"), ["curl"]);
    assert_eq!(list("os.popen('grep -c x y')"), ["grep"]);
    assert_eq!(list("def git(*args): return subprocess.run(['git', *args])"), ["git"]);
}

#[test]
fn a_key_a_comment_a_text_and_a_path_are_no_programs() {
    assert!(list("x[\"file\"]\nrow()['patch']\nrows[0][\"find\"]").is_empty());
    assert!(list("# subprocess.run([\"git\"])").is_empty());
    assert!(list("doc = \"\"\"run it as subprocess.run(['git'])\"\"\"").is_empty());
    assert!(list("open(\"file\")\nprint('git log')").is_empty());
    assert!(list("subprocess.run([sys.executable, 'x.py'])").is_empty());
    assert!(list("names = [\"two words\", \"/abs/path\"]").is_empty());
}

#[test]
fn a_text_that_ends_early_is_read_to_its_end() {
    for text in ["run([\"git", "run(['a\\", "\"\"\"", "'", "run([\"", "[", "\\"] {
        let _ = named(text);
    }
}

#[test]
fn the_modules_and_the_scripts_next_to_a_script_are_read_with_it() {
    let root = crate::scratch::Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target").join(format!("azci-python-reads-{}", std::process::id())));
    let scripts = root.join("scripts");
    fs::create_dir_all(&scripts).unwrap();
    fs::write(scripts.join("test_a.py"), "import a\nimport os, sys\nSCRIPT = HERE / \"sign.sh\"\nfrom missing import x\n").unwrap();
    fs::write(scripts.join("a.py"), "import test_a\nsubprocess.run([\"jq\", \".\"])\n").unwrap();
    fs::write(scripts.join("sign.sh"), "grep -c x y | awk '{ print }'\nif true; then sed -n 1p z; fi\n").unwrap();
    fs::write(root.join("outside.py"), "run([\"curl\"])").unwrap();
    let found = programs_of(&root, "scripts/test_a.py");
    for name in ["jq", "grep", "awk", "sed"] {
        assert!(found.contains(name), "{name}: {found:?}");
    }
    assert!(!found.contains("curl"), "{found:?}");
    assert!(programs_of(&root, "../x.py").is_empty());
    assert!(programs_of(&root, "/etc/passwd").is_empty());
    assert!(programs_of(&root, "scripts/none.py").is_empty());
}

#[test]
fn a_script_is_taken_apart_once_and_there_is_an_end_of_the_scripts() {
    let root = crate::scratch::Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target").join(format!("azci-python-once-{}", std::process::id())));
    fs::create_dir_all(&*root).unwrap();
    fs::write(root.join("a.py"), "import b\n").unwrap();
    fs::write(root.join("b.py"), "subprocess.run(['git', 'log'])\n").unwrap();
    let (files, mut python) = (Scripts::of(&root), Python::default());
    let mut of = |path: &str| match python.programs(&files, path) {
        Programs::Known(found) => Some(found.iter().cloned().collect::<Vec<_>>()),
        Programs::TooMany => None,
    };
    assert_eq!(of("a.py"), Some(vec!["git".to_string()]));
    fs::write(root.join("b.py"), "subprocess.run(['tar', 'x'])\n").unwrap();
    assert_eq!((of("a.py"), of("b.py")), (Some(vec!["git".to_string()]), Some(vec!["git".to_string()])));
    for number in 0..MOST_SCRIPTS {
        let _ = of(&format!("x{number}.py"));
    }
    assert_eq!((of("a.py").is_some(), of("one-more.py")), (true, None));
}
