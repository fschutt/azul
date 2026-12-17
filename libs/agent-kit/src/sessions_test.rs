use std::{
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

use super::*;

const HINT: &str = "a hint";

/// A stand-in for the digest a program makes: 24 characters of hex that depend on the whole id.
fn digest(id: &str) -> Option<String> {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in id.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    Some(format!("{hash:016x}{:08x}", id.len()))
}

fn sessions(name: &str) -> Sessions {
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/agent-kit-tests").join(format!("{name}-{}-{stamp}", std::process::id()));
    Sessions { dir: root.join("agent"), name_of: digest }
}

fn agent(session: &str) -> Caller {
    Caller::Agent { session: Some(session.to_string()) }
}

#[test]
fn the_hint_comes_once_for_a_session_and_not_for_a_person() {
    let s = sessions("hint");
    let now = 1_000_000;
    assert_eq!(s.hint_once(&Caller::Person, HINT, now), None);
    assert_eq!(s.hint_once(&agent("one"), HINT, now), Some(HINT));
    assert_eq!(s.hint_once(&agent("one"), HINT, now + 1000), None);
    assert_eq!(s.hint_once(&agent("one"), HINT, now + 10 * HINT_AGAIN_MS), None);
    // another session has not had it
    assert_eq!(s.hint_once(&agent("two"), HINT, now + 1000), Some(HINT));
    // the marker is a folder named by a digest, not by the id
    let names: Vec<String> = fs::read_dir(&s.dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    assert_eq!(names.len(), 2);
    assert!(names.iter().all(|n| n.len() == 24 && !n.contains("one") && !n.contains("two")), "{names:?}");
}

#[test]
fn a_caller_with_no_session_id_is_hinted_again_after_an_hour() {
    let s = sessions("hint-unknown");
    let caller = Caller::Agent { session: None };
    assert_eq!(s.hint_once(&caller, HINT, 5_000), Some(HINT));
    assert_eq!(s.hint_once(&caller, HINT, 6_000), None);
    assert_eq!(s.hint_once(&caller, HINT, 5_000 + HINT_AGAIN_MS - 1), None);
    assert_eq!(s.hint_once(&caller, HINT, 5_000 + HINT_AGAIN_MS), Some(HINT));
}

#[test]
fn a_session_id_can_not_name_another_folder() {
    let s = sessions("escape");
    assert_eq!(s.hint_once(&agent("../../../x"), HINT, 1), Some(HINT));
    assert_eq!(s.hint_once(&agent("a/b\\c"), HINT, 1), Some(HINT));
    let names: Vec<_> = fs::read_dir(&s.dir).unwrap().flatten().collect();
    assert_eq!(names.len(), 2);
    assert!(!s.dir.join("../x").exists());
}

#[test]
fn a_name_that_is_no_safe_folder_name_makes_no_folder() {
    let mut s = sessions("bad-name");
    let bad: [fn(&str) -> Option<String>; 6] = [
        |_| None,
        |_| Some(String::new()),
        |_| Some("..".to_string()),
        |_| Some("a/b".to_string()),
        |_| Some("a b".to_string()),
        |_| Some("n".repeat(65)),
    ];
    for name_of in bad {
        s.name_of = name_of;
        assert_eq!(s.dir_of(Some("id")), None);
        assert_eq!(s.hint_once(&agent("id"), HINT, 1), None, "no folder, no mark, no hint");
    }
    assert!(!s.dir.exists() || fs::read_dir(&s.dir).unwrap().count() == 0);
    // a good name is made
    s.name_of = digest;
    assert!(s.dir_of(Some("x")).is_some_and(|d| d.is_dir()));
}

#[test]
fn the_oldest_session_folders_go_when_there_are_too_many() {
    let s = sessions("prune");
    for n in 0..MOST_SESSIONS + 5 {
        assert_eq!(s.hint_once(&agent(&format!("session {n}")), HINT, 1), Some(HINT));
    }
    let left = fs::read_dir(&s.dir).unwrap().count();
    assert!(left <= MOST_SESSIONS, "{left}");
    assert!(left > MOST_SESSIONS - 10, "{left}");
}

#[test]
fn a_folder_that_was_not_touched_for_two_weeks_goes_and_a_young_one_stays() {
    let s = sessions("old");
    assert_eq!(s.hint_once(&agent("old"), HINT, 1), Some(HINT));
    assert_eq!(fs::read_dir(&s.dir).unwrap().count(), 1);
    // a clock that is later by more than the days: what prune sees is the age of the folder against `now`
    s.prune(now_ms() + (SESSION_DAYS + 1) * 86_400_000);
    assert_eq!(fs::read_dir(&s.dir).unwrap().count(), 0);
    // a folder as old as `now` stays
    assert_eq!(s.hint_once(&agent("young"), HINT, 1), Some(HINT));
    s.prune(now_ms());
    assert_eq!(fs::read_dir(&s.dir).unwrap().count(), 1);
}

#[cfg(unix)]
#[path = "../../storage/src/umask_child.rs"]
mod umask_child;

#[cfg(unix)]
#[test]
fn a_session_folder_is_0700_and_the_hint_mark_0600_under_umask_002() {
    use umask_child::{mode_bits, under_umask_002};

    under_umask_002(module_path!(), "a_session_folder_is_0700_and_the_hint_mark_0600_under_umask_002", |base| {
        let sessions = Sessions { dir: base.join("agent"), name_of: digest };
        let dir = sessions.dir_of(Some("one")).unwrap();
        assert_eq!(mode_bits(&dir), 0o700, "the session folder");
        assert_eq!(mode_bits(&sessions.dir), 0o700, "the folder of the sessions");
        std::io::Write::write_all(&mut private_options().open(dir.join("hinted")).unwrap(), b"1").unwrap();
        assert_eq!(mode_bits(&dir.join("hinted")), 0o600, "the hint mark");
    });
}
