use super::*;
use crate::scratch::Scratch;

fn scratch(name: &str) -> Scratch {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-ask-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    Scratch::new(path)
}

fn ask() -> Ask {
    Ask {
        run: "abc-defg-hij".to_string(),
        attempt: 1,
        file: ".github/workflows/ci.yml".to_string(),
        key: "test".to_string(),
        id: "test[linux, 1]".to_string(),
        tools: vec!["jq".to_string()],
        no_cache: true,
        bust: vec!["codegen".to_string()],
        variables: vec![("GITHUB_SHA".to_string(), "a".repeat(40))],
        needs: vec![Need { id: "build".to_string(), artifacts: vec!["out".to_string(), "empty".to_string()] }],
        secrets: vec!["TOKEN".to_string()],
    }
}

#[test]
fn a_question_comes_back_as_it_was_and_two_tries_are_two_questions() {
    let command = ask().to_command();
    assert!(is_ask(&command) && !command.contains('\n'));
    assert_eq!(Ask::parse(&command).unwrap(), ask());
    let second = Ask { attempt: 2, ..ask() }.to_command();
    assert_ne!(digest_of(&command), digest_of(&second));
}

#[test]
fn a_question_that_steers_this_machine_is_refused() {
    let bad = [
        Ask { file: "../x.yml".to_string(), ..ask() },
        Ask { file: "/etc/x.yml".to_string(), ..ask() },
        Ask { key: "--native".to_string(), ..ask() },
        Ask { id: String::new(), ..ask() },
        Ask { tools: vec!["--use".to_string()], ..ask() },
        Ask { variables: vec![("PATH".to_string(), "/tmp".to_string())], ..ask() },
        Ask { variables: vec![("AZCI_HOME".to_string(), "/tmp".to_string())], ..ask() },
        Ask { variables: vec![("GITHUB_SHA".to_string(), "a\nb".to_string())], ..ask() },
        Ask { needs: vec![Need { id: "b".to_string(), artifacts: vec!["../up".to_string()] }], ..ask() },
    ];
    for one in bad {
        assert!(Ask::parse(&one.to_command()).is_err(), "{one:?}");
    }
    let other = ask().to_command().replace("\"v\":1", "\"v\":2");
    assert!(Ask::parse(&other).unwrap_err().contains("version"));
    assert!(Ask::parse("@azci-ci {").is_err());
}

#[test]
fn the_report_is_the_last_document_of_what_azci_job_printed() {
    let doc = "{\n  \"result\": \"passed\",\n  \"steps\": [\n    {\n      \"n\": 1\n    }\n  ]\n}\n";
    assert_eq!(report_in(doc)["result"], "passed");
    assert_eq!(report_in(&format!("package x added\n{{\n}}\nrun 5\n{doc}"))["steps"][0]["n"], 1);
    // a report that was cut is none
    assert_eq!(report_in(&doc[..doc.len() - 4]), Value::Null);
    assert_eq!(report_in(""), Value::Null);
}

#[test]
fn only_a_report_that_says_so_is_a_pass() {
    assert_eq!(report_passes(&json!({"result": "passed", "steps": []})), Ok(()));
    for bad in [
        Value::Null,
        json!({}),
        json!({"result": "failed", "steps": []}),
        json!({"result": "did not run completely", "steps": []}),
        json!({"result": "something new", "steps": []}),
        json!({"result": "passed"}),
        json!({"result": "passed", "steps": [{"n": 1, "state": "failed"}]}),
    ] {
        assert!(report_passes(&bad).is_err(), "{bad}");
    }
}

/// A folder with a good answer to the question `q`: the artifact `out` with one file, and `empty` with none.
fn arrived(name: &str) -> (Scratch, Answer) {
    let dir = scratch(name);
    fs::create_dir_all(dir.join("art/out/sub")).unwrap();
    fs::write(dir.join("art/out/sub/app"), "bytes").unwrap();
    let answer = Answer {
        ask: "q".to_string(),
        exit: Some(0),
        report: json!({"result": "passed", "steps": []}),
        artifacts: vec!["empty".to_string(), "out".to_string()],
        files: rows_of(&dir.join("art"), 10).unwrap(),
        ..Answer::default()
    };
    fs::write(dir.join(RESULT), answer.to_text()).unwrap();
    (dir, answer)
}

