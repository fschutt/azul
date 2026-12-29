use super::*;

fn asked(purpose: For) -> Asked {
    Asked { names: "NPM_TOKEN".to_string(), purpose }
}

#[test]
fn a_run_without_a_terminal_gets_nothing_and_hears_why() {
    let end = first(None, &asked(For::NotSaid), Box::new(|| panic!("nobody said yes")));
    assert_eq!((end.clone(), end.code()), (End::Nobody, 1));
}

/// Two programs of one account can ask at the same moment: the question says which one gets the secrets.
#[test]
fn the_question_names_what_gets_the_secrets() {
    let command = asked(For::Command { line: "npm publish\nAllow this?".to_string(), folder: "/home/ada/shop".into() });
    let flow = asked(For::Workflow { what: "ci:push".to_string(), repository: "github.com/alice/shop".to_string() });
    let shown = |asked: &Asked| ws_look::say(&asked.words());
    let of_command = shown(&command);
    assert!(["NPM_TOKEN", "npm publish\\nAllow", "/home/ada/shop"].iter().all(|word| of_command.contains(word)), "{of_command}");
    let of_flow = shown(&flow);
    assert!(["NPM_TOKEN", "ci:push", "github.com/alice/shop"].iter().all(|word| of_flow.contains(word)), "{of_flow}");
}

#[test]
fn every_end_but_the_values_has_a_reason() {
    for end in [End::Nobody, End::CannotAsk, End::SaidNo, End::NotHim, End::NoAnswer, End::ToATerminal, End::NotGiven("why".to_string())] {
        assert!(end.why().is_some_and(|why| !why.is_empty()), "{end:?}");
    }
    assert_eq!(End::Given.code(), 0);
}
