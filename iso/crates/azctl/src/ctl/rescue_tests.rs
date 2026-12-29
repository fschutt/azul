//! To whom the secrets of a new server go: the answers a person gives about the SSH host key of a
//! rescue system.

use super::super::target::claimed_for_test;
use super::*;

/// A throwaway key and what `ssh-keygen -l` says about it.
const KEY: &str =
    "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAICQpTCjnDdTV8Uqmw8KJuaCN5rqldnMSnIKs8OMga1Ld";
const FINGERPRINT: &str = "SHA256:oVPQYkr593fzpWPQTDMTs6Ho6Si4IbAsuEuPrYxGGec";

fn server() -> Claimed<Server> {
    claimed_for_test(Server::dedicated("dc1", "2345003"), "203.0.113.10")
}

/// `f` as a run whose configuration folder is `dir`, at which nobody sits.
fn in_a_run(dir: &std::path::Path, f: impl FnOnce()) {
    let io = crate::Io::new(std::io::sink(), std::io::sink()).with_var("AZLIN_CONFIG_DIR", dir);
    let (_run, _entered) = crate::ctx::begin(io);
    f();
}

fn refused(r: anyhow::Result<Vec<String>>) -> (&'static str, String) {
    let e = r.expect_err("no yes was given");
    (out::kind_of(&e), format!("{e:#}"))
}

/// Somebody between this computer and the server shows a key of his own. The provider names no key,
/// so the run ends before the secrets go over, and it names the key. `--yes` answered the plan,
/// which was made before the key was seen.
#[test]
fn a_host_key_that_nobody_confirmed_gets_no_secret() {
    let dir = tempfile::tempdir().expect("a folder");
    in_a_run(dir.path(), || {
        assert_eq!(Answer::of(None, true), Answer::Nobody);
        assert_eq!(Answer::of(None, false), Answer::Nobody, "no terminal");
        assert_eq!(Answer::of(Some("  "), true), Answer::Nobody);
        let (kind, said) = refused(check(&server(), &[KEY.to_string()], Answer::Nobody));
        assert_eq!(kind, out::HOST_KEY);
        assert!(said.contains(FINGERPRINT), "{said}");
        // a rescue system whose key cannot be read is no yes either
        let (kind, _) = refused(check(&server(), &[], Answer::Nobody));
        assert_eq!(kind, out::HOST_KEY);
    });
}

/// The server shows a second key after the login. The yes was for the named one, so ssh gets that one alone.
#[test]
fn the_yes_counts_for_the_named_key_alone() {
    let dir = tempfile::tempdir().expect("a folder");
    in_a_run(dir.path(), || {
        let second =
            "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
        let seen = [second.to_string(), KEY.to_string()];
        let taken = check(&server(), &seen, Answer::Is(FINGERPRINT)).expect("the named key");
        assert_eq!(taken, [KEY]);
    });
}

#[test]
fn only_the_key_a_person_named_is_taken() {
    let dir = tempfile::tempdir().expect("a folder");
    in_a_run(dir.path(), || {
        let seen = [KEY.to_string()];
        let taken = check(&server(), &seen, Answer::Is(FINGERPRINT)).expect("the named key");
        assert_eq!(taken, seen);
        let bare = FINGERPRINT.trim_start_matches("SHA256:");
        assert!(check(&server(), &seen, Answer::Is(bare)).is_ok());
        for other in ["SHA256:AAAA", &FINGERPRINT.to_lowercase(), ""] {
            let (kind, said) = refused(check(&server(), &seen, Answer::Is(other)));
            assert_eq!(kind, out::HOST_KEY, "{other}");
            assert!(said.contains(FINGERPRINT), "both are named: {said}");
        }
        let (kind, _) = refused(check(&server(), &[], Answer::Is(FINGERPRINT)));
        assert_eq!(kind, out::HOST_KEY);
    });
}

/// The run that ended with the question leaves the server in its rescue system. The next run finds
/// it again by the key it names, and by no other one.
#[test]
fn the_next_run_goes_back_to_the_rescue_system_with_the_confirmed_key() {
    let dir = tempfile::tempdir().expect("a folder");
    in_a_run(dir.path(), || {
        assert_eq!(
            waiting_with(&server(), FINGERPRINT).expect("no file yet"),
            None
        );
        refused(check(&server(), &[KEY.to_string()], Answer::Nobody));
        let keys = waiting_with(&server(), FINGERPRINT).expect("the file");
        assert_eq!(keys, Some(vec![KEY.to_string()]));
        assert_eq!(
            waiting_with(&server(), "SHA256:AAAA").expect("the file"),
            None
        );
        // the same server at another address is another machine
        let moved = claimed_for_test(Server::dedicated("dc1", "2345003"), "203.0.113.99");
        assert_eq!(waiting_with(&moved, FINGERPRINT).expect("the file"), None);
        forget(&server()).expect("it left the rescue system");
        assert_eq!(waiting_with(&server(), FINGERPRINT).expect("no file"), None);
    });
}
