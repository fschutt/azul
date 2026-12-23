use super::*;
use azdrive_cli::tools::exit;

fn rows() -> Answers<u32> {
    Answers::ask(&["a", "b", "c", "d"], |name| match name {
        "a" => Answer::Done(1),
        "b" => failed(&Failure::new(exit::TRY_LATER, SSH_UNREACHABLE, "b did not answer")),
        "c" => failed(&Failure::new(exit::TRY_LATER, SSH_LOST, "c took too long")),
        _ => failed(&Failure::new(exit::REFUSED, "pin-budget-exceeded", "no room")),
    })
}

#[test]
fn a_connection_that_was_never_made_and_one_that_broke_are_two_things() {
    let rows = rows();
    assert!(matches!(&rows.rows()[1].1, Answer::NoAnswer { sent: Sent::No, .. }));
    assert!(matches!(&rows.rows()[2].1, Answer::NoAnswer { sent: Sent::Maybe, .. }));
    assert!(matches!(&rows.rows()[3].1, Answer::Refused(why) if why.code == "pin-budget-exceeded"));
    assert_eq!(summary(&rows, "proxies took the file"), "1 of 4 proxies took the file; not reached, nothing was sent: b; no answer, it may be done: c; not done: d");
}

#[test]
fn one_server_ends_as_every_command_ends() {
    let failure = |code: &str, exit: i32| one::<()>(failed(&Failure::new(exit, code, "why"))).unwrap_err();
    assert_eq!((failure("refused", exit::REFUSED).exit, failure(SSH_LOST, exit::TRY_LATER).exit), (NOT_DONE, NOT_KNOWN));
    assert!(failure(SSH_LOST, exit::TRY_LATER).message.contains("it may be done"));
    assert_eq!(failure("refused", exit::REFUSED).message, "why");
    assert_eq!(one(Answer::Done(3)).unwrap(), 3);
    let part = Answer::Partly { did: 1, left: vec![Left::undone("the mode", Why::new("x", "why"))] };
    assert_eq!(one(part).unwrap_err().exit, NOT_DONE);
}

#[test]
fn a_trouble_of_one_site_is_not_lost_when_the_next_one_works() {
    let heard = Heard::default();
    heard.note(&rows());
    heard.note(&Answers::ask(&["a", "b", "c", "d", "e"], |_| Answer::Done("fine")));
    let states: Vec<(String, &str)> = heard.rows().iter().map(|(name, answer)| (name.clone(), answer.state())).collect();
    let want = [("a", "done"), ("b", "not-reached"), ("c", "unknown"), ("d", "refused"), ("e", "done")];
    assert_eq!(states, want.map(|(name, state)| (name.to_string(), state)));
    heard.note(&Answers::ask(&["a"], |_| failed::<()>(&Failure::new(1, SSH_LOST, "x"))));
    assert_eq!(heard.rows()[0].1.state(), "unknown", "nor one of the second");
}
