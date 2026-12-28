use super::*;
use crate::answer::{Net, Reason};

#[derive(Clone, Debug, PartialEq, Eq)]
struct Removal(&'static str);

fn why() -> Reason<Net> {
    Reason::new(Net::NoLink, "no")
}

fn answers(servers: &[(&str, Answer<(), Net>)]) -> Answers<(), Net> {
    let names: Vec<&str> = servers.iter().map(|(name, _)| *name).collect();
    Answers::ask(&names, |name| servers.iter().find(|(server, _)| *server == name).unwrap().1.clone())
}

/// What `servers` say to the removal of page a, each its own answer.
fn said(servers: &[(&str, Answer<(), Net>)]) -> Heard<Removal> {
    Heard::nobody(Removal("page a")).and(&answers(servers))
}

#[test]
fn the_proof_says_what_was_confirmed() {
    let mut asked_for = Vec::new();
    let heard = Heard::ask(Removal("page a"), &["one", "two"], |what, _| {
        asked_for.push(what.0);
        Answer::<(), Net>::Done(())
    });
    assert_eq!(asked_for, ["page a", "page a"]);
    let Stand::Everybody(proof) = heard.stand() else { panic!("{heard:?}") };
    assert_eq!(proof.still(|_| vec!["one", "two"]), Still::All(&Removal("page a")));
}

#[test]
fn a_server_that_joined_after_the_question_was_not_asked() {
    let heard = said(&[("one", Answer::Done(())), ("two", Answer::Done(()))]);
    let Stand::Everybody(proof) = heard.stand() else { panic!("{heard:?}") };
    assert_eq!(proof.still(|_| vec!["one", "two", "three"]), Still::NotAsked(vec!["three".to_string()]));
    assert_eq!(proof.still(|_| vec!["two"]), Still::All(&Removal("page a")), "one that left changes nothing");
}

#[test]
fn only_a_yes_of_every_server_is_the_proof() {
    assert!(matches!(said(&[("a", Answer::Done(())), ("b", Answer::Done(()))]).stand(), Stand::Everybody(_)));
    let others = [
        Answer::Partly { did: (), left: vec![Left::Undone(why())] },
        Answer::Partly { did: (), left: vec![Left::Open(why())] },
        Answer::Refused(why()),
        Answer::Failed(why()),
        Answer::NoAnswer { sent: Sent::No, reason: why() },
        Answer::NoAnswer { sent: Sent::Maybe, reason: why() },
        Answer::NotKnown(why()),
        Answer::NotAsked(why()),
    ];
    for other in others {
        let heard = said(&[("a", Answer::Done(())), ("b", other.clone())]);
        assert!(matches!(heard.stand(), Stand::Some { .. }), "{other:?}");
        assert_eq!(heard.confirmed(), ["a"]);
        assert!(matches!(said(&[("b", other)]).stand(), Stand::Nobody { .. }));
    }
}

#[test]
fn a_change_that_nobody_was_asked_about_is_not_done() {
    assert!(matches!(Heard::nobody(Removal("page a")).stand(), Stand::NobodyAsked));
    assert_eq!(Heard::nobody(Removal("page a")).end(), End::NotDone);
}

#[test]
fn a_server_that_may_have_done_it_is_no_server_that_missed_it() {
    let heard = said(&[("a", Answer::NoAnswer { sent: Sent::Maybe, reason: why() }), ("b", Answer::NoAnswer { sent: Sent::No, reason: why() })]);
    assert_eq!((heard.unsure(), heard.missed()), (vec!["a"], vec!["b"]));
}

#[test]
fn who_missed_one_command_of_a_change_missed_the_change() {
    let first = answers(&[("a", Answer::Done(())), ("b", Answer::Refused(why()))]);
    let second = answers(&[("b", Answer::Done(())), ("a", Answer::Done(()))]);
    for (one, two) in [(&first, &second), (&second, &first)] {
        let both = Heard::nobody(Removal("page a")).and(one).and(two);
        assert_eq!((both.confirmed(), both.missed()), (vec!["a"], vec!["b"]));
    }
}

#[test]
fn a_member_without_an_answer_missed_it() {
    let heard = said(&[("a", Answer::Done(()))]).among(&["a", "b"]);
    assert_eq!((heard.confirmed(), heard.missed()), (vec!["a"], vec!["b"]));
}

#[test]
fn a_part_that_a_server_missed_is_missed_in_the_whole() {
    let first = said(&[("a", Answer::Done(())), ("b", Answer::Done(()))]);
    let second = said(&[("b", Answer::Refused(why())), ("c", Answer::Done(()))]);
    let whole = Heard::nobody(Removal("page a")).part(&first).part(&second);
    assert_eq!((whole.confirmed(), whole.missed()), (vec!["a", "c"], vec!["b"]));
    assert!(matches!(Heard::nobody(()).part(&Heard::nobody(())).stand(), Stand::NobodyAsked));
}