#[test]
fn a_whole_answer_to_the_question_counts() {
    let (dir, answer) = arrived("whole");
    assert_eq!(judge("q", "passed", Some(0), &dir).unwrap(), answer);
    assert!(dir.join("art/empty").is_dir(), "an artifact without a file is there too");
}

#[test]
fn an_answer_with_anything_missing_or_changed_never_counts() {
    let refused = |name: &str, spoil: &dyn Fn(&Path, &mut Answer), status: &str, exit: Option<i32>| {
        let (dir, mut answer) = arrived(name);
        spoil(&dir, &mut answer);
        if dir.join(RESULT).exists() && fs::metadata(dir.join(RESULT)).unwrap().len() > 100 {
            fs::write(dir.join(RESULT), answer.to_text()).unwrap();
        }
        let why = judge("q", status, exit, &dir).err();
        assert!(why.is_some(), "{name} counted");
        why.unwrap()
    };
    let no = |_: &Path, _: &mut Answer| {};
    refused("noresult", &|d, _| fs::remove_file(d.join(RESULT)).unwrap(), "passed", Some(0));
    refused("cut", &|d, _| fs::write(d.join(RESULT), "{\"v\":1").unwrap(), "passed", Some(0));
    refused("emptyresult", &|d, _| fs::write(d.join(RESULT), "").unwrap(), "passed", Some(0));
    refused("otherask", &|_, a| a.ask = "p".to_string(), "passed", Some(0));
    refused("saysfailed", &|_, a| a.exit = Some(1), "passed", Some(0));
    refused("noexit", &|_, a| a.exit = None, "passed", Some(0));
    refused("stateexit", &no, "passed", None);
    refused("stateone", &no, "passed", Some(1));
    refused("failedbutzero", &no, "failed", Some(1));
    let why = refused("gonefile", &|d, _| fs::remove_file(d.join("art/out/sub/app")).unwrap(), "passed", Some(0));
    assert!(why.contains("out/sub/app did not arrive"), "{why}");
    refused("othersize", &|d, _| fs::write(d.join("art/out/sub/app"), "bytes and more").unwrap(), "passed", Some(0));
    refused("otherbytes", &|d, _| fs::write(d.join("art/out/sub/app"), "BYTES").unwrap(), "passed", Some(0));
    refused("extrafile", &|d, _| fs::write(d.join("art/out/more"), "x").unwrap(), "passed", Some(0));
    refused("badname", &|_, a| a.artifacts.push("../x".to_string()), "passed", Some(0));
}

#[cfg(unix)]
#[test]
fn a_list_of_files_never_leaves_something_out_in_silence() {
    let dir = scratch("rows");
    fs::write(dir.join("a"), "1").unwrap();
    std::os::unix::fs::symlink("a", dir.join("b")).unwrap();
    assert!(rows_of(&dir, 10).unwrap_err().contains("b is no plain file"));
    fs::remove_file(dir.join("b")).unwrap();
    fs::write(dir.join("b"), "2").unwrap();
    assert_eq!(rows_of(&dir, 2).unwrap().len(), 2);
    assert!(rows_of(&dir, 1).unwrap_err().contains("more than 1 files"));
    assert!(rows_of(&dir.join("missing"), 1).is_err());
}

#[cfg(unix)]
#[test]
fn a_link_in_the_place_of_the_answer_or_of_the_artifacts_is_refused() {
    let (dir, _) = arrived("linked");
    fs::rename(dir.join("art"), dir.join("beside")).unwrap();
    std::os::unix::fs::symlink("beside", dir.join("art")).unwrap();
    assert!(judge("q", "passed", Some(0), &dir).unwrap_err().contains("is a link"));
    let (dir, _) = arrived("linkedanswer");
    fs::rename(dir.join(RESULT), dir.join("beside")).unwrap();
    std::os::unix::fs::symlink("beside", dir.join(RESULT)).unwrap();
    assert!(judge("q", "passed", Some(0), &dir).unwrap_err().contains("is a link"));
}

#[test]
fn a_plain_path_stays_below_its_folder() {
    assert!(is_plain("a/b.txt") && is_plain("a b/.c") && is_folder_name("app"));
    for bad in ["", "/a", "a//b", "a/", "./a", "a/../b", "..", "a\0b"] {
        assert!(!is_plain(bad), "{bad:?}");
    }
    assert!(!is_folder_name("a/b"));
    assert_eq!(is_plain("C:\\x") || is_plain("a\\..\\b"), !cfg!(windows), "a backslash is a separator on Windows only");
}
