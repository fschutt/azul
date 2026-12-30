use azlin_syscalls::profile_mac::{checked, open_as_a_whole};

use super::*;

#[test]
fn a_name_of_a_folder_writes_no_rule() {
    let evil = PathBuf::from("/x\")) (allow default) (\"");
    let walls = Walls { run: vec!["/engine".into()], read: vec![evil.clone()], write: vec!["/run".into()], bind: vec![20_001], connect: vec![20_002] };
    let (text, named) = profile(&walls, &[]);
    assert!(!text.contains("allow default") && !text.contains("/engine"), "{text}");
    assert_eq!(named, [("P0".to_string(), PathBuf::from("/engine")), ("P1".to_string(), evil), ("P2".to_string(), PathBuf::from("/run"))]);
    for rule in ["(literal (param \"P0\"))", "(allow file-read* file-test-existence (subpath (param \"P1\")))", "(allow file-read* file-write* file-test-existence file-lock file-link file-clone (subpath (param \"P2\")))", "(local tcp \"localhost:20001\")", "(remote tcp \"localhost:20002\")"] {
        assert_eq!(text.matches(rule).count(), 1, "{rule}: {text}");
    }
    assert_eq!(checked(&text), Ok(()));
    // The engine opens one thing as a whole more than the beginning of all profiles, and no port is open to the network.
    let more: Vec<&str> = open_as_a_whole(&text).into_iter().filter(|rule| !open_as_a_whole(START).contains(rule)).collect();
    assert_eq!(more, ["dynamic-code-generation"]);
    assert!(text.contains(ENGINE), "the calls that the engine makes at its start: {text}");
    assert!(!text.contains("\"*:") && !text.contains("mach-lookup"), "{text}");
    // A program without a port has no word about sockets.
    assert!(text.contains(SOCKETS) && !profile(&Walls { bind: Vec::new(), connect: Vec::new(), ..walls }, &[]).0.contains("socket-option"));
    // The folder that is written stays in its place, and the rule comes after the one that opens it.
    let (opens, stays) = ("file-clone (subpath (param \"P2\"))", "(deny file-write-unlink (literal (param \"P2\")))");
    assert!(text.find(opens).unwrap() < text.find(stays).unwrap(), "{text}");
    assert_eq!(text.matches("(deny file-write-unlink ").count(), 1, "{text}");
    // The last rule that fits counts.
    assert!(text.ends_with("(deny process-fork)\n(deny file-write-setugid)\n"), "{text}");
    assert_eq!(text.matches("process-exec").count(), 1, "{text}");
}

/// The engine gets `/var/azrun/...`, and `/var` is a link: macOS asks for the path as it was written before it follows one.
#[test]
fn a_folder_that_is_named_through_a_link_is_known_by_both_names() {
    let of = |folder: &str| Walls { run: vec!["/usr/local/engine".into()], read: vec![format!("{folder}/version").into()], write: vec![format!("{folder}/own").into()], ..Walls::default() };
    let (written, real) = (of("/var/azrun"), of("/private/var/azrun"));
    let others = others(&written, &real);
    assert_eq!(others, [PathBuf::from("/var/azrun/version"), PathBuf::from("/var/azrun/own")]);
    let (text, named) = profile(&real, &others);
    assert_eq!(named[3..], [("P3".to_string(), others[0].clone()), ("P4".to_string(), others[1].clone())]);
    assert!(text.contains(&rule_of_another_name("P3")) && text.contains(&rule_of_another_name("P4")) && checked(&text) == Ok(()), "{text}");
}

/// What the app of one site could do to get the files of another one at its next start.
#[cfg(target_os = "macos")]
#[test]
fn a_link_in_the_place_of_a_folder_of_the_app_ends_the_start() {
    let scratch = crate::testkit::Scratch::new("walls-link");
    let (own, other) = (scratch.path().join("own"), scratch.path().join("other"));
    fs::create_dir(&other).unwrap();
    std::os::unix::fs::symlink(&other, &own).unwrap();
    let walls = Walls { run: vec!["/usr/bin/true".into()], write: vec![own.clone()], ..Walls::default() };
    let why = line(Path::new("/usr/bin/true"), &[], &walls).unwrap_err().to_string();
    assert!(why.contains("own: it is a link"), "{why}");
    fs::remove_file(&own).unwrap();
    fs::create_dir(&own).unwrap();
    line(Path::new("/usr/bin/true"), &[], &walls).unwrap();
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

/// This test program as the one that looks.
#[cfg(target_os = "macos")]
#[test]
fn the_program_that_looks() {
    // the program of a test takes words that name no test, and passes them by
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|arg| arg == LOOK_AT) {
        println!();
        look(&args, &mut std::io::stdout()).unwrap();
    }
}

#[cfg(target_os = "macos")]
#[test]
fn a_mac_keeps_a_program_behind_the_walls() {
    let scratch = crate::testkit::Scratch::new("walls-mac");
    let args = ["walls_mac::tests::the_program_that_looks", "--exact", "--nocapture"].map(str::to_string).to_vec();
    let looker = Looker { program: std::env::current_exe().unwrap(), args };
    prove(scratch.path(), &looker).unwrap();
    assert!(!scratch.path().join("walls-try").exists());
    // One that cannot say what it saw is no proof.
    let silent = Looker { program: "/usr/bin/true".into(), args: Vec::new() };
    assert!(prove(scratch.path(), &silent).is_err_and(|why| why.contains("cannot be tried")));
}

#[test]
fn a_look_that_says_nothing_is_no_good_news() {
    let both = format!("{NOT_SEEN}\n{SEEN}");
    assert_eq!([SEEN, NOT_SEEN, &both, ""].map(Look::heard), [Look::Seen, Look::NotSeen, Look::Seen, Look::Nothing]);
    assert_ne!((LOOK_WORD, LOOK_AT), ("", ""));
}
