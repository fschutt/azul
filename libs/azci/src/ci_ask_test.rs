use super::*;
use crate::{
    end::{tests::report, Cause, StepEnd},
    scratch::Scratch,
};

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
        no_cache: true,
        bust: vec!["codegen".to_string()],
        variables: vec![("GITHUB_SHA".to_string(), "a".repeat(40))],
        needs: vec![Need { id: "build".to_string(), artifacts: vec!["out".to_string(), "empty".to_string()] }],
        secrets: vec!["TOKEN".to_string()],
        sent: Sent {
            repository: "github.com/acme/site".to_string(),
            commit: "a".repeat(40),
            known: crate::approval::HasFile::Yes,
            file: Some(crate::azci_json::digest_of("{}")),
            asks: crate::azci_json::read(r#"{"version": 1, "network": {"jobs": {"ci.yml": {"build": ["a.example"]}}}, "secrets": {"may_go_to": {"TOKEN": ["a.example"]}}}"#).unwrap().asks,
            by_person: ["TOKEN".to_string()].into(),
        },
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
        Ask { bust: vec!["--use".to_string()], ..ask() },
        Ask { variables: vec![("PATH".to_string(), "/tmp".to_string())], ..ask() },
        Ask { variables: vec![("AZCI_HOME".to_string(), "/tmp".to_string())], ..ask() },
        Ask { variables: vec![("GITHUB_SHA".to_string(), "a\nb".to_string())], ..ask() },
        Ask { needs: vec![Need { id: "b".to_string(), artifacts: vec!["../up".to_string()] }], ..ask() },
        Ask { sent: Sent { commit: "--upload-pack=x".to_string(), ..ask().sent }, ..ask() },
    ];
    for one in bad {
        assert!(Ask::parse(&one.to_command()).is_err(), "{one:?}");
    }
    let other = ask().to_command().replace("\"v\":3", "\"v\":4");
    assert!(Ask::parse(&other).unwrap_err().contains("version"));
    assert!(Ask::parse("@azci-ci {").is_err());
    let silent = ask().to_command().replace("\"sent\":", "\"said\":");
    assert!(Ask::parse(&silent).unwrap_err().contains("azci.json"), "a question without it is not taken");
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
fn only_an_exit_code_that_its_report_bears_out_is_a_pass() {
    let of = |end: Ended, report: Value| Answer { end, report, ..Answer::default() }.status();
    let (passed, left) = (report(&[("Build", StepEnd::Passed, "")]), report(&[("Build", StepEnd::Passed, ""), ("Publish", StepEnd::LeftOut(Cause::Publishes), "")]));
    let failed = report(&[("Build", StepEnd::Failed, "exit 1")]);
    assert_eq!((of(Ended::Code(0), passed.clone()), of(Ended::Code(3), left.clone()), of(Ended::Code(1), failed.clone())), (Status::Passed, Status::Partly, Status::Failed));
    for (code, bad) in [(0, Value::Null), (0, json!({})), (0, failed), (0, left.clone()), (1, passed.clone()), (3, passed.clone()), (0, json!({"result": "passed"})), (0, json!({"result": "something new", "steps": []}))] {
        assert_eq!(of(Ended::Code(code), bad.clone()), Status::Failed, "exit {code}: {bad}");
    }
    // what azci or the machine ended has no result of its own, whatever the report says
    let why = || "x".to_string();
    for (halt, status) in [(Halt::Time(why()), Status::Failed), (Halt::Full(why()), Status::Failed), (Halt::Signal(why()), Status::Failed), (Halt::NoAnswer(why()), Status::Failed), (Halt::Cancelled(why()), Status::Cancelled)] {
        let answer = Answer { end: Ended::Halted(halt.clone()), report: passed.clone(), ..Answer::default() };
        assert_eq!((answer.status(), answer.exit()), (status, None));
        assert_eq!(Answer::parse(&answer.to_text()).unwrap(), answer, "{halt:?} goes there and back");
        assert_ne!(halt.end(), Final::Passed);
    }
    assert_eq!(Answer::default().status(), Status::Failed, "an answer that nobody filled is no pass");
}

#[test]
fn an_answer_that_does_not_say_how_the_job_ended_is_none() {
    let whole = |exit: Value, halt: Value| {
        let mut value: Value = serde_json::from_str(&Answer::default().to_text()).unwrap();
        (value["exit"], value["halt"]) = (exit, halt);
        Answer::parse(&value.to_string())
    };
    assert_eq!(whole(json!(0), Value::Null).unwrap().end, Ended::Code(0));
    for (exit, halt) in [(Value::Null, Value::Null), (json!(0), json!({"kind": "time", "why": ""})), (json!("0"), Value::Null), (Value::Null, json!({"kind": "tired", "why": ""})), (Value::Null, json!("time")), (json!(1_i64 << 40), Value::Null)] {
        assert!(whole(exit.clone(), halt.clone()).is_err(), "{exit} {halt}");
    }
}

/// A folder with a good answer to the question `q`: the artifact `out` with one file, and `empty` with none.
fn arrived(name: &str) -> (Scratch, Answer) {
    let dir = scratch(name);
    fs::create_dir_all(dir.join("art/out/sub")).unwrap();
    fs::write(dir.join("art/out/sub/app"), "bytes").unwrap();
    let answer = Answer {
        ask: "q".to_string(),
        end: Ended::Code(0),
        report: report(&[("Build", StepEnd::Passed, "exit 0")]),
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
    refused("saysfailed", &|_, a| a.end = Ended::Code(1), "passed", Some(0));
    refused("noexit", &|_, a| a.end = Ended::Halted(Halt::NoAnswer(String::new())), "passed", Some(0));
    refused("stateexit", &no, "passed", None);
    refused("stateone", &no, "passed", Some(1));
    refused("failedbutzero", &no, "failed", Some(1));
    let why = refused("gonefile", &|d, _| fs::remove_file(d.join("art/out/sub/app")).unwrap(), "passed", Some(0));
    assert!(why.contains("out/sub/app") && why.contains("did not arrive"), "{why}");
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
