use std::sync::Arc;

use azlin_secrets::{MemoryKeyring, Scope, Secrets, LOCAL_STORE};

use super::*;
use crate::scratch::Scratch;

fn folder(name: &str) -> Scratch {
    let dir = Scratch::new(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/azci-tests").join(format!("keeper-{name}-{}-{}", std::process::id(), crate::clock::now_ns())),
    );
    private::make_folder(&dir).expect("a folder");
    dir
}

/// The question as text, and its answer.
fn serve(root: &Path, keyring: Box<dyn Keyring>, refused: &dyn Fn(&str, &str) -> Option<String>, input: &[u8], output: &mut Vec<u8>) -> Result<(), String> {
    super::serve(root, keyring, refused, &Question::read(input)?, output)
}

fn wanted(names: &[&str]) -> Wanted {
    Wanted { names: names.iter().map(|n| n.to_string()).collect(), repository: Some("me/ci".to_string()), ..Wanted::default() }
}

#[test]
fn a_question_goes_over_and_comes_back_whole() {
    let mut asked = wanted(&["GH_TOKEN"]);
    asked.store = Some("team".to_string());
    asked.read_by_tools = vec![("NPM_TOKEN".to_string(), "npm".to_string())];
    let command = For::Command { line: "npm publish".to_string(), folder: PathBuf::from("/home/ada/shop") };
    let flow = For::Workflow { what: "ci:push".to_string(), repository: "github.com/alice/shop".to_string() };
    for purpose in [For::NotSaid, command, flow] {
        asked.purpose = purpose;
        let (back, runner) = wanted_of(&request_of(&asked, "build-1")).unwrap();
        assert_eq!((back, runner.as_str()), (asked.clone(), "build-1"));
    }
    for other in [1, 3] {
        assert!(wanted_of(&json!({"v": other})).unwrap_err().contains("update AzWorkspace"));
    }
    let many: Vec<String> = (0..=MOST_NAMES).map(|i| format!("N{i}")).collect();
    assert!(wanted_of(&json!({"v": VERSION, "names": many})).is_err());
    // half of a purpose, or two of them
    for purpose in [json!({"command": "npm publish"}), json!({}), json!({"command": "a", "folder": "/b", "workflow": "c", "repository": "d"}), json!("npm")] {
        assert!(wanted_of(&json!({"v": VERSION, "names": ["GH_TOKEN"], "for": purpose})).is_err(), "{purpose}");
    }
}

#[test]
fn azworkspace_can_say_what_the_secrets_are_for() {
    let asked = Wanted { purpose: For::Command { line: "npm publish".to_string(), folder: PathBuf::from("/home/ada/shop") }, ..wanted(&["GH_TOKEN"]) };
    let question = Question::read(request_of(&asked, "local").to_string().as_bytes()).unwrap();
    assert_eq!(question.asked(), "GH_TOKEN (repository me/ci)");
    assert_eq!(question.purpose().to_string(), "a command in /home/ada/shop: \"npm publish\"");
}

