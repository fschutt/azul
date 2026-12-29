use azlin_walls::profile_mac::{checked, open_as_a_whole};

use super::*;

#[test]
fn a_name_of_a_folder_writes_no_rule() {
    let evil = PathBuf::from("/x\")) (allow default) (\"");
    let walls = Walls { run: vec!["/engine".into()], read: vec![evil.clone()], write: vec!["/run".into()], bind: vec![20_001], connect: vec![20_002] };
    let (text, named) = profile(&walls);
    assert!(!text.contains("allow default") && !text.contains("/engine"), "{text}");
    assert_eq!(named, [("P0".to_string(), PathBuf::from("/engine")), ("P1".to_string(), evil), ("P2".to_string(), PathBuf::from("/run"))]);
    for rule in ["(literal (param \"P0\"))", "(allow file-read* file-test-existence (subpath (param \"P1\")))", "(allow file-read* file-write* file-test-existence file-lock file-link file-clone (subpath (param \"P2\")))", "(local tcp \"localhost:20001\")", "(remote tcp \"localhost:20002\")"] {
        assert_eq!(text.matches(rule).count(), 1, "{rule}: {text}");
    }
    assert_eq!(checked(&text), Ok(()));
    // The engine opens one thing as a whole more than the beginning of all profiles, and no port is open to the network.
    let more: Vec<&str> = open_as_a_whole(&text).into_iter().filter(|rule| !open_as_a_whole(START).contains(rule)).collect();
    assert_eq!(more, ["dynamic-code-generation"]);
    assert!(!text.contains("\"*:") && !text.contains("mach-lookup"), "{text}");
    // A program without a port has no word about sockets.
    assert!(text.contains(SOCKETS) && !profile(&Walls { bind: Vec::new(), connect: Vec::new(), ..walls }).0.contains("socket-option"));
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

#[test]
fn a_look_that_says_nothing_is_no_good_news() {
    assert_eq!([SEEN, NOT_SEEN, "test x ... it was seen\nit was seen", ""].map(Peek::heard), [Peek::Open, Peek::Closed, Peek::Open, Peek::NotTried("the program that looks said nothing".to_string())]);
    for open in [Peek::Open, Peek::NotTried("why".to_string())] {
        for (flag, named) in [(Some(true), false), (Some(false), true), (None, true)] {
            let line = open.sentence(flag);
            assert!(line.contains("no secret in either") && line.contains("`restrict`") == named, "{line}");
        }
    }
    assert_ne!((TRY_WORD, TRY_ENV, WAITS, PLANTED.0), ("", "", "", ""));
}

/// This test program as the two programs of the look.
#[cfg(target_os = "macos")]
#[test]
fn the_program_of_the_look() {
    println!();
    let _ = tried(&mut std::io::stdout());
}

/// The tests are not signed with the flag that closes it. When this fails with `Closed`, macOS has mended it for every program.
#[cfg(target_os = "macos")]
#[test]
fn a_mac_shows_the_environment_of_a_program_to_one_behind_the_walls() {
    let args = ["walls_mac::tests::the_program_of_the_look", "--exact", "--nocapture"].map(str::to_string);
    assert_eq!(peek(&std::env::current_exe().unwrap(), &args), Peek::Open);
}
