use super::*;

fn code(number: u8) -> BoxEnd {
    BoxEnd::Code(NonZeroU8::new(number).unwrap())
}

/// One of each. The `match` names all of them: an end that is new stands here before this file compiles.
fn ends() -> Vec<BoxEnd> {
    let all = vec![
        BoxEnd::Passed,
        code(3),
        BoxEnd::Signal(11),
        BoxEnd::Limit(Limit::StepTime { seconds: 5 }),
        BoxEnd::Limit(Limit::JobTime { minutes: 60 }),
        BoxEnd::Limit(Limit::Memory { megabytes: 4096 }),
        BoxEnd::Limit(Limit::Log { megabytes: 50 }),
        BoxEnd::Limit(Limit::Disk { takes: 11, most: 10 }),
        BoxEnd::Limit(Limit::Files { has: 6, most: 5 }),
        BoxEnd::Limit(Limit::MachineFull { megabytes: 9, percent_of_files: 80 }),
        BoxEnd::Limit(Limit::SharedObjects { most: 8 }),
        BoxEnd::Limit(Limit::NotCounted("x".to_string())),
        BoxEnd::Cancelled,
        BoxEnd::TakenBack(crate::refusal::Refusal::NativeNotHere),
        BoxEnd::NotStarted(NotStarted::Refused(Refused::Root)),
        BoxEnd::NotStarted(NotStarted::NoBox(NoBox::Cgroups)),
        BoxEnd::NotStarted(NotStarted::NoBox(NoBox::StoreInCheckout { store: "/p/store".into(), top: "/p".into() })),
        BoxEnd::NotStarted(NotStarted::NoBox(NoBox::NotShown { path: "/home/me".into(), why: Hidden::Home })),
        BoxEnd::NotStarted(NotStarted::NoProgram { program: "bash".to_string(), why: "none".to_string() }),
        BoxEnd::NotStarted(NotStarted::NotAsked("x".to_string())),
        BoxEnd::NotStarted(NotStarted::NotReady("the programs are not there".to_string())),
        BoxEnd::NotStarted(NotStarted::Processor { foreign: crate::processor::Foreign { program: "./tool".to_string(), cpu: crate::processor::Cpu::Arm64, here: crate::workflow::Arch::X64 }, who: "The machine pi of the network is arm64".to_string() }),
        BoxEnd::NoAnswer(NoAnswer::Box(Lost::Gone)),
        BoxEnd::NoAnswer(NoAnswer::Asker(9)),
        BoxEnd::NoAnswer(NoAnswer::NotKnown),
    ];
    for end in &all {
        match end {
            BoxEnd::Passed | BoxEnd::Code(_) | BoxEnd::Signal(_) | BoxEnd::Cancelled | BoxEnd::TakenBack(_) => {}
            BoxEnd::Limit(Limit::StepTime { .. } | Limit::JobTime { .. } | Limit::Memory { .. } | Limit::Log { .. } | Limit::Disk { .. } | Limit::Files { .. } | Limit::SharedObjects { .. } | Limit::MachineFull { .. } | Limit::NotCounted(_)) => {}
            BoxEnd::NotStarted(NotStarted::Refused(_) | NotStarted::NoBox(_) | NotStarted::NoProgram { .. } | NotStarted::NotAsked(_) | NotStarted::NotReady(_) | NotStarted::Processor { .. }) => {}
            BoxEnd::NoAnswer(NoAnswer::Box(_) | NoAnswer::Asker(_) | NoAnswer::NotKnown) => {}
        }
    }
    all
}

#[test]
fn only_one_end_gives_zero_and_every_end_that_the_step_did_not_make_has_a_sentence() {
    for end in ends() {
        assert_eq!(end.exit() == Some(0), end == BoxEnd::Passed, "{end:?}");
        let by_itself = matches!(end, BoxEnd::Passed | BoxEnd::Code(_));
        assert_eq!(end.stopped().is_none(), by_itself, "{end:?}");
        assert!(end.stopped().is_none_or(|text| text.len() > 1), "{end:?}");
    }
}

#[test]
fn an_answer_goes_over_and_back_and_a_strange_one_is_not_known() {
    let two = NonZeroU8::new(2).unwrap();
    let answers = [
        Answer::Passed,
        Answer::Code { code: two },
        Answer::Signal { signal: 9 },
        Answer::NoProgram { program: "bash".to_string(), why: "none".to_string() },
        Answer::NotAsked { why: "closed".to_string() },
        Answer::BoxGone,
    ];
    for answer in answers {
        let text = serde_json::to_vec(&answer).unwrap();
        assert_eq!(Answer::read(&text), answer);
    }
    // a word that is new, a text that is cut, a code that would say that it passed, and nothing at all
    for text in [r#"{"end":"paused"}"#, r#"{"end":"passed""#, r#"{"end":"code","code":0}"#, r#"{"code":0}"#, "0", ""] {
        assert_eq!(BoxEnd::from(Answer::read(text.as_bytes())), BoxEnd::NoAnswer(NoAnswer::NotKnown), "{text}");
    }
    assert_eq!(serde_json::from_str::<Emptied>(r#"{"left":"some"}"#).unwrap(), Emptied::NotKnown);
}

#[test]
fn a_job_that_waited_for_a_box_when_it_was_cancelled_is_cancelled() {
    assert_eq!(BoxEnd::from(NotStarted::from(NoBox::Cancelled)), BoxEnd::Cancelled);
    assert_eq!(BoxEnd::from(NotStarted::from(NoBox::Cgroups)), BoxEnd::NotStarted(NotStarted::NoBox(NoBox::Cgroups)));
}
