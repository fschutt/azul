use super::*;

fn why(text: &str) -> Why {
    Why::new("word", text)
}

fn lost(sent: Sent) -> Answer<u32> {
    Answer::NoAnswer { sent, why: why("the line broke") }
}

/// Each kind of row that is not `Done`, with the status that it must give alone.
fn not_done() -> Vec<(Answer<u32>, i32)> {
    vec![
        (Answer::Partly { did: 1, left: vec![Left::undone("the certificate", why("no name"))] }, NOT_DONE),
        (Answer::Partly { did: 1, left: vec![Left::undone("a", why("no")), Left::unknown("b", why("still running"))] }, NOT_KNOWN),
        (Answer::Refused(why("no room")), NOT_DONE),
        (lost(Sent::No), NOT_KNOWN),
        (lost(Sent::Maybe), NOT_KNOWN),
        (Answer::NotAsked(why("it is no server of this site")), NOT_DONE),
    ]
}

#[test]
fn zero_only_when_every_server_did_all_of_it() {
    let all = Answers::ask(&["a", "b"], |_| Answer::Done(1));
    assert_eq!(all.status(), 0);
    assert!(all.all_done().is_some());
    for (row, status) in not_done() {
        for place in 0..3 {
            let mut asked = 0;
            let answers = Answers::ask(&["a", "b", "c"], |_| {
                asked += 1;
                if asked == place + 1 { row.clone() } else { Answer::Done(1) }
            });
            assert_eq!(answers.status(), status, "{row:?} at {place}");
            assert!(answers.all_done().is_none(), "{row:?} at {place}");
            assert_eq!(answers.split().others.len(), 1);
            let mut out = Vec::new();
            assert_eq!(answers.finish(&mut out, |_| "did it".to_string()).unwrap(), status);
            assert_eq!(answers.finish_json(&mut out, u32::to_string).unwrap(), status);
        }
    }
}

#[test]
fn not_known_wins_over_refused_in_every_order() {
    for order in [["refused", "lost"], ["lost", "refused"]] {
        let answers = Answers::ask(&order, |name| if name == "lost" { lost(Sent::Maybe) } else { Answer::Refused(why("no")) });
        assert_eq!(answers.status(), NOT_KNOWN);
    }
}

#[test]
fn nobody_asked_is_not_done() {
    let none = Answers::ask(&[] as &[&str], |_| Answer::Done(1));
    assert_eq!(none.status(), NOT_DONE);
    assert!(none.all_done().is_none());
}

#[test]
fn every_server_has_its_line_and_its_row() {
    let answers = Answers::ask(&["a", "b", "c", "d", "e"], |name| match name {
        "a" => Answer::Done(7),
        "b" => Answer::Partly { did: 8, left: vec![Left::undone("one site", why("no \"room\""))] },
        "c" => Answer::Refused(why("no")),
        "d" => lost(Sent::Maybe),
        _ => lost(Sent::No),
    });
    let mut out = Vec::new();
    answers.finish(&mut out, |did| format!("took {did}")).unwrap();
    assert_eq!(
        String::from_utf8(out).unwrap(),
        "a: took 7\nb: took 8; not done, one site: no \"room\"\nc: not done: no\nd: no answer, it may be done: the line broke\ne: not reached, nothing was sent: the line broke\n"
    );
    let json = answers.to_json(u32::to_string);
    assert_eq!(
        json,
        "{\"ok\":false,\"exit\":75,\"servers\":[{\"server\":\"a\",\"state\":\"done\",\"did\":7},{\"server\":\"b\",\"state\":\"partly\",\"did\":8,\"left\":[{\"what\":\"one site\",\"code\":\"word\",\"why\":\"no \\\"room\\\"\",\"sure\":true}]},{\"server\":\"c\",\"state\":\"refused\",\"code\":\"word\",\"why\":\"no\"},{\"server\":\"d\",\"state\":\"unknown\",\"code\":\"word\",\"why\":\"the line broke\"},{\"server\":\"e\",\"state\":\"not-reached\",\"code\":\"word\",\"why\":\"the line broke\"}]}"
    );
}

#[test]
fn a_second_step_forgets_nothing_of_the_first() {
    let first = Answers::ask(&["a", "b", "c", "d"], |name| match name {
        "a" => Answer::Done(1),
        "b" => Answer::Partly { did: 2, left: vec![Left::undone("first", why("x"))] },
        "c" => Answer::Refused(why("no")),
        _ => lost(Sent::No),
    });
    let mut asked = Vec::new();
    let both = first.then(|name, did| {
        asked.push((name.to_string(), did));
        if name == "a" { lost(Sent::Maybe) } else { Answer::with_left(did * 10, vec![Left::unknown("second", why("y"))]) }
    });
    assert_eq!(asked, [("a".to_string(), 1), ("b".to_string(), 2)], "a server that did not do the first step is not asked for the second");
    assert_eq!(both.rows()[0].1, lost(Sent::Maybe));
    let Answer::Partly { did: 20, left } = &both.rows()[1].1 else { panic!("{both:?}") };
    assert_eq!(left.iter().map(|part| part.what.as_str()).collect::<Vec<_>>(), ["first", "second"]);
    assert_eq!(both.rows()[2].1, Answer::Refused(why("no")));
    assert_eq!(both.rows()[3].1, lost(Sent::No));
}

#[test]
fn what_the_first_step_left_outlives_a_second_that_fails() {
    let first = |sure: bool| Answer::Partly { did: 1, left: vec![Left { what: "the first part".to_string(), why: why("x"), sure }] };
    let seconds: [fn() -> Answer<u32>; 4] = [|| Answer::Refused(why("no")), || Answer::NotAsked(why("no")), || lost(Sent::No), || lost(Sent::Maybe)];
    for (number, second) in seconds.iter().enumerate() {
        for sure in [true, false] {
            let both = first(sure).then(|_| second());
            assert!(both.trouble().unwrap().contains("the first part: x"), "{both:?}");
            let refused = number < 2;
            assert_eq!(both.status(), if refused && sure { NOT_DONE } else { NOT_KNOWN }, "{both:?}: one that is not known stays so");
        }
        // The server did the first step: no row says that nothing was sent, or that it was not asked.
        let state = Answer::Done(1).then(|_| second()).state();
        assert_eq!(state, if number < 2 { "refused" } else { "unknown" });
    }
    assert_eq!(first(false).then(Answer::Done).status(), NOT_KNOWN);
}

#[test]
fn a_question_that_panics_is_a_row_too() {
    let servers: Vec<String> = (0..20).map(|number| format!("s{number}")).collect();
    let answers = Answers::ask_at_once(&servers, |name| if name == "s7" { panic!("on purpose") } else { Answer::Done(name.to_string()) });
    assert_eq!(answers.rows().iter().map(|(name, _)| name.clone()).collect::<Vec<_>>(), servers, "one row for each, in their order");
    assert!(matches!(&answers.rows()[7].1, Answer::NoAnswer { sent: Sent::Maybe, .. }));
    assert_eq!(answers.status(), NOT_KNOWN);
    assert_eq!(answers.split().done.len(), 19);
}

#[test]
fn control_signs_are_written_as_json() {
    assert_eq!(quoted("a\t\"\\\n\u{1}ä"), "\"a\\u0009\\\"\\\\\\n\\u0001ä\"");
}
