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
    assert!(matches!(&rows.rows()[3].1, Answer::Refused(reason) if reason.why == Cause::PinBudget));
    assert_eq!(summary(&rows, "proxies took the file"), "1 of 4 proxies took the file; not reached, nothing was sent: b; no answer, it may be done: c; refused: d");
}

#[test]
fn a_sentence_does_not_say_of_a_server_what_nobody_knows() {
    let said = |of: &[&str]| {
        let all = rows();
        let some = Answers::ask(of, |name| all.rows().iter().find(|(have, _)| have.as_str() == name).unwrap().1.clone());
        sentence(&some, "the key is stopped", "it works there")
    };
    assert_eq!(said(&["a"]), "the key is stopped on a");
    assert_eq!(said(&["a", "b", "d"]), "the key is stopped on a, and NOT on b, d: it works there");
    assert_eq!(said(&["a", "c"]), "the key is stopped on a, and it is not known of c. Where it is not so: it works there");
    assert_eq!(said(&["b", "c"]), "no server said that the key is stopped, and NOT on b, and it is not known of c. Where it is not so: it works there");
}

#[test]
fn one_server_ends_as_every_command_ends() {
    let failure = |code: &str, exit: i32| one::<()>(failed(&Failure::new(exit, code, "why"))).unwrap_err();
    assert_eq!((failure("refused", exit::REFUSED).exit, failure(SSH_LOST, exit::TRY_LATER).exit), (1, 75));
    assert!(failure(SSH_LOST, exit::TRY_LATER).message.contains("it may be done"));
    assert_eq!(failure("refused", exit::REFUSED).message, "why");
    assert_eq!(one(Answer::Done(3)).unwrap(), 3);
    let part = Answer::Partly { did: 1, left: vec![Left::Undone(Reason::new(Cause::NotHeldBack, "why"))] };
    assert_eq!(one(part).unwrap_err().exit, 1);
}

#[test]
fn a_trouble_of_one_site_is_not_lost_when_the_next_one_works() {
    let heard = Heard::default();
    heard.note(&rows());
    heard.note(&Answers::ask(&["a", "b", "c", "d", "e"], |_| Answer::Done("fine")));
    let states: Vec<(String, &str)> = heard.rows().iter().map(|(name, answer)| (name.clone(), answer.word())).collect();
    let want = [("a", "done"), ("b", "not-reached"), ("c", "no-answer"), ("d", "refused"), ("e", "done")];
    assert_eq!(states, want.map(|(name, state)| (name.to_string(), state)));
    heard.note(&Answers::ask(&["a"], |_| failed::<()>(&Failure::new(1, SSH_LOST, "x"))));
    assert_eq!(heard.rows()[0].1.word(), "no-answer", "nor one of the second");
}

#[test]
fn a_failure_that_is_not_listed_keeps_its_word_and_its_kind() {
    use answer::Cause as _;
    let row = |status: i32, code: &str| failed::<()>(&Failure::new(status, code, "why"));
    assert!(matches!(row(exit::DENIED, "ssh-denied"), Answer::Refused(reason) if reason.why.word() == "ssh-denied"));
    assert!(matches!(row(exit::FAILED, "disk"), Answer::Failed(_)), "it began, so nobody may read that nothing was changed");
    assert!(matches!(row(99, "of-tomorrow"), Answer::Failed(_)));
    assert!(matches!(row(exit::TRY_LATER, "acme-timeout"), Answer::NotKnown(_)));
    assert!(matches!(row(exit::TRY_LATER, "server-busy"), Answer::Refused(_)), "another command has the server, and this one changed nothing");
    for code in [SSH_UNREACHABLE, SSH_LOST, "pin-budget-exceeded", "memory-full", "server-busy", "access-unsure", "access-missing", "secret-unset", "app-starts", "app-down", "not-set-up", HALF_APPLIED, "of-tomorrow"] {
        assert_eq!(Cause::of_code(code).word(), code, "a word that is read and written again stays the same");
    }
}
