use azlin_chain::DocumentRefusal;

use super::*;

fn node(number: u8) -> NodeId {
    NodeId::parse(&format!("{number:02x}").repeat(48)).unwrap()
}

fn last(teller: &Teller) -> Vec<NodeId> {
    match teller.whom() {
        Whom::Anybody => Vec::new(),
        Whom::LastThese(nodes) => nodes,
        other => panic!("{other:?}"),
    }
}

/// Server 2 shows an old list. As long as nobody doubts it, the next part comes from the same server, so the parts of one list belong together.
#[test]
fn a_server_is_left_only_when_its_answer_is_doubted() {
    let mut teller = Teller::default();
    teller.doubt();
    assert!(last(&teller).is_empty(), "nobody has answered yet");
    teller.has_answered(node(2));
    assert!(last(&teller).is_empty());
    teller.doubt();
    teller.doubt();
    assert_eq!(last(&teller), [node(2)]);
    teller.has_answered(node(3));
    assert_eq!(last(&teller), [node(2)]);
    teller.doubt();
    assert_eq!(last(&teller), [node(2), node(3)]);
}

/// Three servers say something that nobody can read. The third is the last one that is asked, and with one server there is nobody else.
#[test]
fn an_answer_that_is_none_is_asked_at_three_servers_at_most() {
    let odd = NotDone::NoAnswer(Lost::Odd);
    let mut teller = Teller::default();
    let mut asked = Vec::new();
    for number in [1, 2, 3] {
        teller.has_answered(node(number));
        asked.push(teller.asks_another(&odd));
    }
    assert_eq!(asked, [true, true, false]);

    let mut only = Teller::default();
    only.has_answered(node(1));
    assert!(only.asks_another(&odd));
    only.has_answered(node(1));
    assert!(!only.asks_another(&odd));
}

/// "You may not read this" is an answer, and every server gives the same one. A key that this device does not know is not known at the next
/// server either.
#[test]
fn an_answer_that_all_servers_would_give_is_not_asked_again() {
    let asks_another = |why: NotDone| {
        let mut teller = Teller::default();
        teller.has_answered(node(1));
        teller.asks_another(&why)
    };
    assert!(asks_another(NotDone::NoWord(NoWord::OtherKey)));
    let forged = NoWord::Refused(DocumentRefusal::OtherList);
    assert!(asks_another(NotDone::NoWord(forged)));
    for why in [
        NotDone::NoRightAnyMore,
        NotDone::NoAnswer(Lost::Late),
        NotDone::NoWord(NoWord::NotSigned),
        NotDone::NoMapYet,
        NotDone::Stopped,
    ] {
        assert!(!asks_another(why.clone()), "{why:?}");
    }
}
