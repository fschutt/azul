//! What the test believes of a program that has ended.

use azlin_run_program::{Printed, Rest};

use super::*;

fn ran(end: End, out: &str) -> Ran {
    let printed = |text: &str| Printed {
        bytes: text.as_bytes().to_vec(),
        rest: Rest::Complete,
    };
    Ran {
        end,
        out: printed(out),
        err: printed(""),
    }
}

#[test]
fn only_an_answer_that_fits_the_exit_code_counts() {
    let came = |code, out| came_of(&ran(End::Code(code), out));
    assert_eq!(
        came(0, r#"{"ok": true, "up": 2}"#),
        Ok(Came::Done(json!({"ok": true, "up": 2})))
    );
    let refused = came(1, r#"{"ok": false, "why": "signed_out"}"#).unwrap();
    assert!(matches!(
        refused,
        Came::NotDone {
            why: Why::SignedOut,
            ..
        }
    ));
    for (code, out) in [
        (0, r#"{"ok": false, "why": "other"}"#),
        (1, r#"{"ok": true}"#),
        (1, r#"{"ok": false}"#),
        (1, r#"{"ok": false, "why": "tired"}"#),
        (2, r#"{"ok": true}"#),
        (0, "done"),
        (0, ""),
    ] {
        assert!(came(code, out).is_err(), "{code} {out}");
    }
    assert_eq!(came_of(&ran(End::Stopped, "")), Ok(Came::Killed));
    // SIGABRT, a crash of the program itself
    assert!(came_of(&ran(End::Signal(6), "")).is_err());
}

#[test]
fn a_program_that_would_go_to_the_live_service_is_not_used() {
    let said = |token: &str, s3: &str| json!({"endpoints": {"token": {"value": token}, "s3": {"value": s3}}});
    let ours = "http://127.0.0.1:4711";
    let live = "https://token.azlin.io";
    assert_eq!(goes_only_to(&said(ours, ours), ours), Ok(()));
    for other in [said(live, ours), said(ours, live), json!({"ok": true})] {
        assert!(goes_only_to(&other, ours).is_err(), "{other}");
    }
}
