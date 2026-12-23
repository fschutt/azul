use super::*;

type Row = Answer<u32, Net>;

fn why(text: &str) -> Reason<Net> {
    Reason::new(Net::NoLink, text)
}

fn lost(sent: Sent) -> Row {
    Answer::NoAnswer { sent, reason: why("the line broke") }
}

/// Each kind of row that is not `Done`, with how it ends alone.
fn not_done() -> Vec<(Row, End)> {
    vec![
        (Answer::Partly { did: 1, left: vec![Left::Undone(why("no name"))] }, End::NotDone),
        (Answer::Partly { did: 1, left: vec![Left::Undone(why("no")), Left::Open(why("still running"))] }, End::NotKnown),
        (Answer::Refused(why("no room")), End::NotDone),
        (Answer::Failed(why("the disk is gone")), End::NotDone),
        (lost(Sent::No), End::NotKnown),
        (lost(Sent::Maybe), End::NotKnown),
        (Answer::NotKnown(why("a word of tomorrow")), End::NotKnown),
        (Answer::NotAsked(why("it is no server of this site")), End::NotDone),
    ]
}

#[test]
fn done_only_when_every_server_did_all_of_it() {
    let all: Answers<u32> = Answers::ask(&["a", "b"], |_| Answer::Done(1));
    assert_eq!(all.end(), End::Done);
    assert!(all.all_done().is_some());
    for (row, end) in not_done() {
        for place in 0..3 {
            let mut asked = 0;
            let answers = Answers::ask(&["a", "b", "c"], |_| {
                asked += 1;
                if asked == place + 1 { row.clone() } else { Answer::Done(1) }
            });
            assert_eq!(answers.end(), end, "{row:?} at {place}");
            assert_ne!(answers.end().code(), 0);
            assert!(answers.all_done().is_none(), "{row:?} at {place}");
            assert_eq!(answers.split().others.len(), 1);
            let mut out = Vec::new();
            assert_eq!(answers.finish(&mut out, |_| "did it".to_string()).unwrap(), end);
            assert_eq!(answers.finish_json(&mut out, u32::to_string).unwrap(), end);
        }
    }
    assert_eq!([End::Done.code(), End::NotDone.code(), End::NotKnown.code()], [0, 1, 75]);
}

#[test]
fn not_known_wins_over_refused_in_every_order() {
    for order in [["refused", "lost"], ["lost", "refused"]] {
        let answers = Answers::ask(&order, |name| if name == "lost" { lost(Sent::Maybe) } else { Answer::Refused(why("no")) });
        assert_eq!(answers.end(), End::NotKnown);
    }
}

#[test]
fn nobody_asked_is_not_done() {
    let none: Answers<u32> = Answers::ask(&[] as &[&str], |_| Answer::Done(1));
    assert_eq!(none.end(), End::NotDone);
    assert!(none.all_done().is_none());
}

#[test]
fn every_server_has_its_line_and_its_row() {
    let answers = Answers::ask(&["a", "b", "c", "d", "e"], |name| match name {
        "a" => Answer::Done(7),
        "b" => Answer::Partly { did: 8, left: vec![Left::Undone(why("no \"room\""))] },
        "c" => Answer::Refused(why("no")),
        "d" => lost(Sent::Maybe),
        _ => lost(Sent::No),
    });
    let mut out = Vec::new();
    assert_eq!(answers.finish(&mut out, |did| format!("took {did}")).unwrap(), End::NotKnown);
    assert_eq!(
        String::from_utf8(out).unwrap(),
        "a: took 7\nb: took 8; not done: no \"room\"\nc: refused: no\nd: no answer, it may be done: the line broke\ne: not reached, nothing was sent: the line broke\n"
    );
    assert_eq!(
        answers.to_json(u32::to_string),
        "{\"end\":\"not-known\",\"exit\":75,\"servers\":[{\"server\":\"a\",\"state\":\"done\",\"did\":7},{\"server\":\"b\",\"state\":\"partly\",\"did\":8,\"left\":[{\"state\":\"undone\",\"why\":\"no-link\",\"text\":\"no \\\"room\\\"\"}]},{\"server\":\"c\",\"state\":\"refused\",\"why\":\"no-link\",\"text\":\"no\"},{\"server\":\"d\",\"state\":\"no-answer\",\"why\":\"no-link\",\"text\":\"the line broke\"},{\"server\":\"e\",\"state\":\"not-reached\",\"why\":\"no-link\",\"text\":\"the line broke\"}]}"
    );
}

