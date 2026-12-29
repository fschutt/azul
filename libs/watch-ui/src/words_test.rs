use super::*;

#[test]
fn a_silent_server_and_one_in_another_state_are_said_as_such() {
    let row = |life, approved| ServerRow { id: "1".to_string(), name: "a".to_string(), life, approved };
    assert_eq!(Word::of_server(&row(Life::Silent { since_ms: 1 }, Approved::Other)), (Word::Silent, Word::OtherState));
    assert_eq!(Word::of_server(&row(Life::Off, Approved::NotYet)), (Word::NotWatched, Word::NotApproved));
    assert_eq!(Word::of_server(&row(Life::NotKnown, Approved::NotKnown)), (Word::NotKnown, Word::NotKnown), "a word of a newer version is never good");
}

#[test]
fn every_word_says_something_of_its_own() {
    let said: std::collections::BTreeSet<&str> = Word::ALL.iter().map(|word| word.english()).collect();
    assert_eq!(said.len(), Word::ALL.len());
}