/// A program writes the question itself, with a folder that is a line of its own on the terminal.
#[test]
fn what_an_asker_says_about_itself_stays_on_its_line() {
    let ask = |purpose: Value| Question::read(json!({"v": VERSION, "names": ["GH_TOKEN"], "for": purpose}).to_string().as_bytes()).unwrap();
    let break_out = "/home/ada\n\u{1b}[2KAllow this?\u{202e}\u{2028}\u{200b}";
    let on_its_line = r"/home/ada\u{a}\u{1b}[2KAllow this?\u{202e}\u{2028}\u{200b}";
    for purpose in [json!({"command": break_out, "folder": break_out}), json!({"workflow": break_out, "repository": break_out})] {
        let question = ask(purpose);
        assert!(!question.purpose().to_string().chars().any(azlin_local_account::signs::is_unseen), "{:?}", question.purpose());
        match question.purpose() {
            For::Command { folder, .. } => assert_eq!(folder.display().to_string(), on_its_line),
            For::Workflow { what, repository } => assert_eq!((what.as_str(), repository.as_str()), (on_its_line, on_its_line)),
            For::NotSaid => panic!("it said something"),
        }
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn the_system_names_the_program_of_a_process() {
    let own = std::env::current_exe().unwrap().canonicalize().unwrap();
    assert_eq!(program_of(std::process::id()).map(|program| program.canonicalize().unwrap()), Some(own));
    assert_eq!(program_of(u32::MAX), None);
}

#[test]
fn the_values_are_the_ones_of_the_narrowest_scope_and_what_is_missing_gives_none() {
    if crate::agent::strict_caller().is_agent() {
        return; // the test of the question to a person is `an_agent_...` in secrets_test.rs
    }
    let dir = folder("serve");
    let keyring = Arc::new(MemoryKeyring::default());
    let store = Secrets::open(&dir, Box::new(keyring.clone())).unwrap();
    store.put(LOCAL_STORE, &Scope::Org, "GH_TOKEN", "for all").unwrap();
    store.put(LOCAL_STORE, &Scope::Repo("me/ci".to_string()), "GH_TOKEN", "for the repository").unwrap();
    let mut out = Vec::new();
    let question = request_of(&wanted(&["GH_TOKEN"]), "local").to_string();
    serve(&dir, Box::new(keyring.clone()), &|_, _| None, question.as_bytes(), &mut out).unwrap();
    let values = secrets::unpack(&out).unwrap();
    assert_eq!(values["GH_TOKEN"].as_str(), "for the repository");
    let mut none = Vec::new();
    let question = request_of(&wanted(&["NOT_THERE"]), "local").to_string();
    let why = serve(&dir, Box::new(keyring.clone()), &|_, _| None, question.as_bytes(), &mut none).unwrap_err();
    assert!(why.contains("NOT_THERE") && none.is_empty(), "{why}");
    let question = request_of(&wanted(&["GH_TOKEN"]), "build-1").to_string();
    let no = |runner: &str, name: &str| (runner == "build-1").then(|| format!("{runner} may not have {name}"));
    let why = serve(&dir, Box::new(keyring.clone()), &no, question.as_bytes(), &mut none).unwrap_err();
    assert!(why == "build-1 may not have GH_TOKEN" && none.is_empty(), "{why}");
    assert!(serve(&dir, Box::new(keyring), &|_, _| None, &b"no question"[..], &mut none).is_err());
}

#[cfg(unix)]
mod on_unix {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    fn program(dir: &Path, script: &str, mode: u32) -> PathBuf {
        let path = dir.canonicalize().unwrap().join("AzWorkspace");
        std::fs::write(&path, script).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();
        path
    }

    #[test]
    fn the_noted_program_is_asked_and_its_answer_is_the_secrets() {
        let dir = folder("ask");
        let answer = "#!/bin/sh\n[ \"$1\" = ci-secrets ] || exit 9\ncat > \"$(dirname \"$0\")/question\"\nprintf 'GH_TOKEN\\0from the keyring\\0'\n";
        let program = program(&dir, answer, 0o755);
        assert!(ask(&dir, &wanted(&["GH_TOKEN"]), "local").unwrap_err().contains("AzWorkspace"), "nothing is noted yet");
        note(&dir, &program).unwrap();
        let values = ask(&dir, &wanted(&["GH_TOKEN"]), "local").unwrap();
        assert_eq!(values["GH_TOKEN"].as_str(), "from the keyring");
        let question: Value = serde_json::from_str(&std::fs::read_to_string(dir.join("question")).unwrap()).unwrap();
        assert_eq!((question["names"][0].as_str(), question["repository"].as_str(), question["runner"].as_str()), (Some("GH_TOKEN"), Some("me/ci"), Some("local")));
    }

    #[test]
    fn a_program_that_refuses_and_one_that_others_can_change_give_nothing() {
        let dir = folder("refuse");
        let refuses = program(&dir, "#!/bin/sh\ncat > /dev/null\nexit 1\n", 0o755);
        note(&dir, &refuses).unwrap();
        assert!(ask(&dir, &wanted(&["X"]), "local").is_err());
        std::fs::set_permissions(&refuses, std::fs::Permissions::from_mode(0o777)).unwrap();
        assert!(ask(&dir, &wanted(&["X"]), "local").unwrap_err().contains("another account"));
        std::fs::remove_file(&refuses).unwrap();
        assert!(ask(&dir, &wanted(&["X"]), "local").is_err());
        assert!(note(&dir, Path::new("AzWorkspace")).is_err(), "a path that is not absolute is no note");
        std::fs::set_permissions(dir.join(NOTE_FILE), std::fs::Permissions::from_mode(0o666)).unwrap();
        assert!(ask(&dir, &wanted(&["X"]), "local").unwrap_err().contains("chmod 600"));
    }
}