#[test]
fn a_second_step_forgets_nothing_of_the_first() {
    let first = Answers::ask(&["a", "b", "c", "d"], |name| match name {
        "a" => Answer::Done(1),
        "b" => Answer::Partly { did: 2, left: vec![Left::Undone(why("first"))] },
        "c" => Answer::Refused(why("no")),
        _ => lost(Sent::No),
    });
    let mut asked = Vec::new();
    let both = first.then(|name, did: u32| {
        asked.push((name.to_string(), did));
        if name == "a" { lost(Sent::Maybe) } else { Answer::with_left(did * 10, vec![Left::Open(why("second"))]) }
    });
    assert_eq!(asked, [("a".to_string(), 1), ("b".to_string(), 2)], "a server that did not do the first step is not asked for the second");
    assert_eq!(both.rows()[0].1, lost(Sent::Maybe));
    assert_eq!(both.rows()[1].1, Answer::Partly { did: 20, left: vec![Left::Undone(why("first")), Left::Open(why("second"))] });
    assert_eq!(both.rows()[2].1, Answer::Refused(why("no")));
    assert_eq!(both.rows()[3].1, lost(Sent::No));
}

#[test]
fn what_the_first_step_left_outlives_a_second_that_fails() {
    let seconds = [(Answer::Refused(why("no")), End::NotDone), (Answer::Failed(why("no")), End::NotDone), (Answer::NotAsked(why("no")), End::NotDone), (Answer::NotKnown(why("no")), End::NotKnown), (lost(Sent::No), End::NotKnown), (lost(Sent::Maybe), End::NotKnown)];
    for (second, end) in seconds {
        for left in [Left::Undone(why("the first part")), Left::Open(why("the first part"))] {
            let first: Row = Answer::Partly { did: 1, left: vec![left.clone()] };
            let both = first.then(|_| second.clone());
            assert!(both.trouble().unwrap().contains("the first part"), "{both:?}");
            assert_eq!(both.end(), end.and(left.end()), "{both:?}: what is open stays open");
        }
        // The server did the first step: no row says that nothing was sent, that it was left out, or that nothing was changed.
        let both = Row::Done(1).then(|_| second.clone());
        assert!(!matches!(both, Answer::NoAnswer { sent: Sent::No, .. } | Answer::NotAsked(_) | Answer::Refused(_)), "{both:?}");
    }
    assert_eq!(Row::Partly { did: 1, left: vec![Left::Open(why("x"))] }.then(Answer::<u32, Net>::Done).end(), End::NotKnown);
}

#[test]
fn a_question_that_panics_is_a_row_too() {
    let servers: Vec<String> = (0..20).map(|number| format!("s{number}")).collect();
    let answers: Answers<String> = Answers::ask_at_once(&servers, |name| if name == "s7" { panic!("on purpose") } else { Answer::Done(name.to_string()) });
    assert_eq!(answers.rows().iter().map(|(name, _)| name.clone()).collect::<Vec<_>>(), servers, "one row for each, in their order");
    assert!(matches!(&answers.rows()[7].1, Answer::NotKnown(reason) if reason.why == Net::AskingEnded));
    assert_eq!(answers.end(), End::NotKnown);
    assert_eq!(answers.split().done.len(), 19);
}

#[test]
fn control_signs_are_written_as_json() {
    assert_eq!(quoted("a\t\"\\\n\u{1}ä"), "\"a\\u0009\\\"\\\\\\n\\u0001ä\"");
}
