use super::*;

#[test]
fn a_run_without_a_terminal_gets_nothing_and_hears_why() {
    let end = first(None, &["NPM_TOKEN".to_string()], Box::new(|| panic!("nobody said yes")));
    assert_eq!((end.clone(), end.code()), (End::Nobody, 1));
}

#[test]
fn every_end_but_the_values_has_a_reason() {
    for end in [End::Nobody, End::CannotAsk, End::SaidNo, End::NotHim, End::NoAnswer, End::ToATerminal, End::NotGiven("why".to_string())] {
        assert!(end.why().is_some_and(|why| !why.is_empty()), "{end:?}");
    }
    assert_eq!(End::Given.code(), 0);
}
