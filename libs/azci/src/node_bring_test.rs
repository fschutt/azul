use super::*;

#[test]
fn an_answer_is_read_behind_a_greeting_and_only_for_its_own_run() {
    let text = r#"Welcome to box
{"v": 1, "run": "r1", "end": "done", "tests": {"good": 3, "bad_before": ["native box"], "not_tested": [["listener", {"text": "no network"}]]}}
"#;
    assert_eq!(read("r1", text), Said::Done { notes: vec!["native box: did not work before the update either".to_string(), "listener: not tested, no network".to_string()] });
    assert_eq!(read("r2", text), Said::Nothing);
    assert_eq!(read("r1", ""), Said::Nothing);
    assert_eq!(read("r1", "{\"run\": \"r1\", \"end\""), Said::Nothing);
}

#[test]
fn every_end_has_its_meaning_and_an_unknown_one_needs_a_person() {
    let end = |word: &str| read("r", &format!(r#"{{"run":"r","end":"{word}","why":"w"}}"#));
    assert_eq!(end("stayed-old"), Said::Stayed("w".to_string()));
    assert_eq!(end("went-back"), Said::WentBack("w".to_string()));
    assert_eq!(end("undecided"), Said::Open("w".to_string()));
    assert_eq!(end("broken"), Said::Open("w".to_string()));
    assert_eq!(end(RUNNING), Said::Running);
    assert_eq!(end(NOT_BEGUN), Said::NotBegun("w".to_string()));
    assert!(matches!(end("later"), Said::Open(why) if why.contains("later")));
}

/// The program there makes the update; one that does not know how leaves it to the one that was sent.
#[cfg(unix)]
#[test]
fn the_program_that_works_there_leads_unless_it_cannot() {
    use crate::scratch::{write_exe, Scratch};
    let dir = Scratch::new(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-node-bring-{}", std::process::id())));
    std::fs::create_dir_all(&*dir).unwrap();
    let run = || {
        let script = begin_script(&crate::shell::quote(&dir.display().to_string()), "r1", "ab");
        String::from_utf8(std::process::Command::new("sh").arg("-c").arg(script).output().unwrap().stdout).unwrap()
    };
    write_exe(&dir.join("azci.new"), "#!/bin/sh\necho new $*\n").unwrap();
    write_exe(&dir.join("azci"), "#!/bin/sh\nexit 2\n").unwrap();
    assert_eq!(run(), "new __take-new r1 ab\n");
    write_exe(&dir.join("azci"), "#!/bin/sh\necho old $*\n").unwrap();
    assert_eq!(run(), "old __take-new r1 ab\n");
}
