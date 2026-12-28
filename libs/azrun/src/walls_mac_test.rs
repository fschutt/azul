use super::*;

#[test]
fn a_name_of_a_folder_writes_no_rule() {
    let evil = PathBuf::from("/x\")) (allow default) (\"");
    let walls = Walls { run: vec!["/engine".into()], read: vec![evil.clone()], write: vec!["/run".into()], bind: vec![20_001], connect: vec![20_002] };
    let (text, named) = profile(&walls);
    assert!(!text.contains("allow default") && !text.contains("/engine"), "{text}");
    assert_eq!(named, [("P0".to_string(), PathBuf::from("/engine")), ("P1".to_string(), evil), ("P2".to_string(), PathBuf::from("/run"))]);
    for rule in ["(literal (param \"P0\"))", "(allow file-read* (subpath (param \"P1\")))", "(allow file-read* file-write* (subpath (param \"P2\")))", "(local tcp \"*:20001\")", "(remote tcp \"localhost:20002\")"] {
        assert_eq!(text.matches(rule).count(), 1, "{rule}: {text}");
    }
    // The last rule that fits counts.
    assert!(text.ends_with("(deny process-fork)\n(deny file-write-setugid)\n"), "{text}");
    assert_eq!(text.matches("process-exec").count(), 1, "{text}");
}

#[test]
fn walls_that_do_not_hold_are_named() {
    assert_eq!(judge("reads its own\nwrites its own\ngoes on\n"), Ok(()));
    let too_much = judge("reads its own\nwrites its own\ngoes on\nstarts another program\n").unwrap_err();
    assert!(too_much.contains("starts another program"), "{too_much}");
    assert!(WANTED.iter().all(|line| HOSTILE.contains(line)));
    // A shell that `exec` replaced says nothing more; one that never began says nothing at all.
    for said in ["reads its own\nwrites its own\n", ""] {
        assert!(judge(said).is_err(), "{said}");
    }
}

#[cfg(target_os = "macos")]
#[test]
fn a_mac_keeps_a_program_behind_the_walls() {
    let scratch = crate::testkit::Scratch::new("walls-mac");
    prove(scratch.path()).unwrap();
    assert!(!scratch.path().join("walls-try").exists());
}
