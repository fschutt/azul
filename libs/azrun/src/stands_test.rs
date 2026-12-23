use super::*;

#[test]
fn every_state_comes_back_from_its_word_and_an_unknown_word_is_not_known() {
    for stands in Stands::ALL {
        assert_eq!(Stands::of_word(stands.word()), stands);
        assert_eq!(Stands::of_word(&format!(" {} ", stands.word())), stands, "the value of a header");
    }
    for word in ["", "yes", "Starting", "ready"] {
        assert_eq!(Stands::of_word(word), Stands::NotKnown, "{word:?}");
    }
}
