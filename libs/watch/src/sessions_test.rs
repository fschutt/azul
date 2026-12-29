use super::*;
use crate::help::{Folder, NOW};

/// The record of a sign-in over ssh as Debian 13 (systemd 257) wrote it, with another address and account.
const OF_SSH: &str = "# This is private data. Do not parse.\nUID=1000\nUSER=felix\nACTIVE=1\nIS_DISPLAY=1\nSTATE=active\nREMOTE=1\nLEADER_FD_SAVED=1\nTYPE=tty\nORIGINAL_TYPE=tty\nCLASS=user\nSCOPE=session-3174.scope\nFIFO=/run/systemd/sessions/3174.ref\nREMOTE_HOST=203.0.113.5\nSERVICE=sshd\nPOSITION=0\nLEADER=940108\nAUDIT=3174\nREALTIME=1798531864397974\nMONOTONIC=47600720582\n";

fn put(folder: &Folder, number: &str, text: &str) {
    folder.write(&format!("run/systemd/sessions/{number}"), text);
}

#[test]
fn a_record_of_systemd_says_who_came_from_where_and_through_what() {
    let folder = Folder::new();
    put(&folder, "3174", OF_SSH);
    let session = read(&folder.0, "3174").unwrap();
    assert_eq!((session.leader, session.account, session.user.as_str(), session.by.as_str(), session.is_from_outside), (940_108, 1_000, "felix", "sshd", true));
    assert_eq!(session.from, Origin::Address { address: "203.0.113.5".to_string() });
    // through the socket of the server itself, `sshd-unix-local.socket`
    put(&folder, "14813", &OF_SSH.replace("REMOTE=1", "REMOTE=0").replace("REMOTE_HOST=203.0.113.5\n", ""));
    let session = read(&folder.0, "14813").unwrap();
    assert_eq!((session.from, session.is_from_outside), (Origin::NotKnown, true));
    put(&folder, "c1", "UID=1000\nUSER=felix\nREMOTE=0\nSERVICE=cron\nLEADER=9\n");
    assert!(!read(&folder.0, "c1").unwrap().is_from_outside);
    put(&folder, "c2", &OF_SSH.replace("203.0.113.5", "a b"));
    assert_eq!(read(&folder.0, "c2").unwrap().from, Origin::NotKnown, "no address has a space");
    assert_eq!((read(&folder.0, "../c1"), read(&folder.0, ""), read(&folder.0, "7")), (None, None, None));
}

#[test]
fn a_session_whose_processes_do_not_say_who_is_in_is_told_once() {
    let folder = Folder::new();
    let mut sessions = Sessions::default();
    let look = |sessions: &mut Sessions, after_ms: u64, says: Says| sessions.look(&folder.0, NOW + after_ms, &|_, _| says).into_iter().map(|session| session.user).collect::<Vec<_>>();
    assert!(look(&mut sessions, 0, Says::NotYet).is_empty(), "a server without systemd");
    put(&folder, "1", OF_SSH);
    put(&folder, "1.ref", "");
    assert!(look(&mut sessions, 500, Says::NotYet).is_empty());
    assert!(look(&mut sessions, 500 + WAIT_SSH_MS - 1, Says::NotYet).is_empty());
    assert_eq!(look(&mut sessions, 500 + WAIT_SSH_MS, Says::NotYet), ["felix"]);
    assert!(look(&mut sessions, 1_000 + 2 * WAIT_SSH_MS, Says::NotYet).is_empty(), "once");
    // the next ones: their processes say it, or have ended
    for (number, says) in [("2", Says::Yes), ("3", Says::Ended)] {
        put(&folder, number, OF_SSH);
        assert!(look(&mut sessions, 200_000, says).is_empty());
        assert!(look(&mut sessions, 200_500, says).is_empty());
        assert!(look(&mut sessions, 300_000, Says::NotYet).is_empty(), "{says:?}");
    }
    // another process has the number of the first one
    put(&folder, "4", OF_SSH);
    for after_ms in [400_000, 400_500, 400_000 + WAIT_SSH_MS] {
        assert!(look(&mut sessions, after_ms, Says::Elsewhere).is_empty());
    }
    assert!(look(&mut sessions, 500_000, Says::NotYet).is_empty());
    // a console in the browser has less time, and a job of cron is none from outside
    put(&folder, "5", &OF_SSH.replace("SERVICE=sshd", "SERVICE=cockpit").replace("USER=felix", "USER=web"));
    put(&folder, "6", "UID=0\nUSER=root\nREMOTE=0\nSERVICE=cron\nLEADER=9\n");
    assert!(look(&mut sessions, 600_000, Says::NotYet).is_empty());
    assert_eq!(look(&mut sessions, 600_000 + WAIT_MS, Says::NotYet), ["web"]);
    assert!(look(&mut sessions, 700_000, Says::NotYet).is_empty());
    assert_eq!(sessions.0.len(), 6);
}
